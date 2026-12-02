import { ScanText } from "lucide-react";
import type { TFunction } from "i18next";

import type { LiveTranscription } from "../../capture/types";
import type { SpeakerIdentity } from "../../subtitles/types";
import { useLiveDisplayMode, useStabilizedPartials } from "./live-display-mode";

export type ModMessageSourceKind = "ocr";

export function modMessageSourceKind(
  source: string | null | undefined,
): ModMessageSourceKind | null {
  return source === "game_ocr" ? "ocr" : null;
}

export function renderModMessageSourceIcon(
  kind: string,
  shared: { size: string | number; className?: string; "data-message-source": string },
) {
  if (kind === "ocr") return <ScanText {...shared} aria-label="Game OCR" />;
  return null;
}

export function useModCompactPartials(
  rawMicrophonePartials: LiveTranscription[],
  rawSpeakerPartials: LiveTranscription[],
) {
  const [displayMode] = useLiveDisplayMode();
  return {
    microphonePartials: useStabilizedPartials(rawMicrophonePartials, displayMode),
    speakerPartials: useStabilizedPartials(rawSpeakerPartials, displayMode),
  };
}

export function modCompactSpeakerLabel(
  source: string | undefined,
  speaker: SpeakerIdentity | null | undefined,
  t: TFunction,
): string | null {
  if (source === "game_ocr") return speaker?.display_name || t("gameOcr.pill");
  return null;
}
