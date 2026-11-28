import { MessageSquare } from "lucide-react";
import { useTranslation } from "react-i18next";

import { contentLanguageTag } from "../../app/ui-language";
import { livePartialHasSubtitle, useLivePartials } from "../../core-client/realtime-state";
import type { SpeakerIdentity, Subtitle } from "../types";
import { useSpeakerIdentity } from "../speaker-state";
import { isAudioTrack, livePartialVisible } from "../player-history";
import { useLanguageDetectorReady } from "../usePlayerHistoryPreferences";
import { useLiveDisplayMode, useStabilizedPartials } from "../live-display-mode";
import { formatReadableSentences } from "../sentence-format";
import { MessageSourceIcon } from "./MessageSourceIcon";

function PartialMeta({ identity, source, playerName }: { identity?: SpeakerIdentity | null; source: Subtitle["source"]; playerName?: string }) {
  const { t } = useTranslation();
  const speaker = useSpeakerIdentity(identity);
  const mine = source === "microphone" || source === "chatbox";
  return <div className="message-meta">
    {!mine && <MessageSourceIcon source={source} className="message-source-icon" chatboxLabel={t("chatbox.title")} />}
    {mine && playerName ? <span className="speaker-name">{playerName}</span> : speaker && <span className="speaker-name">{speaker.display_name || t(isAudioTrack(speaker) ? "live.trackNumber" : "live.speakerNumber", { number: speaker.index + 1 })}</span>}
    {mine && <MessageSourceIcon source={source} className="message-source-icon" chatboxLabel={t("chatbox.title")} />}
  </div>;
}

export function LivePartials({ subtitles, playerName, hiddenTracks = [], hiddenSourceLanguages }: { subtitles: Subtitle[]; playerName?: string; hiddenTracks?: readonly string[]; hiddenSourceLanguages?: readonly string[] }) {
  const { t } = useTranslation();
  useLanguageDetectorReady();
  const [displayMode] = useLiveDisplayMode();
  const speaker = useLivePartials("speaker");
  const microphone = useLivePartials("microphone");
  const rawPartials = [...speaker, ...microphone];
  const visibleRaw = rawPartials.filter((partial) => livePartialVisible(partial, hiddenTracks, hiddenSourceLanguages)
    && !livePartialHasSubtitle(partial, subtitles));
  const partials = useStabilizedPartials(visibleRaw, displayMode);

  if (displayMode === "settled") {
    if (!subtitles.length && !visibleRaw.length) return null;
    return (
      <div className={`streaming-settled-slot ${visibleRaw.length ? "active" : ""}`} role="status">
        <span className="streaming-pulse-dot" aria-hidden="true" />
        <span>{visibleRaw.length ? t("live.displayMode.listeningQuiet") : t("live.transcribing")}</span>
      </div>
    );
  }

  if (!partials.length) {
    if (!subtitles.length) return null;
    if (displayMode === "smooth") {
      return (
        <div className="streaming-smooth-tray streaming-smooth-idle">
          <div className="streaming-settled-slot" role="status">
            <span className="streaming-pulse-dot" aria-hidden="true" />
            <span>{t("live.transcribing")}</span>
          </div>
        </div>
      );
    }
    return (
      <div className="streaming-settled-slot" role="status">
        <span className="streaming-pulse-dot" aria-hidden="true" />
        <span>{t("live.transcribing")}</span>
      </div>
    );
  }
  return (
    <div className={displayMode === "smooth" ? "streaming-smooth-tray" : undefined}>
      {partials.map((partial) => {
        const preview = partial.conversation_preview ?? partial;
        const translation = preview.translation;
        if (!preview.text && !translation) return null;
        return (
          <div className={`message-group source-${partial.source} streaming-message`} key={`${partial.source}-${partial.utterance_id}`}>
            <PartialMeta identity={partial.speaker} source={partial.source} playerName={playerName} />
            <div className="bubble">
              {preview.text && <p className="bubble-original" lang={contentLanguageTag(partial.language)}>{formatReadableSentences(preview.text)}<span className="streaming-ellipsis" aria-hidden="true">…</span></p>}
              {preview.text && translation && <div className="bubble-translation-divider" aria-hidden="true" />}
              {translation && <p className="bubble-translation streaming-translation" lang={contentLanguageTag(partial.target_language)}>{formatReadableSentences(translation)}<span className="streaming-ellipsis" aria-hidden="true">…</span></p>}
            </div>
          </div>
        );
      })}
    </div>
  );
}

export function EmptyLiveView({ running }: { running: boolean }) {
  const { t } = useTranslation();
  return (
    <div className="empty-state">
      <MessageSquare size={22} />
      <p>{running ? t("live.listening") : t("live.startHint")}</p>
    </div>
  );
}
