import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  RefreshCw,
  ShieldCheck,
  Star,
  Tv,
  UserPlus,
  Users,
  Waves,
  X,
} from "lucide-react";

import { publishSpeakerIdentity } from "../../subtitles/speaker-state";
import {
  getCachedModSettings,
  publishModSettings,
  subscribeModSettings,
} from "../conversations/mod-settings-store";
import {
  speakersApi,
  type ConversationAudioSpeaker,
  type ConversationAudioSummary,
  type SessionMemberCandidate,
  type SpeakerProfileSummary,
  type SpeakerSettings,
  type SpeakerTierCounts,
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
  const [savedProfiles, setSavedProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [tierCounts, setTierCounts] = useState<SpeakerTierCounts>({ saved: 0, passerby: 0, ignored_world: 0 });
  const [sessionMembers, setSessionMembers] = useState<SessionMemberCandidate[]>([]);
  const [settings, setSettings] = useState<SpeakerSettings | null>(() => getCachedModSettings());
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
      const [audioSummary, speakerList, membersResp] = await Promise.all([
        speakersApi.conversationAudioSummary(conversationId),
        speakersApi.list(undefined, "saved"),
        speakersApi.conversationSessionMembers(conversationId),
      ]);
      setSummary(audioSummary);
      setSavedProfiles(speakerList.profiles ?? []);
      if (speakerList.counts) {
        setTierCounts(speakerList.counts);
      }
      setSessionMembers(membersResp.members ?? []);
      setSettings(speakerList.settings);
      publishModSettings(speakerList.settings);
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

  const speakerLabel = (sp: ConversationAudioSpeaker) => {
    if (sp.key === "microphone") return t("liveAudio.selfMic");
    if (sp.key === "unassigned") return t("liveAudio.unassigned");
    return sp.display_name;
  };

  const unmatchedMembers = useMemo(
    () => sessionMembers.filter((m) => !m.already_matched),
    [sessionMembers],
  );
  const matchedMembers = useMemo(
    () => sessionMembers.filter((m) => m.already_matched),
    [sessionMembers],
  );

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

  const handlePromotePasserby = async (sp: ConversationAudioSpeaker) => {
    if (!sp.profile_id) return;
    setSyncingKey(sp.key);
    setFeedback(null);
    try {
      await speakersApi.update(sp.profile_id, { tier: "saved" });
      await loadData();
      setFeedback({ tone: "ok", text: t("speakers.promotedToSaved") });
    } catch (reason) {
      setFeedback({
        tone: "err",
        text: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setSyncingKey(null);
    }
  };

  const handleMarkAsWorld = async (sp: ConversationAudioSpeaker) => {
    if (!conversationId) return;
    setSyncingKey(sp.key);
    setFeedback(null);
    try {
      const res = await speakersApi.markConversationSpeakerWorld(conversationId, sp.key);
      if (res.speaker) {
        publishSpeakerIdentity(res.speaker);
      }
      await loadData();
      onConversationUpdated?.();
      setFeedback({ tone: "ok", text: t("speakers.markedAsWorldNotice") });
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
      const target = savedProfiles.find((p) => p.id === pid);
      void handleSyncSpeaker(sp.key, { to_profile_id: pid }, target?.display_name ?? pid);
      return;
    }
    if (value.startsWith("member:")) {
      const idx = Number(value.slice("member:".length));
      const member = sessionMembers[idx];
      if (!member) return;
      void handleSyncSpeaker(
        sp.key,
        {
          ...(member.matched_profile_id ? { to_profile_id: member.matched_profile_id } : {}),
          vrchat_user_id: member.user_id ?? undefined,
          display_name: member.display_name,
        },
        member.display_name,
      );
    }
  };

  const retentionDays = settings?.audio_retention_days ?? 3;
  const otherSpeakersCount = (summary?.speakers ?? []).filter((s) => !s.is_self).length;

  return (
    <div className="game-ocr-popover-wrap" ref={wrapRef}>
      <button
        type="button"
        className={`live-mod-pill ${open ? "active" : ""}`}
        data-tooltip={t("liveAudio.tooltip")}
        disabled={!conversationId}
        onClick={() => setOpen((v) => !v)}
      >
        <Users size={13} />
        <span>
          {t("liveAudio.pill")}
          {otherSpeakersCount > 0 ? ` · ${otherSpeakersCount}` : ""}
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

          <div className="live-audio-summary-bar">
            <span className="live-audio-summary-text">
              <ShieldCheck size={13} aria-hidden="true" />{" "}
              {retentionDays > 0
                ? t("liveAudio.privacyRetentionBadge", { days: retentionDays })
                : t("liveAudio.privacyNoAudioBadge")}
            </span>
          </div>

          <div className="live-audio-speakers-head">
            <span>{t("liveAudio.speakersHeading")}</span>
            {summary && (
              <span>
                {t("liveAudio.clipSummary", {
                  clips: summary.total_clips,
                  speakers: summary.speakers.length,
                })}
              </span>
            )}
          </div>

          <div className="live-audio-speaker-list">
            {!summary || summary.speakers.length === 0 ? (
              <div className="speaker-quick-empty">{t("liveAudio.noSpeakers")}</div>
            ) : (
              summary.speakers.map((sp) => {
                const syncing = syncingKey === sp.key;
                const assignableProfiles = savedProfiles.filter((p) => p.id !== sp.profile_id);
                const isPasserby = !sp.is_self && sp.tier === "passerby";
                return (
                  <div key={sp.key} className="live-audio-speaker-card">
                    <div className="live-audio-speaker-row">
                      <div className="live-audio-speaker-check">
                        <span className="speaker-quick-dot" style={{ background: sp.color }} />
                        <span className="live-audio-speaker-info">
                          <span className="live-audio-speaker-name">
                            {speakerLabel(sp)}
                            {!sp.is_self && sp.tier === "saved" && (
                              <span className="speaker-tier-pill saved">{t("speakers.tierSavedShort")}</span>
                            )}
                            {isPasserby && (
                              <span className="speaker-tier-pill passerby">{t("speakers.tierPasserbyShort")}</span>
                            )}
                          </span>
                          <span className="live-audio-speaker-meta">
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
                      </div>

                      {!sp.is_self && (
                        <div className="live-audio-row-actions">
                          {isPasserby && sp.profile_id && (
                            <button
                              type="button"
                              className="secondary-button live-audio-icon-btn"
                              disabled={syncing}
                              title={t("speakers.promoteToSaved")}
                              onClick={() => void handlePromotePasserby(sp)}
                            >
                              <Star size={12} />
                            </button>
                          )}
                          <button
                            type="button"
                            className="secondary-button live-audio-icon-btn"
                            disabled={syncing}
                            title={t("speakers.markWorldAction")}
                            onClick={() => void handleMarkAsWorld(sp)}
                          >
                            <Tv size={12} />
                          </button>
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
                            {unmatchedMembers.length > 0 && (
                              <optgroup label={t("speakers.pickerUnmatchedSessionMembers")}>
                                {unmatchedMembers.map((member) => {
                                  const idx = sessionMembers.indexOf(member);
                                  return (
                                    <option
                                      key={`u:${member.user_id || member.display_name}`}
                                      value={`member:${idx}`}
                                    >
                                      {member.display_name}
                                      {member.is_friend ? ` (${t("speakers.friendBadge")})` : ""}
                                    </option>
                                  );
                                })}
                              </optgroup>
                            )}
                            {matchedMembers.length > 0 && (
                              <optgroup label={t("speakers.pickerMatchedSessionMembers")}>
                                {matchedMembers.map((member) => {
                                  const idx = sessionMembers.indexOf(member);
                                  return (
                                    <option
                                      key={`m:${member.user_id || member.display_name}`}
                                      value={`member:${idx}`}
                                    >
                                      {member.display_name}
                                    </option>
                                  );
                                })}
                              </optgroup>
                            )}
                            {assignableProfiles.length > 0 && (
                              <optgroup label={t("speakers.pickerSavedLibrary")}>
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
                        </div>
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
            <div className="live-audio-library-status">
              {t("liveAudio.libraryTierStatus", {
                saved: tierCounts.saved,
                passerby: tierCounts.passerby,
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
