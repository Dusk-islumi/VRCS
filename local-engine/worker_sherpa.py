"""Isolated sherpa-onnx streaming/sliding-window ASR worker subprocess.

Runs SenseVoice-Small (INT8), Fun-ASR-Nano-2512 (INT8), and NVIDIA Parakeet-TDT-0.6B-v2 (INT8)
in a dedicated OS process so its onnxruntime.dll never collides with moonshine-voice.
"""

from __future__ import annotations

import base64
import json
import pathlib
import queue
import re
import sys
import threading
import time
from typing import Any

import numpy as np
import sherpa_onnx

from model_registry import find_model_path

SAMPLE_RATE = 16000


def _emit(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def _detect_script_lang(text: str, fallback: str | None = None) -> str | None:
    if not text:
        return fallback
    has_kana = any(("\u3040" <= c <= "\u30ff") for c in text)
    if has_kana:
        return "ja"
    has_hangul = any(("\uac00" <= c <= "\ud7af") for c in text)
    if has_hangul:
        return "ko"
    has_cjk = any(("\u4e00" <= c <= "\u9fff") for c in text)
    has_latin = any(("a" <= c.lower() <= "z") for c in text)
    if has_cjk and not has_latin:
        return "zh"
    if has_latin and not has_cjk:
        return "en"
    return fallback


def _normalize_sv_lang(raw: str | None, text: str) -> str | None:
    if raw:
        cleaned = raw.strip().strip("<|>").strip().lower()
        if cleaned in ("en", "ja", "zh", "ko", "yue"):
            return cleaned
    return _detect_script_lang(text)


_REPETITION_LOOP_RE = re.compile(r"(.{2,32}?)(?:\s*\1){3,}", re.DOTALL)


def _strip_repetition_loop(text: str) -> str:
    """Truncate LLM-decoder repetition loops (e.g. Fun-ASR-Nano spelling loops)."""
    if not text or len(text) < 16:
        return text
    match = _REPETITION_LOOP_RE.search(text)
    if match:
        unit = match.group(1).strip()
        if len(unit) >= 2:
            cleaned = text[: match.start()].rstrip(" ,，。、")
            # Keep at most one copy of the repeated phrase if nothing preceded it
            if not cleaned:
                return unit
            return cleaned
    return text


class SherpaWorker:
    def __init__(self) -> None:
        self.recognizer: sherpa_onnx.OfflineRecognizer | None = None
        self.engine: str = ""
        self.language: str = "auto"
        self.decode_lock = threading.Lock()
        self.buf_lock = threading.Lock()
        self.audio_chunks: list[np.ndarray] = []
        self.utterance_id: str = "u-1"
        self.last_partial_time: float = 0.0
        self.last_partial_text: str = ""
        self.partial_busy = False
        self.partial_queue: queue.Queue[tuple[str, np.ndarray]] = queue.Queue(maxsize=1)
        self.partial_thread = threading.Thread(target=self._partial_loop, daemon=True)
        self.partial_thread.start()

    def _partial_params(self) -> tuple[float, float]:
        # (min_audio_sec, refresh_interval_sec)
        if self.engine == "sensevoice_small":
            return (0.35, 0.35)
        if self.engine in ("parakeet_tdt_en", "parakeet_tdt_v3_eu"):
            return (0.55, 0.45)
        # funasr_nano (~520ms full, ~180ms short)
        return (0.50, 0.65)

    def load(self, engine: str, language: str, models_dir: str | None, threads: int = 6) -> None:
        primary = pathlib.Path(models_dir) if models_dir else None
        model_dir = find_model_path(engine, primary)
        if model_dir is None:
            raise FileNotFoundError(
                f"Local ASR model '{engine}' is not installed. Download it first in VRCS settings."
            )
        lang = (language or "auto").strip().lower()
        if lang.startswith("zh"):
            lang = "zh"

        with self.decode_lock:
            if engine == "sensevoice_small":
                sv_lang = lang if lang in ("auto", "en", "ja", "zh", "ko", "yue") else "auto"
                self.recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
                    model=str(model_dir / "model.int8.onnx"),
                    tokens=str(model_dir / "tokens.txt"),
                    num_threads=threads,
                    sample_rate=SAMPLE_RATE,
                    language=sv_lang,
                    use_itn=True,
                    provider="cpu",
                )
            elif engine == "funasr_nano":
                tok_dir = next(model_dir.rglob("vocab.json")).parent
                fn_lang = "" if lang == "auto" else lang
                self.recognizer = sherpa_onnx.OfflineRecognizer.from_funasr_nano(
                    encoder_adaptor=str(model_dir / "encoder_adaptor.int8.onnx"),
                    llm=str(model_dir / "llm.int8.onnx"),
                    embedding=str(model_dir / "embedding.int8.onnx"),
                    tokenizer=str(tok_dir),
                    num_threads=threads,
                    sample_rate=SAMPLE_RATE,
                    language=fn_lang,
                    itn=True,
                    provider="cpu",
                )
            elif engine in ("parakeet_tdt_en", "parakeet_tdt_v3_eu"):
                self.recognizer = sherpa_onnx.OfflineRecognizer.from_transducer(
                    encoder=str(model_dir / "encoder.int8.onnx"),
                    decoder=str(model_dir / "decoder.int8.onnx"),
                    joiner=str(model_dir / "joiner.int8.onnx"),
                    tokens=str(model_dir / "tokens.txt"),
                    num_threads=threads,
                    sample_rate=SAMPLE_RATE,
                    model_type="nemo_transducer",
                    decoding_method="greedy_search",
                    provider="cpu",
                )
                lang = "en" if engine == "parakeet_tdt_en" else "auto"
            else:
                raise ValueError(f"Unsupported sherpa engine: {engine}")

            # Warmup ONNX Runtime threadpool
            ws = self.recognizer.create_stream()
            ws.accept_waveform(SAMPLE_RATE, np.zeros(SAMPLE_RATE // 2, dtype=np.float32))
            self.recognizer.decode_stream(ws)

        self.engine = engine
        self.language = lang
        self.reset()

    def _decode(self, samples: np.ndarray) -> tuple[str, str | None]:
        assert self.recognizer is not None
        with self.decode_lock:
            st = self.recognizer.create_stream()
            st.accept_waveform(SAMPLE_RATE, samples)
            self.recognizer.decode_stream(st)
            res = st.result
            txt = (getattr(res, "text", "") or "").strip()
            raw_lang = getattr(res, "lang", None)
        if self.engine == "funasr_nano":
            txt = _strip_repetition_loop(txt)
        if self.engine == "sensevoice_small":
            det_lang = _normalize_sv_lang(raw_lang, txt)
        elif self.engine == "parakeet_tdt_en":
            det_lang = "en"
        elif self.engine == "parakeet_tdt_v3_eu":
            det_lang = None
        else:
            det_lang = _detect_script_lang(txt, None if self.language == "auto" else self.language)
        return txt, det_lang

    def _partial_loop(self) -> None:
        while True:
            uid, samples = self.partial_queue.get()
            self.partial_busy = True
            try:
                if self.recognizer is None:
                    continue
                txt, det_lang = self._decode(samples)
                with self.buf_lock:
                    still_same = (uid == self.utterance_id) and bool(self.audio_chunks)
                if still_same and txt and txt != self.last_partial_text:
                    self.last_partial_text = txt
                    _emit(
                        {
                            "type": "partial",
                            "utterance_id": uid,
                            "text": txt,
                            "language": det_lang,
                        }
                    )
            except Exception as exc:
                _emit({"type": "warning", "detail": f"partial decode error: {exc}"})
            finally:
                self.partial_busy = False

    def push_audio(self, pcm_f32: np.ndarray, utterance_id: str | None) -> None:
        if self.recognizer is None or pcm_f32.size == 0:
            return
        now = time.perf_counter()
        min_sec, interval_sec = self._partial_params()
        snapshot: tuple[str, np.ndarray] | None = None
        with self.buf_lock:
            if utterance_id and utterance_id != self.utterance_id:
                self.utterance_id = utterance_id
                self.audio_chunks.clear()
                self.last_partial_text = ""
                self.last_partial_time = 0.0
            self.audio_chunks.append(pcm_f32)
            total_samples = sum(c.size for c in self.audio_chunks)
            # Cap sliding buffer to 30 seconds for safety
            if total_samples > SAMPLE_RATE * 30:
                merged = np.concatenate(self.audio_chunks)[-SAMPLE_RATE * 30 :]
                self.audio_chunks = [merged]
                total_samples = merged.size
            if (
                not self.partial_busy
                and total_samples >= int(SAMPLE_RATE * min_sec)
                and (now - self.last_partial_time >= interval_sec)
            ):
                self.last_partial_time = now
                snapshot = (self.utterance_id, np.concatenate(self.audio_chunks))
        if snapshot is not None:
            try:
                self.partial_queue.put_nowait(snapshot)
            except queue.Full:
                pass

    def commit(self, utterance_id: str | None) -> None:
        if self.recognizer is None:
            return
        with self.buf_lock:
            uid = utterance_id or self.utterance_id
            had_partial = bool(self.last_partial_text)
            if not self.audio_chunks:
                self.last_partial_text = ""
                if had_partial:
                    _emit({"type": "echo_filtered", "utterance_id": uid})
                return
            samples = np.concatenate(self.audio_chunks)
            self.audio_chunks.clear()
            self.last_partial_text = ""
            self.last_partial_time = 0.0
        if samples.size < int(SAMPLE_RATE * 0.10):
            if had_partial:
                _emit({"type": "echo_filtered", "utterance_id": uid})
            return
        txt, det_lang = self._decode(samples)
        if txt:
            _emit(
                {
                    "type": "final",
                    "utterance_id": uid,
                    "text": txt,
                    "language": det_lang,
                }
            )
        elif had_partial:
            _emit({"type": "echo_filtered", "utterance_id": uid})

    def reset(self) -> None:
        with self.buf_lock:
            self.audio_chunks.clear()
            self.last_partial_text = ""
            self.last_partial_time = 0.0


def main() -> None:
    if sys.platform == "win32":
        try:
            sys.stdout.reconfigure(encoding="utf-8")
            sys.stdin.reconfigure(encoding="utf-8")
        except Exception:
            pass
    worker = SherpaWorker()
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
            cmd = msg.get("cmd")
            if cmd == "load":
                worker.load(
                    engine=msg["engine"],
                    language=msg.get("language", "auto"),
                    models_dir=msg.get("models_dir"),
                    threads=int(msg.get("threads", 6)),
                )
                _emit({"type": "ready", "engine": worker.engine, "language": worker.language})
            elif cmd == "audio":
                raw = base64.b64decode(msg["pcm_b64"])
                if msg.get("format") == "i16":
                    samples = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
                else:
                    samples = np.frombuffer(raw, dtype=np.float32).copy()
                worker.push_audio(samples, msg.get("utterance_id"))
            elif cmd == "commit":
                worker.commit(msg.get("utterance_id"))
            elif cmd == "reset":
                worker.reset()
            elif cmd == "shutdown":
                break
        except Exception as exc:
            _emit({"type": "error", "detail": str(exc)})


if __name__ == "__main__":
    main()
