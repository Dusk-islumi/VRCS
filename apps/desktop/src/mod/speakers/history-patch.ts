//! Pure subtitle speaker patch helper extracted from `conversations/useConversationHistory.ts`.

import type { SpeakerIdentity, Subtitle } from "../../subtitles/types";

export function patchSubtitlesSpeaker(
  current: Subtitle[],
  subtitleIds: number[],
  speaker: SpeakerIdentity,
): Subtitle[] {
  if (!subtitleIds.length) return current;
  const targets = new Set(subtitleIds);
  let changed = false;
  const next = current.map((item) => {
    if (item.id === null || !targets.has(item.id)) return item;
    changed = true;
    return { ...item, speaker };
  });
  return changed ? next : current;
}
