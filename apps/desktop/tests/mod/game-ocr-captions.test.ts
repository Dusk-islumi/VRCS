import assert from "node:assert/strict";
import test from "node:test";

import { latestCaptionsByTrack } from "../../src/shell/player-previews.ts";

test("game OCR captions share the speaker lane instead of freezing a stale second lane", () => {
  const ocrLine = { source: "game_ocr", text: "First game OCR line" };
  const newerSpeaker = { source: "speaker", text: "Latest spoken line" };
  assert.deepEqual(latestCaptionsByTrack([ocrLine, newerSpeaker]), [newerSpeaker]);
  assert.deepEqual(latestCaptionsByTrack([newerSpeaker, ocrLine]), [ocrLine]);
});
