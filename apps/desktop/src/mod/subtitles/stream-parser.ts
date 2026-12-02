//! Pure VRCS-mod subtitle source & WebSocket stream parser helpers.

import type { ModSubtitleSource } from "../types";

export function isModSubtitleSource(value: unknown): value is ModSubtitleSource {
  return value === "game_ocr";
}

export function isModOtherPlayerSource(source: string | undefined): boolean {
  return source === "game_ocr";
}

/** Game OCR captions race with speaker ASR for the same on-screen voice track,
 *  so keep them on the shared speaker lane instead of freezing a stale second lane. */
export function normalizeModLaneSource(source: string | undefined): string {
  return source === "game_ocr" ? "speaker" : (source ?? "speaker");
}

export function parseModSpeakerUpdatedIds(
  value: Record<string, unknown>,
  isSubtitleId: (item: unknown) => item is number,
): { subtitle_ids?: number[] } | null {
  if (value.subtitle_ids === undefined) return {};
  if (!Array.isArray(value.subtitle_ids) || !value.subtitle_ids.every(isSubtitleId)) {
    return null;
  }
  return { subtitle_ids: value.subtitle_ids as number[] };
}
