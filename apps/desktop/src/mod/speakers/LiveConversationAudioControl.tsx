import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AudioLines,
  Check,
  Download,
  LoaderCircle,
  RefreshCw,
  UserPlus,
  Waves,
  X,
} from "lucide-react";

import { publishSpeakerIdentity } from "../../subtitles/speaker-state";
import {
  getCachedModSettings,
  publishModSettings,
  subscribeModSettings,
  updateModSettings,
} from "../conversations/mod-settings-store";
import {
  speakersApi,
  type ConversationAudioSpeaker,
  type ConversationAudioSummary,
  type SceneMember,
  type SpeakerProfileSummary,
  type SpeakerSettings,
} from "./api";

export function LiveConversationAudioControl({
  conversationId,
  onConversationUpdated,
}: {
  conversationId?: string | null;
  onConversationUpdated?: () => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [summary, setSummary] = useState<ConversationAudioSummary | null>(null);
  const [profiles, setProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [roomMembers, setRoomMembers] = useState<SceneMember[]>([]);
  const [settings, setSettings] = useState<SpeakerSettings | null>(() => getCachedModSettings());
  const [checkedKeys, setCheckedKeys] = useState<Set<string>>(new Set());
  const [exportingMode, setExportingMode] = useState<"whole" | "selected" | null>(null);
  const [syncingKey, setSyncingKey] = useState<string | null>(null);
  const [creatingForKey, setCreatingForKey] = useState<string | null>(null);
  const [newSpeakerName, setNewSpeakerName] = useState("");
  const [feedback, setFeedback] = useState<{ tone: "ok" | "err"; text: string } | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  const loadData = useCallback(async () => {
    if (!conversationId) {
      setSummary(null);
      return;
    }
    setLoading(true);
    try {
      const [audioSummary, speakerList] = await Promise.all([
        speakersApi.conversationAudioSummary(conversationId),
        speakersApi.list(),
      ]);
      setSummary(audioSummary);
      setProfiles(speakerList.profiles ?? []);
      setRoomMembers(
        (speakerList.scene.members ?? []).filter((m) => !m.is_self && m.display_name.trim()),
      );
      setSettings(speakerList.settings);
      publishModSettings(speakerList.settings);
      setCheckedKeys((prev) => {
        const validKeys = new Set(audioSummary.speakers.map((s) => s.key));
        const next = new Set<string>();
        prev.forEach((k) => {
          if (validKeys.has(k)) next.add(k);
        });
        return next;
      });
    } catch (reason) {
      setFeedback({
        tone: "err",
        text: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setLoading(false);
    }
  }, [conversationId]);

  useEffect(() => {
    return subscribeModSettings((next) => setSettings(next));
  }, []);

  useEffect(() => {
    if (!open) return;
    void loadData();
    const timer = window.setInterval(() => {
      void loadData();
    }, 3500);
    return () => window.clearInterval(timer);
  }, [open, loadData]);

  useEffect(() => {
    setCheckedKeys(new Set());
    setCreatingForKey(null);
    setNewSpeakerName("");
    setFeedback(null);
  }, [conversationId]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open]);

  const toggleKey = (key: string) => {
    setCheckedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const speakerLabel = (sp: ConversationAudioSpeaker) => {
    if (sp.key === "microphone") return t("liveAudio.selfMic");
    if (sp.key === "unassigned") return t("liveAudio.unassigned");
    return sp.display_name;
  };

  const selectedSpeakers = useMemo(
    () => (summary?.speakers ?? []).filter((s) => checkedKeys.has(s.key)),
    [summary, checkedKeys],
  );
  const selectedClipCount = useMemo(
    () => selectedSpeakers.reduce((acc, s) => acc + s.clip_count, 0),
    [selectedSpeakers],
  );
  const profilesWithVp = useMemo(
    () => profiles.filter((p) => p.has_voiceprint).length,
    [profiles],
  );

  const handleEnableRecordings = async () => {
    try {
      const updated = await updateModSettings({ save_audio_recordings: true });
      setSettings(updated);
    } catch (reason) {
      setFeedback({
        tone: "err",
        text: reason instanceof Error ? reason.message : String(reason),
      });
    }
  };

  const handleExportWhole = async () => {
    if (!conversationId || !summary || summary.total_clips === 0) return;
    setExportingMode("whole");
    setFeedback(null);
    try {
      await speakersApi.downloadConversationAudio(conversationId);
      setFeedback({ tone: "ok", text: t("liveAudio.exportedWhole") });
    } catch (reason) {
      setFeedback({
        tone: "err",
        text: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setExportingMode(null);
    }
  };

  const handleExportSelected = async () => {
    if (!conversationId || selectedSpeakers.length === 0 || selectedClipCount === 0) return;
    setExportingMode("selected");
    setFeedback(null);
    try {
      const keys = selectedSpeakers.map((s) => s.key);
      const label = selectedSpeakers.length === 1
        ? `${speakerLabel(selectedSpeakers[0])}.wav`
        : "selected_speakers.wav";
      await speakersApi.downloadConversationAudio(conversationId, {
        speakerIds: keys,
        filename: label,
      });
      setFeedback({
        tone: "ok",
        text: t("liveAudio.exportedSelected", { count: selectedSpeakers.length }),
      });
    } catch (reason) {
      setFeedback({
        tone: "err",
        text: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setExportingMode(null);
    }
  };

  const handleSyncSpeaker = async (
    fromKey: string,
    payload: { to_profile_id?: string; vrchat_user_id?: string; display_name?: string },
    targetLabel: string,
  ) => {
    if (!conversationId) return;
    setSyncingKey(fromKey);
    setFeedback(null);
    try {
      const res = await speakersApi.reassignConversationSpeaker(conversationId, {
        from_key: fromKey,
        ...payload,
      });
      if (res.speaker) {
        publishSpeakerIdentity(res.speaker);
      }
      setCreatingForKey(null);
      setNewSpeakerName("");
      await loadData();
      onConversationUpdated?.();
      setFeedback({
        tone: "ok",
        text: res.voiceprint_synced
          ? t("liveAudio.syncSuccess", {
              name: res.speaker?.display_name || targetLabel,
              samples: res.sample_count ?? 1,
            })
          : t("liveAudio.syncAssignedOnly", {
              name: res.speaker?.display_name || targetLabel,
              count: res.updated_count,
            }),
      });
    } catch (reason) {
      setFeedback({
        tone: "err",
        text: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setSyncingKey(null);
    }
  };

  const handleSelectTarget = (sp: ConversationAudioSpeaker, value: string) => {
    if (!value) return;
    if (value === "__new__") {
      setCreatingForKey(sp.key);
      setNewSpeakerName("");
      return;
    }
    if (value.startsWith("profile:")) {
      const pid = value.slice("profile:".length);
      const target = profiles.find((p) => p.id === pid);
      void handleSyncSpeaker(sp.key, { to_profile_id: pid }, target?.display_name ?? pid);
      return;
    }
    if (value.startsWith("vrcx:")) {
      const idx = Number(value.slice("vrcx:".length));
      const member = roomMembers[idx];
      if (!member) return;
      void handleSyncSpeaker(
        sp.key,
        { vrchat_user_id: member.user_id ?? undefined, display_name: member.display_name },
        member.display_name,
      );
    }
  };

  return (
    <div className="game-ocr-popover-wrap" ref={wrapRef}>
      <button
        type="button"
        className={`live-mod-pill ${open ? "active" : ""}`}
        data-tooltip={t("liveAudio.tooltip")}
        disabled={!conversationId}
        onClick={() => setOpen((v) => !v)}
      >
        <AudioLines size={13} />
        <span>
          {t("liveAudio.pill")}
          {summary && summary.total_clips > 0 ? ` · ${summary.total_clips}` : ""}
        </span>
      </button>

      {open && (
        <div
          className="game-ocr-popover live-audio-popover"
          role="dialog"
          aria-label={t("liveAudio.title")}
        >
          <div className="game-ocr-popover-head">
            <strong>
              <Waves size={15} /> {t("liveAudio.title")}
            </strong>
            <div className="game-ocr-row">
              <button
                type="button"
                className="secondary-button"
                disabled={loading}
                onClick={() => void loadData()}
                aria-label={t("common.refresh")}
              >
                <RefreshCw size={13} className={loading ? "spin" : undefined} />
              </button>
              <button
                type="button"
                className="secondary-button"
                onClick={() => setOpen(false)}
                aria-label={t("common.close")}
              >
                <X size={13} />
              </button>
            </div>
          </div>

          <p className="game-ocr-popover-desc">{t("liveAudio.desc")}</p>

          {settings && !settings.save_audio_recordings && (
            <div className="live-audio-warn">
              <span>{t("liveAudio.recordingOffHint")}</span>
              <button
                type="button"
                className="primary-button"
                onClick={() => void handleEnableRecordings()}
              >
                {t("liveAudio.enableRecording")}
              </button>
            </div>
          )}

          <div className="live-audio-summary-bar">
            <span className="live-audio-summary-text">
              {t("liveAudio.clipSummary", {
                clips: summary?.total_clips ?? 0,
                speakers: summary?.speakers.length ?? 0,
              })}
            </span>
            <button
              type="button"
              className="primary-button"
              disabled={!summary || summary.total_clips === 0 || exportingMode !== null}
              onClick={() => void handleExportWhole()}
            >
              {exportingMode === "whole" ? (
                <LoaderCircle size={13} className="spinning" />
              ) : (
                <Download size={13} />
              )}
              {exportingMode === "whole" ? t("liveAudio.exporting") : t("liveAudio.exportWhole")}
            </button>
          </div>

          <div className="live-audio-speakers-head">
            <span>{t("liveAudio.speakersHeading")}</span>
            {summary && summary.speakers.length > 0 && (
              <div className="live-audio-bulk-links">
                <button
                  type="button"
                  className="live-audio-link-btn"
                  onClick={() =>
                    setCheckedKeys(new Set(summary.speakers.filter((s) => s.clip_count > 0).map((s) => s.key)))
                  }
                >
                  {t("liveAudio.selectAll")}
                </button>
                <button
                  type="button"
                  className="live-audio-link-btn"
                  onClick={() => setCheckedKeys(new Set())}
                >
                  {t("liveAudio.clearAll")}
                </button>
              </div>
            )}
          </div>

          <div className="live-audio-speaker-list">
            {!summary || summary.speakers.length === 0 ? (
              <div className="speaker-quick-empty">{t("liveAudio.noSpeakers")}</div>
            ) : (
              summary.speakers.map((sp) => {
                const checked = checkedKeys.has(sp.key);
                const syncing = syncingKey === sp.key;
                const assignableProfiles = profiles.filter((p) => p.id !== sp.profile_id);
                return (
                  <div key={sp.key} className="live-audio-speaker-card">
                    <div className="live-audio-speaker-row">
                      <label className="live-audio-speaker-check">
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={sp.clip_count === 0}
                          onChange={() => toggleKey(sp.key)}
                        />
                        <span className="speaker-quick-dot" style={{ background: sp.color }} />
                        <span className="live-audio-speaker-info">
                          <span className="live-audio-speaker-name">{speakerLabel(sp)}</span>
                          <span className="live-audio-speaker-meta">
                            {t("liveAudio.clipCount", { count: sp.clip_count })}
                            {" · "}
                            {t("speakers.utteranceCount", { count: sp.utterance_count })}
                            {!sp.is_self && (
                              <span
                                className={`live-audio-vp-badge ${sp.has_voiceprint ? "synced" : ""}`}
                              >
                                {sp.has_voiceprint
                                  ? t("liveAudio.vpSyncedBadge", { count: sp.sample_count })
                                  : t("liveAudio.vpUnsyncedBadge")}
                              </span>
                            )}
                          </span>
                        </span>
                      </label>

                      {!sp.is_self && (
                        <select
                          className="timeline-reassign live-audio-sync-select"
                          value=""
                          disabled={syncing}
                          aria-label={t("liveAudio.syncToLibrary")}
                          onChange={(e) => {
                            handleSelectTarget(sp, e.target.value);
                            e.currentTarget.value = "";
                          }}
                        >
                          <option value="">
                            {syncing ? t("common.loading") : t("liveAudio.syncToLibrary")}
                          </option>
                          {roomMembers.length > 0 && (
                            <optgroup label={t("gameOcr.quickSpeakerRoomMembers")}>
                              {roomMembers.map((member, idx) => (
                                <option
                                  key={member.user_id || member.display_name}
                                  value={`vrcx:${idx}`}
                                >
                                  {member.display_name}
                                </option>
                              ))}
                            </optgroup>
                          )}
                          {assignableProfiles.length > 0 && (
                            <optgroup label={t("gameOcr.quickSpeakerProfiles")}>
                              {assignableProfiles.map((p) => (
                                <option key={p.id} value={`profile:${p.id}`}>
                                  {p.display_name}
                                  {p.sample_count > 0 ? ` (${p.sample_count})` : ""}
                                </option>
                              ))}
                            </optgroup>
                          )}
                          <option value="__new__">{t("liveAudio.createAndSyncOption")}</option>
                        </select>
                      )}
                    </div>

                    {creatingForKey === sp.key && (
                      <div className="live-audio-create-inline">
                        <UserPlus size={13} aria-hidden="true" />
                        <input
                          type="text"
                          value={newSpeakerName}
                          placeholder={t("liveAudio.newSpeakerPlaceholder")}
                          autoFocus
                          onChange={(e) => setNewSpeakerName(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" && newSpeakerName.trim()) {
                              void handleSyncSpeaker(
                                sp.key,
                                { display_name: newSpeakerName.trim() },
                                newSpeakerName.trim(),
                              );
                            } else if (e.key === "Escape") {
                              setCreatingForKey(null);
                            }
                          }}
                        />
                        <button
                          type="button"
                          className="primary-button"
                          disabled={!newSpeakerName.trim() || syncing}
                          onClick={() => {
                            if (!newSpeakerName.trim()) return;
                            void handleSyncSpeaker(
                              sp.key,
                              { display_name: newSpeakerName.trim() },
                              newSpeakerName.trim(),
                            );
                          }}
                        >
                          <Check size={12} />
                          {t("liveAudio.confirmSync")}
                        </button>
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </div>

          <div className="live-audio-footer">
            <button
              type="button"
              className="secondary-button live-audio-export-selected-btn"
              disabled={selectedSpeakers.length === 0 || selectedClipCount === 0 || exportingMode !== null}
              onClick={() => void handleExportSelected()}
            >
              {exportingMode === "selected" ? (
                <LoaderCircle size={13} className="spinning" />
              ) : (
                <Download size={13} />
              )}
              {exportingMode === "selected"
                ? t("liveAudio.exporting")
                : t("liveAudio.exportSelected", {
                    count: selectedSpeakers.length,
                    clips: selectedClipCount,
                  })}
            </button>
            <div className="live-audio-library-status">
              {t("liveAudio.libraryStatus", {
                total: profiles.length,
                withVp: profilesWithVp,
              })}
            </div>
          </div>

          {feedback && (
            <div
              className={`game-ocr-last-line ${feedback.tone === "err" ? "live-audio-feedback-err" : "live-audio-feedback-ok"}`}
              role="status"
            >
              {feedback.text}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
