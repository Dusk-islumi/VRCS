"""Model registry, discovery, and download manager for VRCS Local Streaming Engine."""

from __future__ import annotations

import os
import pathlib
import shutil
import tarfile
import threading
from dataclasses import asdict, dataclass
from typing import Any

import httpx


@dataclass(frozen=True)
class ModelSpec:
    id: str
    name: str
    family: str  # "sherpa" | "moonshine" | "opus_mt"
    kind: str  # "asr" | "translation"
    languages: tuple[str, ...]
    default_language: str
    manual_language_required: bool
    folder_name: str
    download_url: str
    approx_bytes: int
    description: str


MODEL_SPECS: dict[str, ModelSpec] = {
    "sensevoice_small": ModelSpec(
        id="sensevoice_small",
        name="SenseVoice-Small (INT8)",
        family="sherpa",
        kind="asr",
        languages=("auto", "en", "ja", "zh", "ko", "yue"),
        default_language="auto",
        manual_language_required=False,
        folder_name="sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17",
        download_url="https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2",
        approx_bytes=240_500_000,
        description="中/日/韩/粤/英自动免切，纯 CPU 极速低内存（实测峰值约 0.4 GB），支持滑窗草稿；干净语音表现均衡，嘈杂英语较弱",
    ),
    "funasr_nano": ModelSpec(
        id="funasr_nano",
        name="Fun-ASR-Nano-2512 (INT8)",
        family="sherpa",
        kind="asr",
        languages=("auto", "en", "ja", "zh", "yue"),
        default_language="auto",
        manual_language_required=False,
        folder_name="sherpa-onnx-funasr-nano-int8-2025-12-30",
        download_url="https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-funasr-nano-int8-2025-12-30.tar.bz2",
        approx_bytes=1_018_700_000,
        description="中/英/日/粤自动免切（不含韩语），标点与口语准确率高；纯 CPU 推理偏慢、内存占用较高（峰值约 1.6 GB）",
    ),
    "parakeet_tdt_en": ModelSpec(
        id="parakeet_tdt_en",
        name="NVIDIA Parakeet-TDT-0.6B-v2 (INT8)",
        family="sherpa",
        kind="asr",
        languages=("en",),
        default_language="en",
        manual_language_required=False,
        folder_name="sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8",
        download_url="https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2",
        approx_bytes=661_500_000,
        description="纯英语本地高精度首选，嘈杂背景与快语速下抗噪出色、标点大小写自然，纯 CPU 运行（峰值约 1.0 GB）",
    ),
    "moonshine_v2_medium": ModelSpec(
        id="moonshine_v2_medium",
        name="Moonshine v2 Medium Streaming (中/英/日手动切换)",
        family="moonshine",
        kind="asr",
        languages=("en", "ja", "zh"),
        default_language="en",
        manual_language_required=True,
        folder_name="moonshine:medium",
        download_url="moonshine://auto",
        approx_bytes=423_500_000,
        description="低负载真流式（英 Medium / 日 Small / 中 Tiny），需手动切换语种；日语与干净英语较准，中文为 Tiny 版偏基础且无标点",
    ),
    "moonshine_v2_small_en": ModelSpec(
        id="moonshine_v2_small_en",
        name="Moonshine v2 Small (EN)",
        family="moonshine",
        kind="asr",
        languages=("en",),
        default_language="en",
        manual_language_required=False,
        folder_name="moonshine:small:en",
        download_url="moonshine://small/en",
        approx_bytes=142_500_000,
        description="纯英语轻量真流式，纯 CPU 低占用（峰值约 0.34 GB）、出字快；抗噪与生僻词准确率低于 Parakeet",
    ),
    "moonshine_v2_small_ja": ModelSpec(
        id="moonshine_v2_small_ja",
        name="Moonshine v2 Small (JA)",
        family="moonshine",
        kind="asr",
        languages=("ja",),
        default_language="ja",
        manual_language_required=False,
        folder_name="moonshine:small:ja",
        download_url="moonshine://small/ja",
        approx_bytes=121_800_000,
        description="纯日语轻量真流式，日语识别准确率高且内存占用小（峰值约 0.34 GB），输出不含句末标点",
    ),
    "opus_mt_en_zh": ModelSpec(
        id="opus_mt_en_zh",
        name="OPUS-MT (en→zh, INT8)",
        family="opus_mt",
        kind="translation",
        languages=("en",),
        default_language="en",
        manual_language_required=False,
        folder_name="opus-mt-en-zh-ct2-int8",
        download_url="hf://Zoowr/opus-mt-en-zh-ct2-int8",
        approx_bytes=84_200_000,
        description="极轻极快的纯 CPU 英译中模型（峰值约 160 MB），最适合句中极速草稿；专有名词易直译，不支持上下文",
    ),
    "nllb_200_600m_zh": ModelSpec(
        id="nllb_200_600m_zh",
        name="NLLB-200-distilled-600M (CT2 INT8)",
        family="nllb_ct2",
        kind="translation",
        languages=("auto", "ja", "ko", "de", "ru", "fr", "es", "en", "zh-Hans", "zh-Hant"),
        default_language="auto",
        manual_language_required=False,
        folder_name="nllb-200-distilled-600M-ct2-int8",
        download_url="hf://mijuanlo/nllb-200-distilled-600M-ct2-int8",
        approx_bytes=633_300_000,
        description="免 llama 运行时的多语种纯 CPU 翻译（覆盖 20+ 语种），但口语自然度弱于 PLaMo 且偶现生词缺字，适合作为多语草稿备选",
    ),
    "speaker_campplus_zh_en": ModelSpec(
        id="speaker_campplus_zh_en",
        name="3D-Speaker CAM++ 声纹识别",
        family="speaker_id",
        kind="speaker",
        languages=("auto",),
        default_language="auto",
        manual_language_required=False,
        folder_name="3dspeaker-campplus-zh-en-16k",
        download_url="https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
        approx_bytes=28_300_000,
        description="本地 192 维声纹特征提取模型，纯 CPU 极低开销（峰值约 130 MB），用于离线自动区分发言人并关联 VRCX 房间成员",
    ),
}


def candidate_model_dirs(primary_dir: pathlib.Path | None = None) -> list[pathlib.Path]:
    dirs: list[pathlib.Path] = []
    if primary_dir:
        dirs.append(primary_dir)
    env_dir = os.environ.get("VRCS_LOCAL_MODELS_DIR", "").strip()
    if env_dir:
        dirs.append(pathlib.Path(env_dir))
    # Auto-reuse sibling workspace models/ (e.g. f:\Vibe Coding\语音翻译\models)
    here = pathlib.Path(__file__).resolve().parent
    for cand in (
        here / "models",
        here.parent / "models",
        here.parent.parent / "models",
    ):
        dirs.append(cand)
    local_app = os.environ.get("LOCALAPPDATA", "").strip()
    if local_app:
        dirs.append(pathlib.Path(local_app) / "VRCS" / "models" / "local_streaming")
        dirs.append(pathlib.Path(local_app) / "VRCS" / "models")
    seen: set[str] = set()
    uniq: list[pathlib.Path] = []
    for d in dirs:
        key = str(d.resolve()) if d.exists() else str(d)
        if key not in seen:
            seen.add(key)
            uniq.append(d)
    return uniq


def _is_sherpa_installed(folder: pathlib.Path, model_id: str) -> bool:
    if not folder.is_dir():
        return False
    if model_id == "sensevoice_small":
        return (folder / "model.int8.onnx").is_file() and (folder / "tokens.txt").is_file()
    if model_id == "funasr_nano":
        return (folder / "llm.int8.onnx").is_file() and (folder / "encoder_adaptor.int8.onnx").is_file()
    if model_id == "parakeet_tdt_en":
        return (folder / "encoder.int8.onnx").is_file() and (folder / "joiner.int8.onnx").is_file()
    return False


def _is_opus_installed(folder: pathlib.Path) -> bool:
    return (
        folder.is_dir()
        and (folder / "model.bin").is_file()
        and (folder / "source.spm").is_file()
        and (folder / "target.spm").is_file()
    )


def _is_nllb_installed(folder: pathlib.Path) -> bool:
    return (
        folder.is_dir()
        and (folder / "model.bin").is_file()
        and (folder / "sentencepiece.bpe.model").is_file()
        and ((folder / "shared_vocabulary.json").is_file() or (folder / "shared_vocabulary.txt").is_file())
    )


def _find_hy_mt_gguf(folder: pathlib.Path) -> pathlib.Path | None:
    if not folder.is_dir():
        return None
    preferred = folder / "HY-MT1.5-1.8B-Q4_K_M.gguf"
    if preferred.is_file() and preferred.stat().st_size > 200_000_000:
        return preferred
    for f in sorted(folder.glob("*.gguf")):
        if f.stat().st_size > 200_000_000:
            return f
    return None


def _find_speaker_onnx(folder: pathlib.Path) -> pathlib.Path | None:
    if not folder.is_dir():
        return None
    for f in sorted(folder.glob("*.onnx")):
        if f.stat().st_size > 1_000_000:
            return f
    return None


def _moonshine_cache_root() -> pathlib.Path:
    local_app = os.environ.get("LOCALAPPDATA", "").strip()
    if local_app:
        return pathlib.Path(local_app) / "moonshine_voice" / "moonshine_voice" / "Cache" / "download.moonshine.ai" / "model"
    return pathlib.Path.home() / ".cache" / "moonshine_voice" / "download.moonshine.ai" / "model"


def _is_moonshine_cached(model_id: str, lang: str | None = None) -> bool:
    root = _moonshine_cache_root()
    if not root.exists():
        return False
    if model_id == "moonshine_v2_small_en":
        return any(root.glob("small-streaming-en/*/encoder.ort"))
    if model_id == "moonshine_v2_small_ja":
        return any(root.glob("small-streaming-ja/*/encoder.ort"))
    if model_id == "moonshine_v2_medium":
        if lang == "ja":
            return any(root.glob("small-streaming-ja/*/encoder.ort"))
        if lang == "zh":
            return any(root.glob("tiny-streaming-zh/*/encoder.ort"))
        return any(root.glob("medium-streaming-en/*/encoder.ort"))
    return False


def find_model_path(model_id: str, primary_dir: pathlib.Path | None = None) -> pathlib.Path | None:
    spec = MODEL_SPECS.get(model_id)
    if not spec:
        return None
    if spec.family == "moonshine":
        return _moonshine_cache_root() if _is_moonshine_cached(model_id) else None
    for base in candidate_model_dirs(primary_dir):
        for sub in (base / spec.folder_name, base / "local_streaming" / spec.folder_name):
            if spec.family == "sherpa" and _is_sherpa_installed(sub, model_id):
                return sub
            if spec.family == "opus_mt" and _is_opus_installed(sub):
                return sub
            if spec.family == "nllb_ct2" and _is_nllb_installed(sub):
                return sub
            if spec.family == "hy_mt_gguf":
                gguf = _find_hy_mt_gguf(sub)
                if gguf is not None:
                    return gguf
            if spec.family == "speaker_id":
                onnx = _find_speaker_onnx(sub)
                if onnx is not None:
                    return onnx
    return None


class DownloadManager:
    def __init__(self, target_root: pathlib.Path) -> None:
        self.target_root = target_root
        self.target_root.mkdir(parents=True, exist_ok=True)
        self._lock = threading.Lock()
        self._jobs: dict[str, dict[str, Any]] = {}

    def status_all(self) -> list[dict[str, Any]]:
        out = []
        with self._lock:
            jobs_copy = {k: dict(v) for k, v in self._jobs.items()}
        for spec in MODEL_SPECS.values():
            path = find_model_path(spec.id, self.target_root)
            job = jobs_copy.get(spec.id)
            if job and job.get("status") in ("downloading", "verifying"):
                status = job["status"]
                progress = job.get("progress", 0.0)
                downloaded = job.get("downloaded_bytes", 0)
                total = job.get("total_bytes", spec.approx_bytes)
                error = None
            elif path is not None:
                status = "installed"
                progress = 1.0
                downloaded = spec.approx_bytes
                total = spec.approx_bytes
                error = None
            elif job and job.get("status") == "error":
                status = "error"
                progress = 0.0
                downloaded = 0
                total = spec.approx_bytes
                error = job.get("error")
            else:
                status = "not_downloaded"
                progress = 0.0
                downloaded = 0
                total = spec.approx_bytes
                error = None
            item = asdict(spec)
            item.update(
                {
                    "status": status,
                    "progress": progress,
                    "downloaded_bytes": downloaded,
                    "total_bytes": total,
                    "error": error,
                    "installed_path": str(path) if path else None,
                }
            )
            out.append(item)
        return out

    def start_download(self, model_id: str, language: str | None = None) -> dict[str, Any]:
        spec = MODEL_SPECS.get(model_id)
        if not spec:
            raise ValueError(f"Unknown model id: {model_id}")
        with self._lock:
            existing = self._jobs.get(model_id)
            if existing and existing.get("status") in ("downloading", "verifying"):
                return dict(existing)
            self._jobs[model_id] = {
                "status": "downloading",
                "progress": 0.02,
                "downloaded_bytes": 0,
                "total_bytes": spec.approx_bytes,
                "error": None,
            }
        t = threading.Thread(
            target=self._run_download, args=(spec, language), daemon=True
        )
        t.start()
        return {"status": "downloading", "model_id": model_id}

    def delete_model(self, model_id: str) -> dict[str, Any]:
        spec = MODEL_SPECS.get(model_id)
        if not spec:
            raise ValueError(f"Unknown model id: {model_id}")
        with self._lock:
            existing = self._jobs.get(model_id)
            if existing and existing.get("status") in ("downloading", "verifying"):
                raise RuntimeError("Model is currently downloading or verifying")
            self._jobs.pop(model_id, None)

        removed = False
        if spec.family == "moonshine":
            root = _moonshine_cache_root()
            if root.exists():
                names = {
                    "moonshine_v2_small_en": ["small-streaming-en"],
                    "moonshine_v2_small_ja": ["small-streaming-ja"],
                    "moonshine_v2_medium": ["medium-streaming-en", "tiny-streaming-zh"],
                }.get(model_id, [])
                for name in names:
                    sub = root / name
                    if sub.exists():
                        shutil.rmtree(sub)
                        removed = True
        else:
            for base in candidate_model_dirs(self.target_root):
                for sub in (base / spec.folder_name, base / "local_streaming" / spec.folder_name):
                    if sub.is_dir():
                        shutil.rmtree(sub)
                        removed = True
                archive = base / f"{spec.folder_name}.tar.bz2"
                if archive.is_file():
                    archive.unlink(missing_ok=True)
        return {"status": "not_downloaded", "model_id": model_id, "removed": removed}

    def _update(self, model_id: str, **kwargs: Any) -> None:
        with self._lock:
            self._jobs.setdefault(model_id, {}).update(kwargs)

    def _run_download(self, spec: ModelSpec, language: str | None) -> None:
        try:
            if spec.family == "sherpa":
                self._download_sherpa(spec)
            elif spec.family == "opus_mt":
                self._download_opus(spec)
            elif spec.family == "nllb_ct2":
                self._download_nllb(spec)
            elif spec.family == "hy_mt_gguf":
                self._download_single_file(spec)
            elif spec.family == "moonshine":
                self._download_moonshine(spec, language)
            elif spec.family == "speaker_id":
                self._download_single_file(spec)
            self._update(spec.id, status="installed", progress=1.0, error=None)
        except Exception as exc:
            self._update(spec.id, status="error", error=str(exc))

    def _download_sherpa(self, spec: ModelSpec) -> None:
        archive = self.target_root / f"{spec.folder_name}.tar.bz2"
        with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(30.0, read=180.0)) as client:
            with client.stream("GET", spec.download_url) as resp:
                resp.raise_for_status()
                total = int(resp.headers.get("content-length", spec.approx_bytes))
                got = 0
                with open(archive, "wb") as f:
                    for chunk in resp.iter_bytes(chunk_size=512 * 1024):
                        f.write(chunk)
                        got += len(chunk)
                        self._update(
                            spec.id,
                            status="downloading",
                            downloaded_bytes=got,
                            total_bytes=total,
                            progress=min(0.90, got / max(total, 1)),
                        )
        self._update(spec.id, status="verifying", progress=0.92)
        with tarfile.open(archive, "r:bz2") as tf:
            tf.extractall(self.target_root)
        archive.unlink(missing_ok=True)

    def _download_opus(self, spec: ModelSpec) -> None:
        from huggingface_hub import hf_hub_download, snapshot_download

        target = self.target_root / spec.folder_name
        self._update(spec.id, status="downloading", progress=0.25)
        snapshot_download("Zoowr/opus-mt-en-zh-ct2-int8", local_dir=str(target))
        if not (target / "source.spm").exists():
            hf_hub_download("Helsinki-NLP/opus-mt-en-zh", "source.spm", local_dir=str(target))
        if not (target / "target.spm").exists():
            hf_hub_download("Helsinki-NLP/opus-mt-en-zh", "target.spm", local_dir=str(target))
        self._update(spec.id, status="verifying", progress=0.95)

    def _download_nllb(self, spec: ModelSpec) -> None:
        target = self.target_root / spec.folder_name
        target.mkdir(parents=True, exist_ok=True)
        files = [
            "config.json",
            "shared_vocabulary.json",
            "sentencepiece.bpe.model",
            "model.bin",
        ]
        repo = "mijuanlo/nllb-200-distilled-600M-ct2-int8"
        hf_endpoint = os.environ.get("HF_ENDPOINT", "https://huggingface.co").rstrip("/")
        total_est = spec.approx_bytes
        got_total = 0
        with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(30.0, read=240.0)) as client:
            for fname in files:
                final_path = target / fname
                if final_path.is_file() and final_path.stat().st_size > 0:
                    got_total += final_path.stat().st_size
                    continue
                tmp_path = target / f"{fname}.part"
                url = f"{hf_endpoint}/{repo}/resolve/main/{fname}"
                with client.stream("GET", url) as resp:
                    resp.raise_for_status()
                    with open(tmp_path, "wb") as f:
                        for chunk in resp.iter_bytes(chunk_size=512 * 1024):
                            f.write(chunk)
                            got_total += len(chunk)
                            self._update(
                                spec.id,
                                status="downloading",
                                downloaded_bytes=got_total,
                                total_bytes=max(total_est, got_total),
                                progress=min(0.95, got_total / max(total_est, 1)),
                            )
                tmp_path.replace(final_path)
        self._update(spec.id, status="verifying", progress=0.98)
        if not _is_nllb_installed(target):
            raise RuntimeError("NLLB-200-distilled-600M CT2 files incomplete after download")

    def _download_single_file(self, spec: ModelSpec) -> None:
        target = self.target_root / spec.folder_name
        target.mkdir(parents=True, exist_ok=True)
        fname = spec.download_url.rsplit("/", 1)[-1]
        tmp_path = target / f"{fname}.part"
        final_path = target / fname
        url = spec.download_url
        hf_endpoint = os.environ.get("HF_ENDPOINT", "").strip().rstrip("/")
        if hf_endpoint and url.startswith("https://huggingface.co/"):
            url = hf_endpoint + url[len("https://huggingface.co"):]
        with httpx.Client(follow_redirects=True, timeout=httpx.Timeout(30.0, read=240.0)) as client:
            with client.stream("GET", url) as resp:
                resp.raise_for_status()
                total = int(resp.headers.get("content-length", spec.approx_bytes))
                got = 0
                with open(tmp_path, "wb") as f:
                    for chunk in resp.iter_bytes(chunk_size=512 * 1024):
                        f.write(chunk)
                        got += len(chunk)
                        self._update(
                            spec.id,
                            status="downloading",
                            downloaded_bytes=got,
                            total_bytes=total,
                            progress=min(0.95, got / max(total, 1)),
                        )
        self._update(spec.id, status="verifying", progress=0.98)
        tmp_path.replace(final_path)

    def _download_moonshine(self, spec: ModelSpec, language: str | None) -> None:
        # Delegate to moonshine worker subprocess so master process never loads moonshine onnxruntime.dll
        import subprocess
        import sys

        langs = [language] if language in ("en", "ja", "zh") else list(spec.languages)
        script = pathlib.Path(__file__).with_name("worker_moonshine.py")
        for idx, lang in enumerate(langs):
            self._update(spec.id, status="downloading", progress=0.1 + 0.8 * (idx / max(len(langs), 1)))
            cmd = [sys.executable, str(script), "--download-only", "--engine", spec.id, "--language", lang]
            res = subprocess.run(cmd, capture_output=True, text=True, timeout=300)
            if res.returncode != 0:
                raise RuntimeError(res.stderr.strip() or res.stdout.strip() or "Moonshine download failed")
