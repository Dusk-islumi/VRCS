"""Isolated moonshine-voice native streaming ASR worker subprocess.

Runs Moonshine v2 Medium Streaming (EN/JA/ZH manual switch), Small Streaming (EN),
and Small Streaming (JA) in a dedicated OS process to avoid ORT DLL conflict with sherpa-onnx.
"""

from __future__ import annotations

import argparse
import base64
import json
import sys
import threading
from typing import Any

import moonshine_voice
import numpy as np
from moonshine_voice.transcriber import Transcriber, TranscriptEventListener

SAMPLE_RATE = 16000
EARLY_HALLUCINATIONS = {"you", "thank you", "thanks", "yeah", "what", "hello", "okay", "uh", "um", "one"}


def _emit(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def resolve_moonshine_arch(engine: str, language: str) -> tuple[str, Any, dict[str, str], float, bool]:
    """Return (lang, ModelArch, options, update_interval, filter_en_hallucinations)."""
    lang = (language or "en").strip().lower()
    if lang.startswith("zh"):
        lang = "zh"
    if engine == "moonshine_v2_small_en":
        return (
            "en",
            moonshine_voice.ModelArch.SMALL_STREAMING,
            {
                "identify_speakers": "false",
                "transcription_interval": "0.08",
                "vad_window_duration": "0.25",
                "vad_threshold": "0.50",
            },
            0.06,
            True,
        )
    if engine == "moonshine_v2_small_ja":
        return (
            "ja",
            moonshine_voice.ModelArch.SMALL_STREAMING,
            {
                "identify_speakers": "false",
            },
            0.14,
            False,
        )
    # moonshine_v2_medium: manual language selection (EN -> Medium, JA -> Small, ZH -> Tiny)
    if lang == "ja":
        return (
            "ja",
            moonshine_voice.ModelArch.SMALL_STREAMING,
            {
                "identify_speakers": "false",
            },
            0.14,
            False,
        )
    if lang == "zh":
        return (
            "zh",
            moonshine_voice.ModelArch.TINY_STREAMING,
            {
                "identify_speakers": "false",
            },
            0.14,
            False,
        )
    return (
        "en",
        moonshine_voice.ModelArch.MEDIUM_STREAMING,
        {
            "identify_speakers": "false",
            "transcription_interval": "0.10",
            "vad_window_duration": "0.30",
            "vad_threshold": "0.40",
        },
        0.08,
        True,
    )


class MoonshineWorker:
    def __init__(self) -> None:
        self.transcriber: Transcriber | None = None
        self.stream = None
        self.engine: str = ""
        self.language: str = "en"
        self.filter_hallu: bool = True
        self.lock = threading.Lock()
        self.line_updates: dict[int, int] = {}
        self.line_counter: int = 0
        self.line_uid_map: dict[int, str] = {}

    def _uid_for_line(self, lid: int) -> str:
        uid = self.line_uid_map.get(lid)
        if uid is None:
            self.line_counter += 1
            uid = f"ms-{self.line_counter}"
            self.line_uid_map[lid] = uid
        return uid

    def close(self) -> None:
        with self.lock:
            if self.stream is not None:
                try:
                    self.stream.stop()
                except Exception:
                    pass
                try:
                    self.stream.close()
                except Exception:
                    pass
                self.stream = None
            if self.transcriber is not None:
                try:
                    self.transcriber.close()
                except Exception:
                    pass
                self.transcriber = None

    def load(self, engine: str, language: str) -> None:
        self.close()
        lang, arch, opts, update_interval, filter_hallu = resolve_moonshine_arch(engine, language)
        model_path, resolved_arch = moonshine_voice.get_model_for_language(lang, arch)
        self.engine = engine
        self.language = lang
        self.filter_hallu = filter_hallu
        self.line_updates.clear()
        self.line_uid_map.clear()

        tr = Transcriber(
            model_path=model_path,
            model_arch=resolved_arch,
            update_interval=update_interval,
            options=opts,
        )
        worker = self

        class Listener(TranscriptEventListener):
            def on_line_text_changed(self, event) -> None:
                txt = (getattr(event.line, "text", "") or "").strip()
                if not txt:
                    return
                lid = int(getattr(event.line, "id", 0) or 0)
                cnt = worker.line_updates.get(lid, 0) + 1
                worker.line_updates[lid] = cnt
                if worker.filter_hallu:
                    norm = txt.lower().strip(" .!?,")
                    if cnt <= 3 and (norm in EARLY_HALLUCINATIONS or norm.startswith("==")):
                        return
                _emit(
                    {
                        "type": "partial",
                        "utterance_id": worker._uid_for_line(lid),
                        "text": txt,
                        "language": worker.language,
                    }
                )

            def on_line_completed(self, event) -> None:
                txt = (getattr(event.line, "text", "") or "").strip()
                if not txt:
                    return
                lid = int(getattr(event.line, "id", 0) or 0)
                uid = worker._uid_for_line(lid)
                worker.line_updates.pop(lid, None)
                worker.line_uid_map.pop(lid, None)
                _emit(
                    {
                        "type": "final",
                        "utterance_id": uid,
                        "text": txt,
                        "language": worker.language,
                    }
                )

        st = tr.create_stream(update_interval=update_interval, transcribe_flags=0)
        st.add_listener(Listener())
        st.start()
        with self.lock:
            self.transcriber = tr
            self.stream = st

    def push_audio(self, pcm_f32: np.ndarray) -> None:
        with self.lock:
            if self.stream is None or pcm_f32.size == 0:
                return
            self.stream.add_audio(pcm_f32.tolist(), SAMPLE_RATE)

    def commit(self) -> None:
        with self.lock:
            if self.stream is None:
                return
            # Push 0.45s silence to flush any active Moonshine VAD line cleanly
            self.stream.add_audio([0.0] * int(SAMPLE_RATE * 0.45), SAMPLE_RATE)

    def reset(self) -> None:
        if self.engine:
            self.load(self.engine, self.language)


def main() -> None:
    if sys.platform == "win32":
        try:
            sys.stdout.reconfigure(encoding="utf-8")
            sys.stdin.reconfigure(encoding="utf-8")
        except Exception:
            pass

    parser = argparse.ArgumentParser()
    parser.add_argument("--download-only", action="store_true")
    parser.add_argument("--engine", default="moonshine_v2_small_en")
    parser.add_argument("--language", default="en")
    args, _ = parser.parse_known_args()

    if args.download_only:
        lang, arch, _, _, _ = resolve_moonshine_arch(args.engine, args.language)
        path, resolved = moonshine_voice.get_model_for_language(lang, arch)
        print(f"OK {lang} {resolved} {path}")
        return

    worker = MoonshineWorker()
    try:
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
                cmd = msg.get("cmd")
                if cmd == "load":
                    worker.load(msg["engine"], msg.get("language", "en"))
                    _emit({"type": "ready", "engine": worker.engine, "language": worker.language})
                elif cmd == "audio":
                    raw = base64.b64decode(msg["pcm_b64"])
                    if msg.get("format") == "i16":
                        samples = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
                    else:
                        samples = np.frombuffer(raw, dtype=np.float32).copy()
                    worker.push_audio(samples)
                elif cmd == "commit":
                    worker.commit()
                elif cmd == "reset":
                    worker.reset()
                elif cmd == "shutdown":
                    break
            except Exception as exc:
                _emit({"type": "error", "detail": str(exc)})
    finally:
        worker.close()


if __name__ == "__main__":
    main()
