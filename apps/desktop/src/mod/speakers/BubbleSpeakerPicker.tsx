import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, Download, LoaderCircle, Plus, UserCheck } from "lucide-react";
import { useTranslation } from "react-i18next";

import { localEngineApi } from "../local-engine-api";
import { speakersApi, type SceneMember, type SpeakerProfileSummary } from "./api";
import { publishSpeakerIdentity } from "../../subtitles/speaker-state";
import { isAudioTrack } from "../../subtitles/player-history";
import type { SpeakerIdentity, Subtitle } from "../../subtitles/types";

type SubtitleSource = NonNullable<Subtitle["source"]>;

export function BubbleSpeakerPicker({
  subtitleId,
  source,
  speaker,
}: {
  subtitleId: number;
  source: SubtitleSource;
  speaker?: SpeakerIdentity | null;
}) {
  const { t } = useTranslation();
  const [speakerPickerOpen, setSpeakerPickerOpen] = useState(false);
  const [speakerPickerLoading, setSpeakerPickerLoading] = useState(false);
  const [roomMembers, setRoomMembers] = useState<SceneMember[]>([]);
  const [speakerProfiles, setSpeakerProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [speakerModelInstalled, setSpeakerModelInstalled] = useState(true);
  const [speakerModelId, setSpeakerModelId] = useState("speaker_campplus_zh_en");
  const [downloadingSpeakerModel, setDownloadingSpeakerModel] = useState(false);
  const [overrideSpeakerName, setOverrideSpeakerName] = useState<string | null>(null);
  const [overrideVrcUid, setOverrideVrcUid] = useState<string | null>(null);
  const [quickNewSpeakerName, setQuickNewSpeakerName] = useState("");
  const [quickVrcUserId, setQuickVrcUserId] = useState("");
  const [syncNoticeText, setSyncNoticeText] = useState<string | null>(null);
  const speakerPickerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setOverrideSpeakerName(null);
    setOverrideVrcUid(null);
    setSyncNoticeText(null);
  }, [subtitleId, speaker?.display_name, speaker?.user_id]);

  useEffect(() => {
    if (!syncNoticeText) return;
    const timer = window.setTimeout(() => setSyncNoticeText(null), 4000);
    return () => window.clearTimeout(timer);
  }, [syncNoticeText]);

  useEffect(() => {
    if (!speakerPickerOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!speakerPickerRef.current?.contains(event.target as Node)) {
        setSpeakerPickerOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [speakerPickerOpen]);

  const toggleSpeakerPicker = async () => {
    if (speakerPickerOpen) {
      setSpeakerPickerOpen(false);
      return;
    }
    setSpeakerPickerOpen(true);
    setSpeakerPickerLoading(true);
    setQuickNewSpeakerName(overrideSpeakerName ?? speaker?.display_name ?? "");
    setQuickVrcUserId(overrideVrcUid ?? speaker?.user_id ?? "");
    try {
      const resp = await speakersApi.list();
      setRoomMembers((resp.scene.members ?? []).filter((m) => !m.is_self && m.display_name.trim()));
      setSpeakerProfiles(resp.profiles ?? []);
      setSpeakerModelInstalled(resp.model_installed);
      if (resp.model_id) setSpeakerModelId(resp.model_id);
    } catch {
      setRoomMembers([]);
      setSpeakerProfiles([]);
    } finally {
      setSpeakerPickerLoading(false);
    }
  };

  const handleDownloadSpeakerModel = async () => {
    setDownloadingSpeakerModel(true);
    try {
      await localEngineApi.download(speakerModelId);
    } catch {
      setDownloadingSpeakerModel(false);
    }
  };

  const assignQuickSpeaker = async (
    target: {
      profile_id?: string | null;
      vrchat_user_id?: string;
      display_name?: string;
      sync_similar?: boolean;
    },
    label: string,
  ) => {
    try {
      const res = await speakersApi.assignSubtitle(subtitleId, {
        ...target,
        sync_similar: target.sync_similar ?? true,
      });
      if (res.speaker) {
        publishSpeakerIdentity(res.speaker);
      }
      setOverrideSpeakerName(res.speaker?.display_name || label);
      setOverrideVrcUid(res.vrchat_user_id ?? res.speaker?.user_id ?? target.vrchat_user_id ?? null);
      setQuickNewSpeakerName("");
      setQuickVrcUserId("");
      const updatedCount = res.updated_subtitle_ids?.length ?? 1;
      if (res.voiceprint_synced) {
        setSyncNoticeText(
          updatedCount > 1
            ? t("liveAudio.bubbleVpSyncedMany", { count: updatedCount })
            : t("liveAudio.bubbleVpSynced"),
        );
      } else {
        setSyncNoticeText(t("liveAudio.bubbleAssigned"));
      }
      setSpeakerPickerOpen(false);
    } catch {
      setSpeakerPickerOpen(false);
    }
  };

  const submitManualSpeakerSync = () => {
    const cleanName = quickNewSpeakerName.trim();
    const cleanUid = quickVrcUserId.trim();
    if (!cleanName && !cleanUid) return;
    const currentProfileId = speaker?.id?.startsWith("spk_") ? speaker.id : undefined;
    const updatingCurrentProfile = Boolean(
      currentProfileId
      && (cleanUid || (cleanName && cleanName === speaker?.display_name)),
    );
    void assignQuickSpeaker(
      {
        ...(updatingCurrentProfile ? { profile_id: currentProfileId } : {}),
        ...(cleanName ? { display_name: cleanName } : {}),
        ...(cleanUid ? { vrchat_user_id: cleanUid } : {}),
        sync_similar: true,
      },
      cleanName || cleanUid,
    );
  };

  return (
    <>
      <div className="speaker-picker-wrap" ref={speakerPickerRef}>
        <button
          type="button"
          className="speaker-name speaker-name-picker"
          data-tooltip={t("gameOcr.quickSpeakerTooltip")}
          onClick={() => void toggleSpeakerPicker()}
        >
          <span>
            {overrideSpeakerName
              ?? (source === "vrchat_chatbox"
                ? speaker?.display_name || t("live.speakerNumber", { number: (speaker?.index ?? 0) + 1 })
                : speaker?.display_name || t("live.speakerOther"))}
          </span>
          {(overrideVrcUid ?? speaker?.user_id) && (
            <span
              className="speaker-meta-vrc-tag"
              title={overrideVrcUid ?? speaker?.user_id ?? undefined}
            >
              VRC
            </span>
          )}
          <ChevronDown size={11} aria-hidden="true" />
        </button>
        {syncNoticeText && (
          <span className="speaker-vp-synced-pill" role="status">
            <Check size={10} aria-hidden="true" />
            {syncNoticeText}
          </span>
        )}
        {speakerPickerOpen && (
          <div className="speaker-quick-popover" role="menu">
            {speakerPickerLoading ? (
              <div className="speaker-quick-empty">
                <LoaderCircle className="spinning" size={13} />
              </div>
            ) : (
              <>
                {!speakerModelInstalled && (
                  <div className="speaker-quick-model-tip">
                    <span>{t("liveAudio.downloadModelInline")}</span>
                    <button
                      type="button"
                      className="speaker-quick-model-btn"
                      disabled={downloadingSpeakerModel}
                      onClick={() => void handleDownloadSpeakerModel()}
                    >
                      <Download size={11} aria-hidden="true" />
                      {downloadingSpeakerModel ? t("common.downloading") : t("liveAudio.downloadModelBtn")}
                    </button>
                  </div>
                )}
                {roomMembers.length > 0 && (
                  <div className="speaker-quick-group">
                    <div className="speaker-quick-heading">{t("gameOcr.quickSpeakerRoomMembers")}</div>
                    {roomMembers.map((member) => (
                      <button
                        key={member.user_id || member.display_name}
                        type="button"
                        className="speaker-quick-item"
                        title={member.user_id ?? undefined}
                        onClick={() => void assignQuickSpeaker(
                          {
                            vrchat_user_id: member.user_id ?? undefined,
                            display_name: member.display_name,
                          },
                          member.display_name,
                        )}
                      >
                        <UserCheck size={12} aria-hidden="true" />
                        <span className="speaker-quick-item-name">{member.display_name}</span>
                        {member.user_id && <span className="speaker-quick-vrc-tag">VRC</span>}
                      </button>
                    ))}
                  </div>
                )}
                {speakerProfiles.length > 0 && (
                  <div className="speaker-quick-group">
                    <div className="speaker-quick-heading">{t("gameOcr.quickSpeakerProfiles")}</div>
                    {speakerProfiles.slice(0, 14).map((profile) => (
                      <button
                        key={profile.id}
                        type="button"
                        className="speaker-quick-item"
                        title={profile.vrchat_user_id ?? undefined}
                        onClick={() => void assignQuickSpeaker(
                          { profile_id: profile.id },
                          profile.display_name,
                        )}
                      >
                        <span className="speaker-quick-dot" style={{ background: profile.color }} />
                        <span className="speaker-quick-item-name">{profile.display_name}</span>
                        {profile.vrchat_user_id && <span className="speaker-quick-vrc-tag">VRC</span>}
                        {profile.sample_count > 0 && (
                          <span className="speaker-quick-vp-count">{profile.sample_count}</span>
                        )}
                      </button>
                    ))}
                  </div>
                )}
                {roomMembers.length === 0 && speakerProfiles.length === 0 && (
                  <div className="speaker-quick-empty">{t("gameOcr.quickSpeakerEmpty")}</div>
                )}
                <div className="speaker-quick-create-fields">
                  <div className="speaker-quick-create">
                    <input
                      type="text"
                      value={quickNewSpeakerName}
                      placeholder={t("liveAudio.newSpeakerPlaceholder")}
                      onChange={(e) => setQuickNewSpeakerName(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          e.preventDefault();
                          submitManualSpeakerSync();
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="speaker-quick-create-btn"
                      disabled={!quickNewSpeakerName.trim() && !quickVrcUserId.trim()}
                      aria-label={t("liveAudio.confirmSync")}
                      onClick={submitManualSpeakerSync}
                    >
                      <Plus size={12} />
                    </button>
                  </div>
                  <input
                    type="text"
                    className="speaker-quick-vrc-input"
                    value={quickVrcUserId}
                    placeholder={t("liveAudio.vrcUidPlaceholder")}
                    onChange={(e) => setQuickVrcUserId(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        submitManualSpeakerSync();
                      }
                    }}
                  />
                </div>
              </>
            )}
          </div>
        )}
      </div>
      {source === "speaker" && !overrideSpeakerName && speaker && !speaker.display_name && (
        <span>{t(isAudioTrack(speaker) ? "live.trackNumber" : "live.speakerNumber", { number: speaker.index + 1 })}</span>
      )}
    </>
  );
}
