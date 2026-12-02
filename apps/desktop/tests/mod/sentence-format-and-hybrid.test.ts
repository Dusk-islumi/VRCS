import assert from "node:assert/strict";
import test from "node:test";

import { formatReadableSentences } from "../../src/mod/subtitles/sentence-format.ts";
import {
  clearLivePartials,
  getLivePartials,
  publishLivePartial,
} from "../../src/core-client/realtime-state.ts";

test("formatReadableSentences splits long multi-sentence Helldivers text onto separate lines", () => {
  const input =
    "how all three factions are quite different and each and every one of us can have something we like about them. For example, I used to be a huge bot diver, right? But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?";
  const lines = formatReadableSentences(input).split("\n");
  assert.deepEqual(lines, [
    "how all three factions are quite different and each and every one of us can have something we like about them.",
    "For example, I used to be a huge bot diver, right?",
    "But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?",
  ]);
});

test("formatReadableSentences protects abbreviations, decimals, and short text", () => {
  assert.equal(formatReadableSentences("Hello! How are you?"), "Hello! How are you?");
  const abbrev =
    "Dr. Smith flew to the U.S. at 3.5 km altitude on Tuesday morning... It was calm. Then he met Mr. Tanaka in Tokyo for dinner!";
  assert.deepEqual(formatReadableSentences(abbrev).split("\n"), [
    "Dr. Smith flew to the U.S. at 3.5 km altitude on Tuesday morning... It was calm.",
    "Then he met Mr. Tanaka in Tokyo for dinner!",
  ]);
  const cjk =
    "今天我们在游戏里打了一整晚的虫族任务，队友配合非常默契。但是到了最后撤离点的时候突然刷出三只泰坦！大家一边跑一边狂笑，差点就没赶上飞船。";
  assert.deepEqual(formatReadableSentences(cjk).split("\n"), [
    "今天我们在游戏里打了一整晚的虫族任务，队友配合非常默契。",
    "但是到了最后撤离点的时候突然刷出三只泰坦！",
    "大家一边跑一边狂笑，差点就没赶上飞船。",
  ]);
});

test("publishLivePartial preserves OPUS-MT hybrid draft translation across text-only recognition updates", () => {
  clearLivePartials();
  publishLivePartial({
    type: "partial",
    utterance_id: "utt-1",
    source: "speaker",
    text: "how all three factions are",
    translation: "三个阵营有多么",
    target_language: "zh-Hans",
  });
  // Next ASR partial arrives with more English words and no translation field yet
  publishLivePartial({
    type: "partial",
    utterance_id: "utt-1",
    source: "speaker",
    text: "how all three factions are quite different",
  });
  const partials = getLivePartials("speaker");
  assert.equal(partials.length, 1);
  assert.equal(partials[0].text, "how all three factions are quite different");
  assert.equal(partials[0].translation, "三个阵营有多么");
  assert.equal(partials[0].target_language, "zh-Hans");
  clearLivePartials();
});
