import { Bookmark } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { ModAudioRetentionClip } from "../conversations/api";

export interface ModSubtitleAudioKeepButtonProps {
  subtitleId: number | null | undefined;
  clip?: ModAudioRetentionClip | null;
  retentionDays?: number;
  busy?: boolean;
  compact?: boolean;
  onToggle?: (subtitleId: number, nextKept: boolean) => Promise<void> | void;
}

export function ModSubtitleAudioKeepButton({
  subtitleId,
  clip,
  retentionDays = 7,
  busy = false,
  compact = false,
  onToggle,
}: ModSubtitleAudioKeepButtonProps) {
  const { t } = useTranslation();

  if (subtitleId == null || !clip?.has_audio || !onToggle) {
    return null;
  }

  const kept = Boolean(clip.kept);
  const label = kept
    ? t("modConversations.audioKeep.kept")
    : t("modConversations.audioKeep.keep");
  const tooltip = kept
    ? t("modConversations.audioKeep.unkeepTooltip")
    : t("modConversations.audioKeep.keepTooltip", { days: retentionDays });

  return (
    <button
      type="button"
      className={[
        "mod-audio-keep-btn",
        kept ? "kept" : "",
        compact ? "compact" : "",
      ].filter(Boolean).join(" ")}
      disabled={busy}
      aria-pressed={kept}
      aria-label={tooltip}
      data-tooltip={tooltip}
      onClick={(event) => {
        event.stopPropagation();
        void onToggle(subtitleId, !kept);
      }}
    >
      <Bookmark size={compact ? 11 : 12} fill={kept ? "currentColor" : "none"} aria-hidden="true" />
      <span>{label}</span>
    </button>
  );
}
