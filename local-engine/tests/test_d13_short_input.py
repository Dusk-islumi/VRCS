"""D13 regression tests: OPUS-MT short-input repetition control & NLLB-200 U+2047 ('⁇') elimination.

Two test layers:
  1. Pure unit tests (no disk models required, always executed):
     - Dynamic max_decoding_length curves for OPUS-MT (cap 128) and NLLB-200 (cap 192)
     - OpusMtTranslator.translate decode args (no_repeat_ngram_size, dynamic max_decoding_length, no repetition_penalty)
     - NllbCt2Translator.translate invariants (src_flores + '</s>', target_prefix=[[tgt_flores]], no disable_unk)
     - decode_nllb_hypothesis unknown-token / FLORES-code stripping & orphan leading punctuation cleanup
     - Pure punctuation passthrough vs real short-word/numeric non-skipping guarantees
     - 2-gram repetition detector sanity checks
  2. Real-model integration tests (auto-run when disk models & ctranslate2/sentencepiece exist):
     - Full corpus from evidence/short-input-diag.txt (OPUS A/B + NLLB C/D)
     - Full sentences from evidence/opus-diag.txt and evidence/nllb-diag.txt
     - 45-65 token multi-clause English long sentences (no tail truncation vs no-penalty baseline)
     - Normal reduplications (wait wait, very good very good, bye bye, good good)
     - NLLB emoji sentence (zero U+2047 and no filler repetition after removing disable_unk)
     - Exhaustive check of all CT2 shared_vocabulary tokens unknown to SentencePiece
"""

from __future__ import annotations

import collections
import json
import os
import pathlib
import sys
import types
import unittest
from typing import Any

LOCAL_ENGINE_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(LOCAL_ENGINE_DIR) not in sys.path:
    sys.path.insert(0, str(LOCAL_ENGINE_DIR))

import engine_server as es  # noqa: E402
from model_registry import find_model_path  # noqa: E402


# --- Shared test corpora (matching evidence/short-input-diag.txt, opus-diag.txt, nllb-diag.txt) ---

OPUS_SHORT_CORPUS: list[str] = [
    "?", "??", "???", "huh?", "huh", "what?", "what", "yeah", "ok", "okay",
    "hey", "hi", "hello", "no", "yes", "lol", "haha", "wait", "oh", "hmm",
    "nice", "thanks", "wut", "idk", "brb", "afk", "gg", "omg", "sorry", "bye",
    "!", "...", "?", "Hey!", "Nice!", "Thank you", "I'm sorry",
]

OPUS_FULL_SENTENCES: list[str] = [
    "Hey guys, welcome to the world! Can you hear me okay?",
    "Nice avatar! Wait, where did everyone go?",
    "Hold on, my headset battery is almost dead.",
]

# 45-65 token multi-clause sentences with required trailing-clause keywords (guards against tail truncation)
OPUS_LONG_MULTI_CLAUSE_SENTENCES: list[tuple[str, tuple[str, ...]]] = [
    (
        "The quick brown fox jumps over the lazy dog, and then the dog wakes up and chases the fox "
        "around the garden until they both get tired and fall asleep under the big oak tree at the "
        "edge of the field, where the birds are singing and the wind is blowing gently through the leaves.",
        ("鸟", "风", "叶"),
    ),
    (
        "The restaurant we went to last night was really crowded, and we had to wait for almost an hour "
        "before we got a table, but the food was so good that none of us complained, and we all agreed "
        "that we would come back again next month with more friends.",
        ("同意", "下个月", "朋友"),
    ),
    (
        "Before you update your avatar package for the weekend event, please make sure you back up the "
        "entire project folder to another drive, because last time a shader conflict broke all of the "
        "facial expressions and we had to rebuild the controller from scratch late at night.",
        ("深夜", "重建", "控制器"),
    ),
    (
        "My friend spent three hours teaching me how to tune the microphone filter and adjust the "
        "headphone volume, so now my voice sounds clear even when there is loud music playing in the "
        "background and everyone else is talking at the same time.",
        ("清晰", "背景", "音乐"),
    ),
]

OPUS_REDUPLICATIONS: list[str] = [
    "wait wait",
    "very good very good",
    "bye bye",
    "good good",
]

NLLB_EMOJI_SENTENCE = "The 🐈⬛ cat sat on the 🛋️ and then 😴."

# 19 short words across 5 languages where NLLB first pass without disable_unk emits only <unk>/orphan punct
NLLB_EMPTY_FALLBACK_REPRO_WORDS: list[tuple[str, str]] = [
    ("en", "huh"),
    ("en", "hmm"),
    ("en", "oops"),
    ("en", "yay"),
    ("en", "gg"),
    ("en", "btw"),
    ("en", "smh"),
    ("en", "ty"),
    ("en", "sup"),
    ("de", "krass"),
    ("de", "moin"),
    ("de", "achso"),
    ("fr", "oh"),
    ("fr", "eh"),
    ("fr", "ben"),
    ("fr", "ouais"),
    ("fr", "ouai"),
    ("es", "flipar"),
    ("pt", "uau"),
]

NLLB_JA_SHORT_CORPUS: list[str] = [
    "?", "？", "え？", "なに？", "は？", "はい", "うん", "そう", "こんにちは",
    "ありがとう", "待って", "えっと", "うわ", "笑", "草", "w", "あ", "え",
    "なん", "すごい", "かわいい", "おはよう", "すみません", "大丈夫です", " 모르겠어요",
]

NLLB_EN_SHORT_CORPUS: list[str] = [
    "?", "huh?", "yeah", "ok", "hello", "what?", "lol", "thanks",
]

NLLB_FULL_SENTENCES: list[tuple[str, str]] = [
    ("ja", "こんにちは、元気ですか"),
    ("ja", "おはようございます！今日は何をしますか？"),
    ("en", "Hello, how are you doing today?"),
]


def max_2gram_repeat(text: str) -> tuple[int, str]:
    """Return (max_count, gram) across whitespace word 2-grams and adjacent 2-char grams."""
    best_count = 0
    best_gram = ""

    words = text.split()
    if len(words) >= 2:
        word_counts = collections.Counter(zip(words, words[1:]))
        gram, count = word_counts.most_common(1)[0]
        if count > best_count:
            best_count, best_gram = count, " ".join(gram)

    compact = "".join(text.split())
    if len(compact) >= 2:
        char_counts = collections.Counter(compact[i : i + 2] for i in range(len(compact) - 1))
        gram2, count2 = char_counts.most_common(1)[0]
        if count2 > best_count:
            best_count, best_gram = count2, gram2

    return best_count, best_gram


def has_cjk(text: str) -> bool:
    return any("\u4e00" <= ch <= "\u9fff" for ch in text)


def _discover_models_dir() -> pathlib.Path:
    env_dir = os.environ.get("VRCS_MODELS_DIR", "").strip()
    if env_dir:
        return pathlib.Path(env_dir)
    # Default sibling layout: <root>/VRCS-mod/local-engine/tests -> <root>/models
    return pathlib.Path(__file__).resolve().parents[3] / "models"


def _has_ct2_and_sp() -> bool:
    try:
        import ctranslate2  # noqa: F401
        import sentencepiece  # noqa: F401

        return True
    except Exception:
        return False


class _FakeSentencePiece:
    """Minimal SentencePiece stand-in for deterministic offline unit tests."""

    def __init__(self, known_pieces: set[str] | None = None) -> None:
        self._unk_id = 0
        self._known = known_pieces or {
            "▁", "▁你", "好", "我", "知道", ",", ".", "?", "!", "…", "的",
            "▁hello", "▁id", "k", "▁huh", "▁はい", "▁あ", "▁え", "▁lol",
            "▁欢迎", "来到", "世界", "很", "棒", "▁猫", "坐", "在", "上", "然后",
            "\ufe0f", "\ufe0e", "1", "\u20e3", "🔥", "\u2764", "か\u3099", "e\u0301",
        }
        self._id_map = {p: idx + 3 for idx, p in enumerate(sorted(self._known))}

    def unk_id(self) -> int:
        return self._unk_id

    def piece_to_id(self, piece: str) -> int:
        return self._id_map.get(piece, self._unk_id)

    def is_unknown(self, tid: int) -> bool:
        return tid == self._unk_id

    def encode(self, text: str, out_type: Any = str) -> list[str]:
        parts = text.split()
        if not parts:
            return []
        return [f"▁{p}" for p in parts]

    def decode(self, pieces: list[str]) -> str:
        out = []
        for p in pieces:
            if self.is_unknown(self.piece_to_id(p)):
                out.append("\u2047")
            else:
                out.append(p.replace("▁", " "))
        return "".join(out).strip()


class _RecordingTranslator:
    """Fake CT2 Translator capturing every translate_batch call."""

    def __init__(self, hypothesis: list[str] | None = None, hypotheses_seq: list[list[str]] | None = None) -> None:
        self.hypothesis = hypothesis or []
        self.hypotheses_seq = list(hypotheses_seq) if hypotheses_seq is not None else None
        self.calls: list[dict[str, Any]] = []

    def translate_batch(self, source: list[list[str]], **kwargs: Any) -> list[Any]:
        idx = len(self.calls)
        self.calls.append({"source": source, "kwargs": kwargs})
        if self.hypotheses_seq is not None:
            hyp = self.hypotheses_seq[min(idx, len(self.hypotheses_seq) - 1)]
        else:
            hyp = self.hypothesis
        return [types.SimpleNamespace(hypotheses=[list(hyp)])]


class TestD13Unit(unittest.TestCase):
    """Offline unit tests (zero model dependency)."""

    def test_opus_dynamic_max_decoding_length_curve(self) -> None:
        # Ultra-short (1-3 tokens) strictly capped to prevent runaway repetition
        self.assertEqual(es.opus_max_decoding_length(0), 8)
        self.assertEqual(es.opus_max_decoding_length(1), 8)
        self.assertEqual(es.opus_max_decoding_length(2), 10)
        self.assertEqual(es.opus_max_decoding_length(3), 12)
        # Normal sentences expand smoothly without truncation
        self.assertEqual(es.opus_max_decoding_length(4), 20)
        self.assertEqual(es.opus_max_decoding_length(14), 50)
        # Long sentences cap cleanly at 128
        self.assertEqual(es.opus_max_decoding_length(40), 128)
        self.assertEqual(es.opus_max_decoding_length(200), 128)
        # Monotonic non-decreasing across all lengths
        vals = [es.opus_max_decoding_length(n) for n in range(0, 80)]
        self.assertEqual(vals, sorted(vals))

    def test_nllb_dynamic_max_decoding_length_curve(self) -> None:
        self.assertEqual(es.nllb_max_decoding_length(0), 12)
        self.assertEqual(es.nllb_max_decoding_length(1), 13)
        self.assertEqual(es.nllb_max_decoding_length(2), 16)
        self.assertEqual(es.nllb_max_decoding_length(3), 19)
        self.assertEqual(es.nllb_max_decoding_length(4), 28)
        self.assertEqual(es.nllb_max_decoding_length(10), 52)
        self.assertEqual(es.nllb_max_decoding_length(60), 192)
        self.assertEqual(es.nllb_max_decoding_length(300), 192)
        vals = [es.nllb_max_decoding_length(n) for n in range(0, 80)]
        self.assertEqual(vals, sorted(vals))

    def test_is_pure_punctuation_boundaries(self) -> None:
        for punct in ("?", "??", "???", "？", "!", "!!!", "...", "!?", "——", "   ?  ", "^_^", "😂"):
            self.assertTrue(es.is_pure_punctuation(punct), f"Expected pure punctuation: {punct!r}")

        # Empty / whitespace is not pure punctuation
        self.assertFalse(es.is_pure_punctuation(""))
        self.assertFalse(es.is_pure_punctuation("   "))

        # Real short words, letters, kana, hanzi, digits MUST NOT be treated as pure punctuation
        for real_text in (
            "hello", "idk", "huh", "huh?", "hi", "w", "a", "123", "50%",
            "はい", "え？", "あ", "笑", "草", "Hey!", "모르겠어요",
        ):
            self.assertFalse(es.is_pure_punctuation(real_text), f"Must NOT skip real input: {real_text!r}")

    def test_max_2gram_repeat_helper(self) -> None:
        cnt, _ = max_2gram_repeat("你好 你好 你好 你好 你好")
        self.assertGreaterEqual(cnt, 5)
        cnt2, _ = max_2gram_repeat("哈哈哈哈哈哈")
        self.assertGreaterEqual(cnt2, 5)
        cnt3, _ = max_2gram_repeat("idk id k idK idsk idki idik")
        self.assertGreaterEqual(cnt3, 5)
        cnt_ok, _ = max_2gram_repeat("你好")
        self.assertLess(cnt_ok, 5)
        cnt_ok2, _ = max_2gram_repeat("欢迎来到这个世界,听得见吗?")
        self.assertLess(cnt_ok2, 5)

    def test_opus_translate_passes_repeat_control_and_dynamic_max_length(self) -> None:
        tr = es.OpusMtTranslator(pathlib.Path("."), threads=2)
        rec = _RecordingTranslator(["▁你", "好"])
        tr._translator = rec
        tr._sp_src = _FakeSentencePiece()
        tr._sp_tgt = _FakeSentencePiece()

        # Short real word MUST still call model (never skipped) and enforce short max_decoding_length
        out, _ = tr.translate("hello")
        self.assertEqual(out, "你好")
        self.assertEqual(len(rec.calls), 1)
        call = rec.calls[0]
        self.assertEqual(call["source"], [["▁hello", "</s>"]])
        self.assertEqual(call["kwargs"]["no_repeat_ngram_size"], es.OPUS_NO_REPEAT_NGRAM_SIZE)
        self.assertGreaterEqual(call["kwargs"]["no_repeat_ngram_size"], 2)
        self.assertEqual(call["kwargs"].get("repetition_penalty", 1.0), 1.0)
        self.assertEqual(call["kwargs"]["max_decoding_length"], es.opus_max_decoding_length(1))

        # Longer input gets proportionally larger dynamic max_decoding_length
        long_text = " ".join(["word"] * 10)
        tr.translate(long_text)
        self.assertEqual(rec.calls[1]["kwargs"]["max_decoding_length"], es.opus_max_decoding_length(10))

        # Pure punctuation passes through verbatim without calling model
        calls_before = len(rec.calls)
        out_q, dt_q = tr.translate("???")
        self.assertEqual(out_q, "???")
        self.assertEqual(dt_q, 0.0)
        self.assertEqual(len(rec.calls), calls_before)

    def test_nllb_decode_hypothesis_strips_unknown_and_flores_tokens(self) -> None:
        sp = _FakeSentencePiece()

        # Leading <unk> + orphan comma (exact pattern from eh?/etto/a/nan in short-input-diag)
        out = es.decode_nllb_hypothesis(sp, ["zho_Hans", "▁", "<unk>", ",", "我", "知道", "."], "zho_Hans")
        self.assertEqual(out, "我知道.")
        self.assertNotIn("\u2047", out)

        # CT2 extra FLORES language tokens (all 206 unknown to SP) + special tokens stripped cleanly
        flores_sample = ["ace_Arab", "eng_Latn", "jpn_Jpan", "kor_Hang", "zho_Hant", "zul_Latn", "<pad>", "<mask>"]
        out2 = es.decode_nllb_hypothesis(sp, ["zho_Hans", *flores_sample, ",", "▁你", "好"], "zho_Hans")
        self.assertEqual(out2, "你好")
        self.assertNotIn("\u2047", out2)

        # Mid-sentence unknown token dropped without touching legitimate punctuation
        out3 = es.decode_nllb_hypothesis(sp, ["zho_Hans", "▁你", "好", "kor_Hang", "!", "▁欢迎"], "zho_Hans")
        self.assertEqual(out3, "你好! 欢迎")
        self.assertNotIn("\u2047", out3)

        # Normal sentence with leading ellipsis (no unknown dropped) preserves punctuation
        out4 = es.decode_nllb_hypothesis(sp, ["zho_Hans", "▁", "…", "好"], "zho_Hans")
        self.assertEqual(out4, "…好")

        # Hypothesis containing only unknown tokens never leaks U+2047
        out5 = es.decode_nllb_hypothesis(sp, ["zho_Hans", "<unk>", "eng_Latn"], "zho_Hans")
        self.assertEqual(out5, "")
        self.assertNotIn("\u2047", out5)

        # Orphaned U+FE0F / U+FE0E left behind after dropping emoji <unk> is stripped
        out6 = es.decode_nllb_hypothesis(
            sp,
            ["zho_Hans", "▁猫", "坐", "在", "<unk>", "\ufe0f", "上", ",", "然后", "."],
            "zho_Hans",
        )
        self.assertEqual(out6, "猫坐在上,然后.")
        self.assertNotIn("\ufe0f", out6)
        self.assertNotIn("\u2047", out6)

        # Leading orphan variation selector is stripped
        out7 = es.decode_nllb_hypothesis(sp, ["zho_Hans", "\ufe0f", "▁你", "好"], "zho_Hans")
        self.assertEqual(out7, "你好")
        self.assertNotIn("\ufe0f", out7)

        # Legitimate emoji presentation sequences & combining diacritics are preserved intact
        out8 = es.decode_nllb_hypothesis(
            sp,
            ["zho_Hans", "1", "\ufe0f", "\u20e3", "🔥", "\u2764", "\ufe0f", "か\u3099", "e\u0301"],
            "zho_Hans",
        )
        self.assertIn("1\ufe0f\u20e3", out8)
        self.assertIn("🔥", out8)
        self.assertIn("\u2764\ufe0f", out8)
        self.assertIn("か\u3099", out8)
        self.assertIn("e\u0301", out8)

    def test_nllb_translate_retries_once_with_disable_unk_when_empty(self) -> None:
        # Case A: first pass yields only <unk> -> single retry with disable_unk=True
        tr = es.NllbCt2Translator(pathlib.Path("."), threads=2)
        rec = _RecordingTranslator(
            hypotheses_seq=[
                ["zho_Hans", "▁", "<unk>"],
                ["zho_Hans", "▁", "很", "棒"],
            ]
        )
        tr._translator = rec
        tr._sp = _FakeSentencePiece()

        out, _ = tr.translate("huh", source_language="en", target_language="zh-Hans")
        self.assertEqual(out, "很棒")
        self.assertNotIn("\u2047", out)
        self.assertEqual(len(rec.calls), 2)
        # First call: no disable_unk; second call: disable_unk=True; both preserve </s> and target_prefix
        self.assertFalse(rec.calls[0]["kwargs"].get("disable_unk", False))
        self.assertTrue(rec.calls[1]["kwargs"].get("disable_unk", False))
        for call in rec.calls:
            self.assertEqual(call["source"][0][0], "eng_Latn")
            self.assertEqual(call["source"][0][-1], "</s>")
            self.assertEqual(call["kwargs"]["target_prefix"], [["zho_Hans"]])

        # Case B: first pass yields <unk> + orphan punctuation (decoded to "") -> single retry
        tr._cache.clear()
        rec2 = _RecordingTranslator(
            hypotheses_seq=[
                ["zho_Hans", "▁", "<unk>", ","],
                ["zho_Hans", "▁你", "好"],
            ]
        )
        tr._translator = rec2
        out2, _ = tr.translate("hmm", source_language="en", target_language="zh-Hans")
        self.assertEqual(out2, "你好")
        self.assertEqual(len(rec2.calls), 2)
        self.assertFalse(rec2.calls[0]["kwargs"].get("disable_unk", False))
        self.assertTrue(rec2.calls[1]["kwargs"].get("disable_unk", False))

        # Case C: even if retry is still empty, never loops (max 2 calls)
        tr._cache.clear()
        rec3 = _RecordingTranslator(
            hypotheses_seq=[
                ["zho_Hans", "<unk>"],
                ["zho_Hans", "<unk>"],
            ]
        )
        tr._translator = rec3
        out3, _ = tr.translate("oops", source_language="en", target_language="zh-Hans")
        self.assertEqual(out3, "")
        self.assertEqual(len(rec3.calls), 2)

    def test_nllb_translate_preserves_eos_and_target_prefix_invariants(self) -> None:
        tr = es.NllbCt2Translator(pathlib.Path("."), threads=2)
        rec = _RecordingTranslator(["zho_Hans", "▁", "<unk>", ",", "我", "知道", "."])
        tr._translator = rec
        tr._sp = _FakeSentencePiece()

        # Real short Japanese input MUST NOT be skipped, MUST end with </s>, MUST pass target_prefix
        out, _ = tr.translate("え？", source_language="ja", target_language="zh-Hans")
        self.assertEqual(out, "我知道.")
        self.assertNotIn("\u2047", out)
        self.assertEqual(len(rec.calls), 1)

        call = rec.calls[0]
        src_toks = call["source"][0]
        self.assertEqual(src_toks[0], "jpn_Jpan")
        self.assertEqual(src_toks[-1], "</s>")
        self.assertEqual(call["kwargs"]["target_prefix"], [["zho_Hans"]])
        self.assertFalse(call["kwargs"].get("disable_unk", False))
        self.assertEqual(call["kwargs"]["no_repeat_ngram_size"], es.NLLB_NO_REPEAT_NGRAM_SIZE)
        self.assertEqual(call["kwargs"]["max_decoding_length"], es.nllb_max_decoding_length(1))

        # Pure punctuation passes through verbatim without calling model
        calls_before = len(rec.calls)
        out_p, dt_p = tr.translate("？", source_language="ja", target_language="zh-Hans")
        self.assertEqual(out_p, "？")
        self.assertEqual(dt_p, 0.0)
        self.assertEqual(len(rec.calls), calls_before)


class TestD13RealModelsIntegration(unittest.TestCase):
    """Real-model regression tests against on-disk CT2 INT8 OPUS-MT and NLLB-200."""

    models_dir: pathlib.Path
    opus: es.OpusMtTranslator | None = None
    nllb: es.NllbCt2Translator | None = None

    @classmethod
    def setUpClass(cls) -> None:
        cls.models_dir = _discover_models_dir()
        cls.has_deps = _has_ct2_and_sp()
        if not cls.has_deps:
            return
        if find_model_path("opus_mt_en_zh", cls.models_dir) is not None:
            cls.opus = es.OpusMtTranslator(cls.models_dir, threads=6)
            cls.opus._ensure_loaded()
        if find_model_path("nllb_200_600m_zh", cls.models_dir) is not None:
            cls.nllb = es.NllbCt2Translator(cls.models_dir, threads=6)
            cls.nllb._ensure_loaded()

    def test_opus_short_input_corpus_no_repetition_or_blowup(self) -> None:
        if not self.has_deps or self.opus is None:
            self.skipTest("OPUS-MT disk model or ctranslate2/sentencepiece unavailable")

        for text in OPUS_SHORT_CORPUS:
            self.opus._cache.clear()
            out, _ = self.opus.translate(text)
            self.assertTrue(out, f"OPUS returned empty output for {text!r}")
            self.assertNotIn("\u2047", out, f"OPUS leaked U+2047 for {text!r}")

            if es.is_pure_punctuation(text):
                self.assertEqual(out, text.strip(), f"Pure punctuation should pass through: {text!r} -> {out!r}")
            else:
                rep_cnt, rep_gram = max_2gram_repeat(out)
                self.assertLess(
                    rep_cnt,
                    5,
                    f"OPUS repetition regression on {text!r} -> {out!r} ({rep_gram!r} x{rep_cnt})",
                )
                self.assertLessEqual(
                    len(out),
                    24,
                    f"OPUS output length blowup on short input {text!r} -> {out!r} (len={len(out)})",
                )

    def test_opus_full_sentences_quality_intact(self) -> None:
        if not self.has_deps or self.opus is None:
            self.skipTest("OPUS-MT disk model or ctranslate2/sentencepiece unavailable")

        for text in OPUS_FULL_SENTENCES:
            self.opus._cache.clear()
            out, _ = self.opus.translate(text)
            self.assertTrue(has_cjk(out), f"OPUS full sentence should produce Chinese: {text!r} -> {out!r}")
            self.assertGreaterEqual(len(out), 8, f"OPUS full sentence looks truncated: {text!r} -> {out!r}")
            rep_cnt, rep_gram = max_2gram_repeat(out)
            self.assertLess(rep_cnt, 5, f"OPUS full sentence repeated {rep_gram!r} x{rep_cnt}: {out!r}")

    def test_opus_long_multi_clause_sentences_no_tail_truncation(self) -> None:
        if not self.has_deps or self.opus is None:
            self.skipTest("OPUS-MT disk model or ctranslate2/sentencepiece unavailable")

        assert self.opus._sp_src is not None
        assert self.opus._sp_tgt is not None
        assert self.opus._translator is not None

        for text, tail_keywords in OPUS_LONG_MULTI_CLAUSE_SENTENCES:
            src_pieces = self.opus._sp_src.encode(text, out_type=str)
            self.assertGreaterEqual(len(src_pieces), 45)
            self.assertLessEqual(len(src_pieces), 65)

            # Raw no-penalty baseline with max_decoding_length=128
            base_res = self.opus._translator.translate_batch(
                [src_pieces + ["</s>"]],
                beam_size=1,
                max_decoding_length=128,
            )
            base_out = self.opus._sp_tgt.decode(base_res[0].hypotheses[0]).strip()

            self.opus._cache.clear()
            out, _ = self.opus.translate(text)
            ratio = len(out) / max(1, len(base_out))
            self.assertGreaterEqual(
                ratio,
                0.90,
                f"OPUS long sentence length collapsed ({len(out)}/{len(base_out)}={ratio:.2f}): "
                f"out={out!r} vs base={base_out!r}",
            )
            for kw in tail_keywords:
                self.assertIn(
                    kw,
                    out,
                    f"OPUS trailing clause keyword {kw!r} missing in {out!r} (baseline={base_out!r})",
                )
            self.assertLessEqual(
                ratio,
                1.25,
                f"OPUS long sentence expanded unexpectedly ({len(out)}/{len(base_out)}={ratio:.2f}): {out!r}",
            )
            self.assertNotIn("\u2047", out)

    def test_opus_reduplications_not_distorted(self) -> None:
        if not self.has_deps or self.opus is None:
            self.skipTest("OPUS-MT disk model or ctranslate2/sentencepiece unavailable")

        assert self.opus._sp_src is not None
        assert self.opus._sp_tgt is not None
        assert self.opus._translator is not None

        for text in OPUS_REDUPLICATIONS:
            src_pieces = self.opus._sp_src.encode(text, out_type=str)
            base_res = self.opus._translator.translate_batch(
                [src_pieces + ["</s>"]],
                beam_size=1,
                max_decoding_length=128,
            )
            base_out = self.opus._sp_tgt.decode(base_res[0].hypotheses[0]).strip()

            self.opus._cache.clear()
            out, _ = self.opus.translate(text)
            self.assertIn(
                out,
                base_out,
                f"OPUS reduplication distorted away from no-penalty baseline on {text!r}: "
                f"out={out!r} vs baseline={base_out!r}",
            )
            self.assertGreaterEqual(
                len(out),
                4,
                f"OPUS reduplication collapsed repetition on {text!r}: out={out!r} vs baseline={base_out!r}",
            )
            rep_cnt, rep_gram = max_2gram_repeat(out)
            self.assertLess(rep_cnt, 5, f"OPUS reduplication repeated {rep_gram!r} x{rep_cnt}: {out!r}")

    def test_nllb_short_input_corpus_zero_u2047(self) -> None:
        if not self.has_deps or self.nllb is None:
            self.skipTest("NLLB-200 disk model or ctranslate2/sentencepiece unavailable")

        for lang, corpus in (("ja", NLLB_JA_SHORT_CORPUS), ("en", NLLB_EN_SHORT_CORPUS)):
            for text in corpus:
                self.nllb._cache.clear()
                out, _ = self.nllb.translate(text, source_language=lang, target_language="zh-Hans")
                self.assertTrue(out, f"NLLB returned empty output for ({lang}) {text!r}")
                self.assertNotIn("\u2047", out, f"NLLB leaked U+2047 on ({lang}) {text!r} -> {out!r}")
                if es.is_pure_punctuation(text):
                    self.assertEqual(out, text.strip(), f"Pure punctuation should pass through: {text!r} -> {out!r}")

    def test_nllb_all_ct2_unknown_vocab_tokens_stripped(self) -> None:
        if not self.has_deps or self.nllb is None:
            self.skipTest("NLLB-200 disk model or ctranslate2/sentencepiece unavailable")

        model_dir = find_model_path("nllb_200_600m_zh", self.models_dir)
        assert model_dir is not None
        vocab = json.loads((model_dir / "shared_vocabulary.json").read_text(encoding="utf-8"))
        sp = self.nllb._sp
        assert sp is not None

        unk_tokens = [tok for tok in vocab if sp.is_unknown(sp.piece_to_id(tok))]
        self.assertGreaterEqual(len(unk_tokens), 206)

        # Feed every SP-unknown CT2 token directly through decode_nllb_hypothesis
        out = es.decode_nllb_hypothesis(sp, ["zho_Hans", *unk_tokens, ",", "▁你", "好", "."], "zho_Hans")
        self.assertEqual(out, "你好.")
        self.assertNotIn("\u2047", out)

    def test_nllb_full_sentences_quality_intact(self) -> None:
        if not self.has_deps or self.nllb is None:
            self.skipTest("NLLB-200 disk model or ctranslate2/sentencepiece unavailable")

        for lang, text in NLLB_FULL_SENTENCES:
            self.nllb._cache.clear()
            out, _ = self.nllb.translate(text, source_language=lang, target_language="zh-Hans")
            self.assertTrue(has_cjk(out), f"NLLB full sentence should produce Chinese: ({lang}) {text!r} -> {out!r}")
            self.assertNotIn("\u2047", out, f"NLLB full sentence leaked U+2047: {out!r}")
            self.assertGreaterEqual(len(out), 4, f"NLLB full sentence looks truncated: {text!r} -> {out!r}")

    def test_nllb_19_empty_repro_words_non_empty_and_zero_u2047(self) -> None:
        if not self.has_deps or self.nllb is None:
            self.skipTest("NLLB-200 disk model or ctranslate2/sentencepiece unavailable")

        self.assertEqual(len(NLLB_EMPTY_FALLBACK_REPRO_WORDS), 19)
        for lang, word in NLLB_EMPTY_FALLBACK_REPRO_WORDS:
            self.nllb._cache.clear()
            out, _ = self.nllb.translate(word, source_language=lang, target_language="zh-Hans")
            self.assertTrue(out, f"NLLB returned empty string on ({lang}) {word!r}")
            self.assertNotIn("\u2047", out, f"NLLB leaked U+2047 on ({lang}) {word!r} -> {out!r}")
            self.assertNotIn("\ufe0f", out, f"NLLB leaked stray U+FE0F on ({lang}) {word!r} -> {out!r}")

    def test_nllb_emoji_sentence_zero_u2047_and_no_filler_repetition(self) -> None:
        if not self.has_deps or self.nllb is None:
            self.skipTest("NLLB-200 disk model or ctranslate2/sentencepiece unavailable")

        assert self.nllb._sp is not None
        assert self.nllb._translator is not None

        # Verify first pass without disable_unk already decodes non-empty (no disable_unk fallback triggered)
        src_pieces = self.nllb._sp.encode(NLLB_EMOJI_SENTENCE, out_type=str)
        first_res = self.nllb._translator.translate_batch(
            [["eng_Latn"] + src_pieces + ["</s>"]],
            target_prefix=[["zho_Hans"]],
            beam_size=1,
            max_decoding_length=es.nllb_max_decoding_length(len(src_pieces)),
            no_repeat_ngram_size=es.NLLB_NO_REPEAT_NGRAM_SIZE,
        )
        first_out = es.decode_nllb_hypothesis(self.nllb._sp, first_res[0].hypotheses[0], "zho_Hans")
        self.assertTrue(first_out, "Emoji sentence should decode non-empty on first pass")

        self.nllb._cache.clear()
        out, _ = self.nllb.translate(NLLB_EMOJI_SENTENCE, source_language="en", target_language="zh-Hans")
        self.assertEqual(out, first_out, "Emoji sentence should not trigger disable_unk fallback")
        self.assertTrue(has_cjk(out), f"NLLB emoji sentence should produce Chinese: {out!r}")
        self.assertIn("猫", out, f"NLLB emoji sentence lost subject: {out!r}")
        self.assertNotIn("\u2047", out, f"NLLB emoji sentence leaked U+2047: {out!r}")
        self.assertNotIn("\ufe0f", out, f"NLLB emoji sentence leaked stray U+FE0F: {out!r}")
        self.assertNotIn("\ufe0e", out, f"NLLB emoji sentence leaked stray U+FE0E: {out!r}")
        self.assertNotIn("小小小", out, f"NLLB emoji sentence hallucinated filler repetition: {out!r}")
        rep_cnt, rep_gram = max_2gram_repeat(out)
        self.assertLess(rep_cnt, 5, f"NLLB emoji sentence repeated {rep_gram!r} x{rep_cnt}: {out!r}")


if __name__ == "__main__":
    unittest.main()
