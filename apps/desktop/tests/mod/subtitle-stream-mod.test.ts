import assert from "node:assert/strict";
import test from "node:test";

import {
  parseSubtitleStreamMessage,
  upsertSubtitleHistory,
} from "../../src/subtitles/subtitle-stream.ts";
import type { Subtitle } from "../../src/subtitles/types.ts";

function subtitle(id: number, text: string): Subtitle {
  return {
    id,
    text,
    language: "ja",
    started_at: null,
    ended_at: null,
    created_at: `2026-08-11T00:00:${String(id).padStart(2, "0")}Z`,
    source: "speaker",
    translations: [],
  };
}

test("game OCR subtitles pass live WebSocket parsing without being dropped", () => {
  const ocrSubtitle: Subtitle = {
    ...subtitle(41, "If we save this world, we save all the citizens."),
    source: "game_ocr",
    language: "en",
    speaker: null,
  };
  const message = { type: "subtitle", subtitle: ocrSubtitle, utterance_id: "game-ocr-41" };
  assert.deepEqual(parseSubtitleStreamMessage(JSON.stringify(message)), message);
  assert.equal(upsertSubtitleHistory([], ocrSubtitle)[0]?.source, "game_ocr");
});

test("speaker_updated WebSocket messages validate optional subtitle_ids arrays", () => {
  const speaker = {
    id: "vrc:track-0",
    index: 0,
    display_name: "玩家 <VRC>",
    user_id: "usr_00000000-0000-4000-8000-000000000007",
  };
  const update = { type: "speaker_updated", speaker };
  const updateWithSubtitles = { type: "speaker_updated", speaker, subtitle_ids: [10, 11] };
  assert.deepEqual(
    parseSubtitleStreamMessage(JSON.stringify(updateWithSubtitles)),
    updateWithSubtitles,
  );
  assert.equal(
    parseSubtitleStreamMessage(JSON.stringify({ ...update, subtitle_ids: ["10"] })),
    null,
  );
});
