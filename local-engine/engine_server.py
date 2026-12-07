"""VRCS Managed Local Streaming Engine Server.

Provides:
  - GET  /health                         -> health + loaded status
  - GET  /v1/models                      -> status of all 6 local ASR + OPUS-MT models
  - POST /v1/models/{id}/download        -> trigger background download
  - POST /v1/opus-mt/translate           -> ultra-fast (~26ms) local OPUS-MT (en->zh) translation
  - WS   /ws/asr?engine=...&language=... -> real-time streaming local ASR (isolated workers)
"""

from __future__ import annotations

import argparse
import asyncio
import base64
import collections
import gc
import json
import os
import pathlib
import subprocess
import sys
import threading
import time
import unicodedata
from typing import Any

from aiohttp import WSMsgType, web

from model_registry import MODEL_SPECS, DownloadManager, find_model_path


_FLORES_CODES: dict[str, str] = {
    "en": "eng_Latn",
    "ja": "jpn_Jpan",
    "zh": "zho_Hans",
    "zh-cn": "zho_Hans",
    "zh-sg": "zho_Hans",
    "zh-hans": "zho_Hans",
    "zh-tw": "zho_Hant",
    "zh-hk": "zho_Hant",
    "zh-mo": "zho_Hant",
    "zh-hant": "zho_Hant",
    "yue": "yue_Hant",
    "yue-hant": "yue_Hant",
    "ko": "kor_Hang",
    "de": "deu_Latn",
    "ru": "rus_Cyrl",
    "fr": "fra_Latn",
    "es": "spa_Latn",
    "it": "ita_Latn",
    "pt": "por_Latn",
    "pt-br": "por_Latn",
    "pt-pt": "por_Latn",
    "nl": "nld_Latn",
    "pl": "pol_Latn",
    "tr": "tur_Latn",
    "vi": "vie_Latn",
    "th": "tha_Thai",
    "id": "ind_Latn",
    "ms": "zsm_Latn",
    "ar": "arb_Arab",
    "uk": "ukr_Cyrl",
    "cs": "ces_Latn",
    "sv": "swe_Latn",
    "da": "dan_Latn",
    "fi": "fin_Latn",
    "hu": "hun_Latn",
    "ro": "ron_Latn",
    "el": "ell_Grek",
    "he": "heb_Hebr",
    "hi": "hin_Deva",
    "fil": "tgl_Latn",
    "tl": "tgl_Latn",
    "bg": "bul_Cyrl",
    "nb": "nob_Latn",
}


def _canonical_lang(code: str | None) -> str:
    if not code:
        return ""
    norm = code.strip().replace("_", "-").lower()
    if norm in ("auto", "und", "unknown"):
        return ""
    if norm in ("zh", "zh-cn", "zh-sg", "zh-hans"):
        return "zh-hans"
    if norm in ("zh-tw", "zh-hk", "zh-mo", "zh-hant"):
        return "zh-hant"
    if norm.startswith("en-"):
        return "en"
    if norm.startswith("ja-"):
        return "ja"
    return norm


def _to_flores(code: str | None) -> str | None:
    norm = _canonical_lang(code)
    if not norm:
        return None
    if norm in _FLORES_CODES:
        return _FLORES_CODES[norm]
    base = norm.split("-", 1)[0]
    return _FLORES_CODES.get(base)


def detect_source_language(text: str, hint: str | None = None) -> str:
    """Detect script/language directly from text so mislabeled ASR tags (e.g. 'en' on Japanese) route cleanly."""
    cleaned = text.strip()
    kana = hangul = hanzi = cyrillic = latin = german_marks = 0
    for ch in cleaned:
        o = ord(ch)
        if 0x3040 <= o <= 0x30FF or 0x31F0 <= o <= 0x31FF or 0xFF66 <= o <= 0xFF9F:
            kana += 1
        elif 0xAC00 <= o <= 0xD7AF or 0x1100 <= o <= 0x11FF:
            hangul += 1
        elif 0x4E00 <= o <= 0x9FFF or 0x3400 <= o <= 0x4DBF:
            hanzi += 1
        elif 0x0400 <= o <= 0x04FF:
            cyrillic += 1
        elif ("A" <= ch <= "Z") or ("a" <= ch <= "z"):
            latin += 1
        elif ch in "äöüßÄÖÜ":
            latin += 1
            german_marks += 1
    if kana >= 1:
        return "ja"
    if hangul >= 2 or (hangul >= 1 and hangul >= latin):
        return "ko"
    if cyrillic >= 2:
        return "ru"
    if hanzi >= 2 and hanzi >= latin:
        return "zh-hans"
    h = _canonical_lang(hint)
    if latin >= 2:
        if h and h not in ("zh-hans", "zh-hant", "ja", "ko", "ru"):
            return h
        if german_marks >= 1:
            return "de"
        return "en"
    return h or "en"


OPUS_NO_REPEAT_NGRAM_SIZE = 3
OPUS_MAX_DECODING_LENGTH_CAP = 128
NLLB_NO_REPEAT_NGRAM_SIZE = 3
NLLB_MAX_DECODING_LENGTH_CAP = 192


def is_pure_punctuation(text: str) -> bool:
    """Return True iff non-empty text contains no letters or digits (pure punctuation/symbols).

    Used to pass through inputs like '?', '???', '!', '...' unchanged so NMT models do not
    amplify punctuation echoes or hallucinate unrelated phrases. Real words/letters/digits
    (e.g. 'hi', 'idk', 'w', 'あ', 'はい', '123') always return False and still go to the model.
    """
    stripped = text.strip()
    if not stripped:
        return False
    for ch in stripped:
        if ch.isspace():
            continue
        if unicodedata.category(ch)[0] in ("L", "N"):
            return False
    return True


def opus_max_decoding_length(src_token_count: int) -> int:
    """Compute a dynamic decoding length cap for OPUS-MT based on source SentencePiece tokens."""
    if src_token_count <= 0:
        return 8
    if src_token_count <= 3:
        return min(OPUS_MAX_DECODING_LENGTH_CAP, src_token_count * 2 + 6)
    return min(OPUS_MAX_DECODING_LENGTH_CAP, max(16, src_token_count * 3 + 8))


def nllb_max_decoding_length(src_token_count: int) -> int:
    """Compute a dynamic decoding length cap for NLLB-200 (includes leading target language token)."""
    if src_token_count <= 0:
        return 12
    if src_token_count <= 3:
        return min(NLLB_MAX_DECODING_LENGTH_CAP, src_token_count * 3 + 10)
    return min(NLLB_MAX_DECODING_LENGTH_CAP, max(20, src_token_count * 4 + 12))


def _strip_orphaned_variation_selectors(text: str) -> str:
    """Remove stray U+FE0E/U+FE0F left behind when a preceding emoji/symbol was dropped as <unk>."""
    if "\ufe0f" not in text and "\ufe0e" not in text:
        return text
    out: list[str] = []
    n = len(text)
    for i, ch in enumerate(text):
        if ch in ("\ufe0e", "\ufe0f"):
            if not out:
                continue
            prev = out[-1]
            prev_cat = unicodedata.category(prev)
            next_ch = text[i + 1] if i + 1 < n else ""
            is_keycap_base = prev in "0123456789#*" and next_ch == "\u20e3"
            is_symbol_base = prev_cat[0] == "S" or prev in ("\u203c", "\u2049", "\u2139")
            if not (is_symbol_base or is_keycap_base):
                continue
        out.append(ch)
    return "".join(out)


def decode_nllb_hypothesis(sp: Any, hypothesis: list[str] | tuple[str, ...], tgt_flores: str) -> str:
    """Decode an NLLB CT2 hypothesis while stripping leading language prefix and all SP-unknown tokens.

    CT2's NLLB vocabulary (256,206) contains 206 FLORES language codes plus special tokens that
    SentencePiece (256,000) maps to unk_id and decodes as '⁇' (U+2047). Dropping every token
    unknown to SentencePiece before decode guarantees '⁇' never leaks into output.
    """
    hyp = list(hypothesis)
    if hyp and hyp[0] == tgt_flores:
        hyp = hyp[1:]

    unk_id = sp.unk_id()
    is_unknown_fn = getattr(sp, "is_unknown", None)
    filtered: list[str] = []
    dropped_leading_unk = False
    seen_content = False

    for tok in hyp:
        tid = sp.piece_to_id(tok)
        is_unk = bool(is_unknown_fn(tid)) if callable(is_unknown_fn) else (tid == unk_id)
        if is_unk or tid == unk_id:
            if not seen_content:
                dropped_leading_unk = True
            continue
        if tok != "▁":
            seen_content = True
        filtered.append(tok)

    out = sp.decode(filtered).strip()
    if dropped_leading_unk:
        out = out.lstrip(" ,，、;；:：").strip()
    if "\u2047" in out:
        out = out.replace("\u2047", "").strip()
    out = _strip_orphaned_variation_selectors(out).strip()
    return out


class NllbCt2Translator:
    """Lazy-loaded CTranslate2 INT8 NLLB-200-distilled-600M multilingual translator (0 VRAM pure CPU)."""

    def __init__(self, models_dir: pathlib.Path, threads: int = 6) -> None:
        self.models_dir = models_dir
        self.threads = threads
        self._lock = threading.Lock()
        self._translator = None
        self._sp = None
        self._cache: collections.OrderedDict[str, str] = collections.OrderedDict()
        self._cache_max = 512

    def is_available(self) -> bool:
        return find_model_path("nllb_200_600m_zh", self.models_dir) is not None

    def unload(self) -> None:
        with self._lock:
            self._translator = None
            self._sp = None
            self._cache.clear()
        gc.collect()

    def _ensure_loaded(self) -> None:
        if self._translator is not None:
            return
        model_dir = find_model_path("nllb_200_600m_zh", self.models_dir)
        if model_dir is None:
            raise FileNotFoundError(
                "Local NLLB-200-distilled-600M (CT2 INT8) model is not installed. Download it in VRCS Local Models."
            )
        import ctranslate2
        import sentencepiece as spm

        self._translator = ctranslate2.Translator(
            str(model_dir),
            device="cpu",
            compute_type="int8",
            inter_threads=1,
            intra_threads=self.threads,
        )
        self._sp = spm.SentencePieceProcessor(
            model_proto=(model_dir / "sentencepiece.bpe.model").read_bytes()
        )
        # Warmup quick ja->zh
        toks = ["jpn_Jpan"] + self._sp.encode("こんにちは", out_type=str) + ["</s>"]
        self._translator.translate_batch([toks], target_prefix=[["zho_Hans"]], beam_size=1, max_decoding_length=16)

    def translate(
        self,
        text: str,
        source_language: str | None = None,
        target_language: str = "zh-Hans",
        beam_size: int = 1,
    ) -> tuple[str, float]:
        cleaned = text.strip()
        if not cleaned:
            return "", 0.0
        if is_pure_punctuation(cleaned):
            return cleaned, 0.0
        src_lang = detect_source_language(cleaned, source_language)
        tgt_lang = _canonical_lang(target_language) or "zh-hans"
        if src_lang == tgt_lang or (src_lang.startswith("zh") and tgt_lang.startswith("zh")):
            return cleaned, 0.1
        src_flores = _to_flores(src_lang) or "eng_Latn"
        tgt_flores = _to_flores(tgt_lang) or "zho_Hans"
        cache_key = f"{src_flores}->{tgt_flores}:{beam_size}:{cleaned}"
        with self._lock:
            cached = self._cache.get(cache_key)
            if cached is not None:
                self._cache.move_to_end(cache_key)
                return cached, 0.1
            t0 = time.perf_counter()
            self._ensure_loaded()
            src_pieces = self._sp.encode(cleaned, out_type=str)
            toks = [src_flores] + src_pieces + ["</s>"]
            max_len = nllb_max_decoding_length(len(src_pieces))
            eff_beam = max(1, min(beam_size, 4))
            res = self._translator.translate_batch(
                [toks],
                target_prefix=[[tgt_flores]],
                beam_size=eff_beam,
                max_decoding_length=max_len,
                no_repeat_ngram_size=NLLB_NO_REPEAT_NGRAM_SIZE,
            )
            out = decode_nllb_hypothesis(self._sp, res[0].hypotheses[0], tgt_flores)
            if not out:
                # Single on-demand retry with disable_unk=True when first pass emitted only <unk>/orphan punct
                res_fallback = self._translator.translate_batch(
                    [toks],
                    target_prefix=[[tgt_flores]],
                    beam_size=eff_beam,
                    max_decoding_length=max_len,
                    no_repeat_ngram_size=NLLB_NO_REPEAT_NGRAM_SIZE,
                    disable_unk=True,
                )
                out = decode_nllb_hypothesis(self._sp, res_fallback[0].hypotheses[0], tgt_flores)
            dt_ms = (time.perf_counter() - t0) * 1000.0
            self._cache[cache_key] = out
            if len(self._cache) > self._cache_max:
                self._cache.popitem(last=False)
            return out, dt_ms


class OpusMtTranslator:
    """Lazy-loaded CTranslate2 INT8 OPUS-MT (en->zh) translator with LRU cache."""

    def __init__(self, models_dir: pathlib.Path, threads: int = 6) -> None:
        self.models_dir = models_dir
        self.threads = threads
        self._lock = threading.Lock()
        self._translator = None
        self._sp_src = None
        self._sp_tgt = None
        self._cache: collections.OrderedDict[str, str] = collections.OrderedDict()
        self._cache_max = 512

    def is_available(self) -> bool:
        return find_model_path("opus_mt_en_zh", self.models_dir) is not None

    def unload(self) -> None:
        with self._lock:
            self._translator = None
            self._sp_src = None
            self._sp_tgt = None
            self._cache.clear()
        gc.collect()

    def _ensure_loaded(self) -> None:
        if self._translator is not None:
            return
        model_dir = find_model_path("opus_mt_en_zh", self.models_dir)
        if model_dir is None:
            raise FileNotFoundError(
                "Local OPUS-MT (en->zh) model is not installed. Download it in VRCS settings."
            )
        import ctranslate2
        import sentencepiece as spm

        self._translator = ctranslate2.Translator(
            str(model_dir),
            device="cpu",
            inter_threads=1,
            intra_threads=self.threads,
        )
        self._sp_src = spm.SentencePieceProcessor(model_proto=(model_dir / "source.spm").read_bytes())
        self._sp_tgt = spm.SentencePieceProcessor(model_proto=(model_dir / "target.spm").read_bytes())
        # Warmup
        self._translator.translate_batch([self._sp_src.encode("Hi", out_type=str) + ["</s>"]], beam_size=1)

    def translate(self, text: str, beam_size: int = 1) -> tuple[str, float]:
        cleaned = text.strip()
        if not cleaned:
            return "", 0.0
        if is_pure_punctuation(cleaned):
            return cleaned, 0.0
        cache_key = f"{beam_size}:{cleaned}"
        with self._lock:
            cached = self._cache.get(cache_key)
            if cached is not None:
                self._cache.move_to_end(cache_key)
                return cached, 0.1
            t0 = time.perf_counter()
            self._ensure_loaded()
            src_pieces = self._sp_src.encode(cleaned, out_type=str)
            toks = src_pieces + ["</s>"]
            max_len = opus_max_decoding_length(len(src_pieces))
            res = self._translator.translate_batch(
                [toks],
                beam_size=beam_size,
                max_decoding_length=max_len,
                no_repeat_ngram_size=OPUS_NO_REPEAT_NGRAM_SIZE,
            )
            out = self._sp_tgt.decode(res[0].hypotheses[0]).strip()
            dt_ms = (time.perf_counter() - t0) * 1000.0
            self._cache[cache_key] = out
            if len(self._cache) > self._cache_max:
                self._cache.popitem(last=False)
            return out, dt_ms


class SpeakerEmbeddingService:
    """Lazy-loaded 3D-Speaker CAM++ ONNX speaker embedding extractor (~25ms CPU)."""

    def __init__(self, models_dir: pathlib.Path, threads: int = 4) -> None:
        self.models_dir = models_dir
        self.threads = max(2, min(threads, 6))
        self._lock = threading.Lock()
        self._extractor = None
        self._dim = 192

    def is_available(self) -> bool:
        return find_model_path("speaker_campplus_zh_en", self.models_dir) is not None

    def unload(self) -> None:
        with self._lock:
            self._extractor = None
        gc.collect()

    def _ensure_loaded(self) -> None:
        if self._extractor is not None:
            return
        model_path = find_model_path("speaker_campplus_zh_en", self.models_dir)
        if model_path is None:
            raise FileNotFoundError(
                "Speaker voiceprint model (3D-Speaker CAM++) is not installed. Download it in VRCS Local Models."
            )
        import sherpa_onnx

        cfg = sherpa_onnx.SpeakerEmbeddingExtractorConfig(
            model=str(model_path),
            num_threads=self.threads,
            provider="cpu",
        )
        self._extractor = sherpa_onnx.SpeakerEmbeddingExtractor(cfg)
        self._dim = int(self._extractor.dim)

    def extract(self, pcm_f32_bytes: bytes, sample_rate: int = 16000) -> dict[str, Any]:
        import numpy as np

        if len(pcm_f32_bytes) < 4:
            return {"too_short": True, "duration_sec": 0.0}
        samples = np.frombuffer(pcm_f32_bytes, dtype=np.float32).copy()
        sr = max(int(sample_rate), 1)
        raw_dur = len(samples) / float(sr)
        if raw_dur < 0.45:
            return {"too_short": True, "duration_sec": round(raw_dur, 2)}

        # 1) Remove DC offset so mic/game loopback bias doesn't skew FBank features
        samples -= float(np.mean(samples))

        # 2) Frame-level active speech selection (20ms frames, ±100ms hangover)
        #    Strips leading/trailing silence & low-energy BGM pauses that dilute CAM++ voiceprints.
        frame_len = max(1, int(sr * 0.02))
        n_frames = len(samples) // frame_len
        if n_frames >= 4:
            framed = samples[: n_frames * frame_len].reshape(n_frames, frame_len)
            frame_rms = np.sqrt(np.mean(framed * framed, axis=1))
            p95 = float(np.percentile(frame_rms, 95))
            if p95 < 0.008:
                return {"too_short": True, "duration_sec": round(raw_dur, 2), "silent": True}
            speech_thr = max(0.008, p95 * 0.16)
            active = frame_rms >= speech_thr
            if np.any(active):
                # Dilate ±5 frames (±100ms) to preserve consonant onsets & tails
                pad = 5
                dilated = np.convolve(active.astype(np.int32), np.ones(pad * 2 + 1, dtype=np.int32), mode="same") > 0
                voiced = framed[dilated].reshape(-1)
            else:
                voiced = samples
        else:
            peak = float(np.max(np.abs(samples))) if samples.size else 0.0
            if peak < 0.008:
                return {"too_short": True, "duration_sec": round(raw_dur, 2), "silent": True}
            voiced = samples

        voiced_dur = len(voiced) / float(sr)
        if voiced_dur < 0.45:
            return {"too_short": True, "duration_sec": round(voiced_dur, 2)}

        # 3) RMS loudness normalization (stabilizes quiet vs loud lines of the same speaker)
        rms = float(np.sqrt(np.mean(voiced * voiced)))
        if rms < 0.004:
            return {"too_short": True, "duration_sec": round(voiced_dur, 2), "silent": True}
        voiced = np.clip(voiced * (0.10 / rms), -0.99, 0.99).astype(np.float32, copy=False)

        with self._lock:
            t0 = time.perf_counter()
            self._ensure_loaded()
            st = self._extractor.create_stream()
            st.accept_waveform(sr, voiced.tolist())
            st.input_finished()
            if not self._extractor.is_ready(st):
                return {"too_short": True, "duration_sec": round(voiced_dur, 2)}
            vec = np.array(self._extractor.compute(st), dtype=np.float32)
            norm = float(np.linalg.norm(vec))
            if norm <= 1e-8:
                return {"too_short": True, "duration_sec": round(voiced_dur, 2)}
            vec = vec / norm
            dt_ms = (time.perf_counter() - t0) * 1000.0
        return {
            "embedding": vec.tolist(),
            "dim": int(vec.shape[0]),
            "duration_sec": round(voiced_dur, 2),
            "raw_duration_sec": round(raw_dur, 2),
            "elapsed_ms": round(dt_ms, 1),
        }


class WorkerProcessHandle:
    """Manages one isolated ASR worker subprocess (either sherpa or moonshine) per WebSocket session."""

    def __init__(self, family: str, models_dir: pathlib.Path, threads: int = 6) -> None:
        self.family = family
        self.models_dir = models_dir
        self.threads = threads
        self.proc: asyncio.subprocess.Process | None = None

    async def start_and_load(self, engine: str, language: str) -> dict[str, Any]:
        script = pathlib.Path(__file__).with_name(
            "worker_moonshine.py" if self.family == "moonshine" else "worker_sherpa.py"
        )
        env = os.environ.copy()
        env["PYTHONUTF8"] = "1"
        env["PYTHONIOENCODING"] = "utf-8"
        creationflags = 0x08000000 if sys.platform == "win32" else 0  # CREATE_NO_WINDOW
        self.proc = await asyncio.create_subprocess_exec(
            sys.executable,
            "-u",
            str(script),
            stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
            env=env,
            creationflags=creationflags,
        )
        await self.send_json(
            {
                "cmd": "load",
                "engine": engine,
                "language": language,
                "models_dir": str(self.models_dir),
                "threads": self.threads,
            }
        )
        # Wait for ready or error
        assert self.proc.stdout is not None
        while True:
            raw = await asyncio.wait_for(self.proc.stdout.readline(), timeout=120.0)
            if not raw:
                stderr_txt = ""
                if self.proc.stderr:
                    stderr_txt = (await self.proc.stderr.read()).decode("utf-8", errors="replace")[:400]
                raise RuntimeError(f"ASR worker exited during load: {stderr_txt}")
            line = raw.decode("utf-8", errors="replace").strip()
            if not line or not line.startswith("{"):
                continue
            ev = json.loads(line)
            if ev.get("type") == "ready":
                return ev
            if ev.get("type") == "error":
                raise RuntimeError(ev.get("detail", "Worker load failed"))

    async def send_json(self, payload: dict[str, Any]) -> None:
        if self.proc and self.proc.stdin:
            data = (json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8")
            self.proc.stdin.write(data)
            await self.proc.stdin.drain()

    async def read_event(self) -> dict[str, Any] | None:
        if not self.proc or not self.proc.stdout:
            return None
        while True:
            raw = await self.proc.stdout.readline()
            if not raw:
                return None
            line = raw.decode("utf-8", errors="replace").strip()
            if not line or not line.startswith("{"):
                continue
            try:
                return json.loads(line)
            except Exception:
                continue

    async def stop(self) -> None:
        if self.proc is None:
            return
        try:
            await self.send_json({"cmd": "shutdown"})
            await asyncio.wait_for(self.proc.wait(), timeout=2.0)
        except Exception:
            try:
                self.proc.kill()
            except Exception:
                pass
        finally:
            self.proc = None


def build_app(models_dir: pathlib.Path, threads: int, token: str) -> web.Application:
    downloads = DownloadManager(models_dir)
    opus = OpusMtTranslator(models_dir, threads=threads)
    nllb = NllbCt2Translator(models_dir, threads=threads)
    speaker_id = SpeakerEmbeddingService(models_dir, threads=threads)

    @web.middleware
    async def auth_middleware(request: web.Request, handler):
        if token and request.path != "/health":
            supplied = request.headers.get("Authorization", "")
            q_tok = request.query.get("token", "")
            if supplied != f"Bearer {token}" and q_tok != token:
                return web.json_response({"error": "unauthorized"}, status=401)
        return await handler(request)

    app = web.Application(middlewares=[auth_middleware], client_max_size=8 * 1024 * 1024)

    async def health(_req: web.Request) -> web.Response:
        hy_mt_path = find_model_path("hy_mt_1_8b", models_dir)
        return web.json_response(
            {
                "status": "ok",
                "models_dir": str(models_dir),
                "opus_mt_installed": opus.is_available(),
                "nllb_200_installed": nllb.is_available(),
                "hy_mt_installed": hy_mt_path is not None,
                "hy_mt_model_path": str(hy_mt_path) if hy_mt_path else None,
                "speaker_id_installed": speaker_id.is_available(),
                "engines": [s.id for s in MODEL_SPECS.values() if s.kind == "asr"],
            }
        )

    async def list_models(_req: web.Request) -> web.Response:
        return web.json_response({"models": downloads.status_all()})

    async def download_model(req: web.Request) -> web.Response:
        model_id = req.match_info["id"]
        lang = None
        if req.can_read_body:
            try:
                body = await req.json()
                lang = body.get("language")
            except Exception:
                pass
        try:
            res = downloads.start_download(model_id, language=lang)
            return web.json_response(res)
        except ValueError as exc:
            return web.json_response({"error": str(exc)}, status=404)

    async def delete_model(req: web.Request) -> web.Response:
        model_id = req.match_info["id"]
        if model_id == "opus_mt_en_zh":
            opus.unload()
        elif model_id == "nllb_200_600m_zh":
            nllb.unload()
        elif model_id == "speaker_campplus_zh_en":
            speaker_id.unload()
        try:
            res = await asyncio.to_thread(downloads.delete_model, model_id)
            return web.json_response(res)
        except ValueError as exc:
            return web.json_response({"error": str(exc)}, status=404)
        except RuntimeError as exc:
            return web.json_response({"error": str(exc)}, status=409)
        except Exception as exc:
            return web.json_response({"error": str(exc)}, status=500)

    async def opus_translate(req: web.Request) -> web.Response:
        try:
            body = await req.json()
        except Exception:
            return web.json_response({"error": "invalid json"}, status=400)
        text = str(body.get("text") or "").strip()
        beam_size = int(body.get("beam_size", 1))
        source_language = body.get("source_language")
        target_language = str(body.get("target_language") or "zh-Hans").strip()
        engine_pref = str(body.get("engine") or "auto").strip().lower()
        if not text:
            return web.json_response({"text": "", "elapsed_ms": 0.0, "model": "none"})

        src = detect_source_language(text, source_language)
        tgt = _canonical_lang(target_language) or "zh-hans"
        if src == tgt or (src.startswith("zh") and tgt.startswith("zh")):
            return web.json_response(
                {
                    "text": text,
                    "elapsed_ms": 0.1,
                    "source_language": src,
                    "model": "passthrough",
                }
            )

        is_en_to_zh = src == "en" and tgt in ("zh-hans", "zh-hant")
        if engine_pref == "opus_mt" and not is_en_to_zh:
            return web.json_response(
                {
                    "error": f"OPUS-MT only supports English to Chinese ({src}->{tgt})",
                    "code": "opus_mt.unsupported_language",
                },
                status=422,
            )

        wants_opus = engine_pref == "opus_mt" or (engine_pref == "auto" and is_en_to_zh)
        try:
            if wants_opus and opus.is_available():
                translated, dt_ms = await asyncio.to_thread(opus.translate, text, beam_size)
                return web.json_response(
                    {
                        "text": translated,
                        "elapsed_ms": round(dt_ms, 1),
                        "source_language": src,
                        "model": "opus-mt-en-zh-ct2-int8",
                    }
                )
            if engine_pref != "opus_mt" and nllb.is_available():
                translated, dt_ms = await asyncio.to_thread(
                    nllb.translate, text, src, target_language, beam_size
                )
                return web.json_response(
                    {
                        "text": translated,
                        "elapsed_ms": round(dt_ms, 1),
                        "source_language": src,
                        "model": "nllb-200-distilled-600M-ct2-int8",
                    }
                )
            if wants_opus:
                return web.json_response(
                    {
                        "error": "OPUS-MT (en->zh) model is not installed. Download it in VRCS Local Models.",
                        "code": "opus_mt.not_installed",
                    },
                    status=503,
                )
            return web.json_response(
                {
                    "error": f"Multilingual local fast draft ({src}->{tgt}) requires NLLB-200-distilled-600M (CT2 INT8). Download it in VRCS Local Models.",
                    "code": "nllb_200.not_installed",
                },
                status=503,
            )
        except FileNotFoundError as exc:
            return web.json_response({"error": str(exc), "code": "opus_mt.not_installed"}, status=503)
        except Exception as exc:
            return web.json_response({"error": str(exc)}, status=500)

    async def ws_asr(req: web.Request) -> web.WebSocketResponse:
        engine = req.query.get("engine", "sensevoice_small").strip()
        language = req.query.get("language", "auto").strip()
        spec = MODEL_SPECS.get(engine)
        if spec is None or spec.kind != "asr":
            return web.json_response({"error": f"Unknown ASR engine: {engine}"}, status=400)

        ws = web.WebSocketResponse(max_msg_size=8 * 1024 * 1024)
        await ws.prepare(req)

        worker = WorkerProcessHandle(spec.family, models_dir, threads=threads)
        try:
            ready_ev = await worker.start_and_load(engine, language)
            await ws.send_json(ready_ev)
        except Exception as exc:
            await ws.send_json({"type": "error", "detail": str(exc)})
            await ws.close()
            await worker.stop()
            return ws

        async def pump_worker_to_ws() -> None:
            while True:
                ev = await worker.read_event()
                if ev is None:
                    break
                if ws.closed:
                    break
                await ws.send_json(ev)

        pump_task = asyncio.create_task(pump_worker_to_ws())
        utterance_seq = 0
        current_uid = f"{engine}-1"

        try:
            async for msg in ws:
                if msg.type == WSMsgType.BINARY:
                    # Binary frame = raw 16kHz float32 little-endian PCM
                    await worker.send_json(
                        {
                            "cmd": "audio",
                            "format": "f32",
                            "pcm_b64": base64.b64encode(msg.data).decode("ascii"),
                            "utterance_id": current_uid,
                        }
                    )
                elif msg.type == WSMsgType.TEXT:
                    data = json.loads(msg.data)
                    mtype = data.get("type")
                    if mtype == "commit":
                        await worker.send_json({"cmd": "commit", "utterance_id": current_uid})
                        utterance_seq += 1
                        current_uid = f"{engine}-{utterance_seq + 1}"
                    elif mtype == "reset":
                        await worker.send_json({"cmd": "reset"})
                        utterance_seq += 1
                        current_uid = f"{engine}-{utterance_seq + 1}"
                    elif mtype == "ping":
                        await ws.send_json({"type": "pong"})
                elif msg.type in (WSMsgType.CLOSE, WSMsgType.ERROR):
                    break
        finally:
            pump_task.cancel()
            try:
                await pump_task
            except BaseException:
                pass
            await worker.stop()
        return ws

    async def speaker_embed(req: web.Request) -> web.Response:
        try:
            sample_rate = int(req.query.get("sample_rate", "16000"))
            raw = await req.read()
            if req.content_type == "application/json":
                body = json.loads(raw.decode("utf-8"))
                sample_rate = int(body.get("sample_rate", sample_rate))
                raw = base64.b64decode(body.get("pcm_b64", ""))
            res = await asyncio.to_thread(speaker_id.extract, raw, sample_rate)
            return web.json_response(res)
        except FileNotFoundError as exc:
            return web.json_response({"error": str(exc), "code": "speaker_id.not_installed"}, status=503)
        except Exception as exc:
            return web.json_response({"error": str(exc)}, status=500)

    app.router.add_get("/health", health)
    app.router.add_get("/v1/models", list_models)
    app.router.add_post("/v1/models/{id}/download", download_model)
    app.router.add_delete("/v1/models/{id}", delete_model)
    app.router.add_post("/v1/opus-mt/translate", opus_translate)
    app.router.add_post("/v1/local-mt/translate", opus_translate)
    app.router.add_post("/v1/speaker/embed", speaker_embed)
    app.router.add_get("/ws/asr", ws_asr)
    return app


def _start_parent_watchdog(parent_pid: int) -> None:
    """Exit immediately if parent VRCS process terminates or crashes, preventing locked .pyd files."""
    if parent_pid <= 0:
        return

    def _watch() -> None:
        if sys.platform == "win32":
            try:
                import ctypes

                SYNCHRONIZE = 0x00100000
                INFINITE = 0xFFFFFFFF
                kernel32 = ctypes.windll.kernel32
                handle = kernel32.OpenProcess(SYNCHRONIZE, False, int(parent_pid))
                if handle:
                    kernel32.WaitForSingleObject(handle, INFINITE)
                    kernel32.CloseHandle(handle)
                os._exit(0)
            except Exception:
                pass
        while True:
            time.sleep(1.0)
            try:
                os.kill(parent_pid, 0)
            except OSError:
                os._exit(0)

    t = threading.Thread(target=_watch, name="parent-watchdog", daemon=True)
    t.start()


def main() -> None:
    parser = argparse.ArgumentParser(description="VRCS Local Streaming ASR & OPUS-MT Engine")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=18765)
    parser.add_argument("--models-dir", default="")
    parser.add_argument("--threads", type=int, default=6)
    parser.add_argument("--token", default="")
    parser.add_argument("--parent-pid", type=int, default=0)
    args = parser.parse_args()

    if args.parent_pid > 0:
        _start_parent_watchdog(args.parent_pid)

    if args.models_dir:
        models_dir = pathlib.Path(args.models_dir)
    else:
        default_local = pathlib.Path(__file__).resolve().parent.parent.parent / "models"
        models_dir = default_local if default_local.exists() else pathlib.Path.cwd() / "models"
    models_dir.mkdir(parents=True, exist_ok=True)

    app = build_app(models_dir=models_dir, threads=args.threads, token=args.token)
    web.run_app(app, host=args.host, port=args.port, print=lambda s: print(s, flush=True))


if __name__ == "__main__":
    main()
