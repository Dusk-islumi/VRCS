import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  Copy,
  Download,
  Eraser,
  FolderPlus,
  Globe,
  Link2,
  MapPin,
  Merge,
  MessageSquare,
  Play,
  Plus,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  Square,
  Star,
  Trash2,
  Tv,
  Undo2,
  UserCheck,
  Users,
  Waves,
} from "lucide-react";

import { localEngineApi } from "../local-engine-api";
import {
  DEFAULT_SPEAKER_SETTINGS,
  publishModSettings,
  subscribeModSettings,
  updateModSettings,
} from "../conversations/mod-settings-store";
import {
  speakersApi,
  type LiveSceneInfo,
  type SpeakerProfileSummary,
  type SpeakerSettings,
  type SpeakerTier,
  type SpeakerTierCounts,
  type SpeakerTimelineItem,
  type SpeakerTimelineResponse,
  type WorldSummary,
  type WorldTimelineResponse,
} from "./api";

type SidebarTab = "saved" | "passerby" | "ignored_world" | "worlds";

const THRESHOLD_PRESETS = [
  { value: 0.35, labelKey: "speakers.thresholdLoose" },
  { value: 0.42, labelKey: "speakers.thresholdBalanced" },
  { value: 0.50, labelKey: "speakers.thresholdStrict" },
];

const AUDIO_RETENTION_PRESETS = [
  { value: 0, labelKey: "speakers.retentionOff" },
  { value: 1, labelKey: "speakers.retention1d" },
  { value: 3, labelKey: "speakers.retention3d" },
  { value: 7, labelKey: "speakers.retention7d" },
];

function formatShortTime(iso: string, locale: string): string {
  try {
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return iso;
    return new Intl.DateTimeFormat(locale || undefined, {
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    }).format(date);
  } catch {
    return iso;
  }
}

function initialChar(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "?";
  const match = trimmed.match(/#(\d+)/);
  if (match) return match[1].slice(-2);
  return Array.from(trimmed)[0]?.toUpperCase() ?? "?";
}

function buildMarkdownTranscript(title: string, items: SpeakerTimelineItem[], locale: string): string {
  const lines: string[] = [`# ${title}`, ""];
  const ordered = [...items].reverse();
  let lastWorld: string | null | undefined = undefined;
  for (const item of ordered) {
    if (item.world_name !== lastWorld) {
      lastWorld = item.world_name;
      lines.push(`## ${item.world_name ?? "Unknown World"}`);
      lines.push("");
    }
    const ts = formatShortTime(item.created_at, locale);
    const who = item.speaker_name ? `**${item.speaker_name}** ` : "";
    const co = item.room_members
      .filter((m) => !m.is_self && m.display_name !== item.speaker_name)
      .map((m) => m.display_name);
    const coSuffix = co.length > 0 ? ` _(with ${co.slice(0, 6).join(", ")})_` : "";
    lines.push(`- \`${ts}\` ${who}${item.text}${coSuffix}`);
    if (item.translations.length > 0) {
      lines.push(`  > ${item.translations[0].text}`);
    }
  }
  return lines.join("\n");
}

export function SpeakersWorkspace({
  locale,
  initialSpeakerId = null,
}: {
  locale: string;
  initialSpeakerId?: string | null;
}) {
  const { t } = useTranslation();
  const [tab, setTab] = useState<SidebarTab>("saved");
  const [profiles, setProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [savedProfilesForMerge, setSavedProfilesForMerge] = useState<SpeakerProfileSummary[]>([]);
  const [tierCounts, setTierCounts] = useState<SpeakerTierCounts>({
    saved: 0,
    passerby: 0,
    ignored_world: 0,
  });
  const [worlds, setWorlds] = useState<WorldSummary[]>([]);
  const [settings, setSettings] = useState<SpeakerSettings>(DEFAULT_SPEAKER_SETTINGS);
  const [playingSubtitleId, setPlayingSubtitleId] = useState<number | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const audioUrlRef = useRef<string | null>(null);

  const stopAudioPlayback = useCallback(() => {
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current = null;
    }
    if (audioUrlRef.current) {
      URL.revokeObjectURL(audioUrlRef.current);
      audioUrlRef.current = null;
    }
    setPlayingSubtitleId(null);
  }, []);

  useEffect(() => () => stopAudioPlayback(), [stopAudioPlayback]);

  const handleTogglePlayAudio = async (subtitleId: number) => {
    if (playingSubtitleId === subtitleId) {
      stopAudioPlayback();
      return;
    }
    stopAudioPlayback();
    try {
      const url = await speakersApi.fetchAudioUrl(subtitleId);
      audioUrlRef.current = url;
      const audio = new Audio(url);
      audioRef.current = audio;
      setPlayingSubtitleId(subtitleId);
      audio.onended = () => stopAudioPlayback();
      audio.onerror = () => stopAudioPlayback();
      await audio.play();
    } catch (reason) {
      stopAudioPlayback();
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const [modelInstalled, setModelInstalled] = useState(true);
  const [modelId, setModelId] = useState("speaker_campplus_zh_en");
  const [downloadingModel, setDownloadingModel] = useState(false);
  const [scene, setScene] = useState<LiveSceneInfo>({ vrcx_state: "disabled", world_name: null, members: [] });

  const [search, setSearch] = useState("");
  const [loadingList, setLoadingList] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [selectedSpeakerId, setSelectedSpeakerId] = useState<string | null>(initialSpeakerId);
  const [selectedWorldName, setSelectedWorldName] = useState<string | null>(null);

  useEffect(() => {
    if (!initialSpeakerId) return;
    setSelectedSpeakerId(initialSpeakerId);
    void speakersApi
      .timeline(initialSpeakerId, { limit: 1 })
      .then((resp) => {
        const tier = resp.profile.tier;
        setTab(tier === "passerby" || tier === "ignored_world" ? tier : "saved");
      })
      .catch(() => setTab("saved"));
  }, [initialSpeakerId]);

  const [speakerTimeline, setSpeakerTimeline] = useState<SpeakerTimelineResponse | null>(null);
  const [worldFilter, setWorldFilter] = useState<string>("");
  const [timelineQuery, setTimelineQuery] = useState("");
  const [loadingTimeline, setLoadingTimeline] = useState(false);

  const [worldTimeline, setWorldTimeline] = useState<WorldTimelineResponse | null>(null);
  const [worldQuery, setWorldQuery] = useState("");
  const [loadingWorldTimeline, setLoadingWorldTimeline] = useState(false);

  // Profile editor state
  const [editName, setEditName] = useState("");
  const [editVrcUid, setEditVrcUid] = useState("");
  const [editNotes, setEditNotes] = useState("");
  const [savingProfile, setSavingProfile] = useState(false);
  const [mergeTargetId, setMergeTargetId] = useState("");
  const [creatingSpeaker, setCreatingSpeaker] = useState(false);
  const [newSpeakerName, setNewSpeakerName] = useState("");
  const [copiedNotice, setCopiedNotice] = useState(false);
  const [consolidating, setConsolidating] = useState(false);
  const [purgingAudio, setPurgingAudio] = useState(false);
  const [clearingPasserby, setClearingPasserby] = useState(false);
  const [noticeBanner, setNoticeBanner] = useState<string | null>(null);

  const activeTier: SpeakerTier = tab === "worlds" ? "saved" : tab;

  const showNotice = useCallback((message: string) => {
    setNoticeBanner(message);
    window.setTimeout(() => {
      setNoticeBanner((current) => (current === message ? null : current));
    }, 5000);
  }, []);

  const loadList = useCallback(async (q?: string, tierOverride?: SpeakerTier) => {
    const requestedTier = tierOverride ?? activeTier;
    setLoadingList(true);
    try {
      const [speakersResp, savedResp, worldsResp] = await Promise.all([
        speakersApi.list(q, requestedTier),
        requestedTier === "saved" ? Promise.resolve(null) : speakersApi.list(undefined, "saved"),
        speakersApi.listWorlds(q),
      ]);
      setProfiles(speakersResp.profiles);
      setSavedProfilesForMerge(savedResp ? savedResp.profiles : speakersResp.profiles);
      if (speakersResp.counts) {
        setTierCounts(speakersResp.counts);
      }
      setSettings(speakersResp.settings);
      publishModSettings(speakersResp.settings);
      setModelInstalled(speakersResp.model_installed);
      setModelId(speakersResp.model_id);
      setScene(speakersResp.scene);
      setWorlds(worldsResp.worlds);
      setError(null);
      setSelectedSpeakerId((current) => {
        if (current && speakersResp.profiles.some((p) => p.id === current)) return current;
        return speakersResp.profiles[0]?.id ?? null;
      });
      setSelectedWorldName((current) => {
        if (current && worldsResp.worlds.some((w) => w.world_name === current)) return current;
        return worldsResp.worlds[0]?.world_name ?? null;
      });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoadingList(false);
    }
  }, [activeTier]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadList(search, activeTier);
    }, search ? 180 : 0);
    return () => window.clearTimeout(timer);
  }, [loadList, search, activeTier]);

  useEffect(() => {
    if (!downloadingModel) return;
    const timer = window.setInterval(() => {
      void speakersApi.list(undefined, "saved").then((resp) => {
        if (resp.model_installed) {
          setModelInstalled(true);
          setDownloadingModel(false);
        }
      }).catch(() => undefined);
    }, 1500);
    return () => window.clearInterval(timer);
  }, [downloadingModel]);

  const loadSpeakerTimeline = useCallback(async (
    profileId: string,
    opts?: { world?: string; q?: string; beforeId?: number; append?: boolean },
  ) => {
    setLoadingTimeline(true);
    try {
      const resp = await speakersApi.timeline(profileId, {
        world: opts?.world || undefined,
        q: opts?.q || undefined,
        before_id: opts?.beforeId,
        limit: 80,
      });
      setSpeakerTimeline((prev) => (opts?.append && prev
        ? { ...resp, items: [...prev.items, ...resp.items] }
        : resp));
      if (!opts?.append) {
        setEditName(resp.profile.display_name);
        setEditVrcUid(resp.profile.vrchat_user_id ?? "");
        setEditNotes(resp.profile.notes ?? "");
      }
      setError(null);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoadingTimeline(false);
    }
  }, []);

  useEffect(() => {
    if (tab === "worlds" || !selectedSpeakerId) {
      if (!selectedSpeakerId) setSpeakerTimeline(null);
      return;
    }
    const timer = window.setTimeout(() => {
      void loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery });
    }, timelineQuery ? 180 : 0);
    return () => window.clearTimeout(timer);
  }, [tab, selectedSpeakerId, worldFilter, timelineQuery, loadSpeakerTimeline]);

  const loadWorldTimeline = useCallback(async (
    world: string,
    opts?: { q?: string; beforeId?: number; append?: boolean },
  ) => {
    setLoadingWorldTimeline(true);
    try {
      const resp = await speakersApi.worldTimeline(world, {
        q: opts?.q || undefined,
        before_id: opts?.beforeId,
        limit: 80,
      });
      setWorldTimeline((prev) => (opts?.append && prev
        ? { ...resp, items: [...prev.items, ...resp.items] }
        : resp));
      setError(null);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoadingWorldTimeline(false);
    }
  }, []);

  useEffect(() => {
    if (tab !== "worlds" || !selectedWorldName) {
      if (!selectedWorldName) setWorldTimeline(null);
      return;
    }
    const timer = window.setTimeout(() => {
      void loadWorldTimeline(selectedWorldName, { q: worldQuery });
    }, worldQuery ? 180 : 0);
    return () => window.clearTimeout(timer);
  }, [tab, selectedWorldName, worldQuery, loadWorldTimeline]);

  useEffect(() => {
    return subscribeModSettings((next) => {
      setSettings(next);
    });
  }, []);

  const handleToggleEnabled = async () => {
    try {
      const updated = await updateModSettings({ enabled: !settings.enabled });
      setSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleRetentionChange = async (days: number) => {
    try {
      const updated = await updateModSettings({
        audio_retention_days: days,
        save_audio_recordings: days > 0,
      });
      setSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handlePurgeCachedAudio = async () => {
    setPurgingAudio(true);
    try {
      const res = await speakersApi.purgeCachedAudio();
      showNotice(t("speakers.purgeAudioDone", { count: res.deleted_files }));
      if (tab !== "worlds" && selectedSpeakerId) {
        await loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery });
      } else if (tab === "worlds" && selectedWorldName) {
        await loadWorldTimeline(selectedWorldName, { q: worldQuery });
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPurgingAudio(false);
    }
  };

  const handleToggleAutoNewConv = async () => {
    try {
      const updated = await updateModSettings({
        auto_new_conversation: !settings.auto_new_conversation,
      });
      setSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleThresholdChange = async (value: number) => {
    try {
      const updated = await updateModSettings({ match_threshold: value });
      setSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleDownloadModel = async () => {
    setDownloadingModel(true);
    try {
      await localEngineApi.download(modelId);
    } catch (reason) {
      setDownloadingModel(false);
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleSaveProfile = async () => {
    if (!selectedSpeakerId || !editName.trim()) return;
    setSavingProfile(true);
    try {
      const updated = await speakersApi.update(selectedSpeakerId, {
        display_name: editName.trim(),
        vrchat_user_id: editVrcUid.trim(),
        notes: editNotes.trim(),
      });
      const targetTab: SidebarTab = updated.tier === "saved" ? "saved" : updated.tier;
      setTab(targetTab);
      await Promise.all([
        loadList(search, updated.tier),
        loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery }),
      ]);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSavingProfile(false);
    }
  };

  const handleSetProfileTier = async (profileId: string, nextTier: SpeakerTier) => {
    setSavingProfile(true);
    try {
      await speakersApi.update(profileId, { tier: nextTier });
      if (nextTier === "saved") {
        showNotice(t("speakers.promotedToSaved"));
        setTab("saved");
        setSelectedSpeakerId(profileId);
        await loadList(search, "saved");
      } else if (nextTier === "ignored_world") {
        showNotice(t("speakers.markedAsWorldNotice"));
        await loadList(search, activeTier);
      } else {
        showNotice(t("speakers.movedToPasserby"));
        await loadList(search, activeTier);
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSavingProfile(false);
    }
  };

  const handleBindMember = async (displayName: string, userId?: string | null) => {
    if (!selectedSpeakerId) return;
    setEditName(displayName);
    setEditVrcUid(userId ?? "");
    setSavingProfile(true);
    try {
      await speakersApi.update(selectedSpeakerId, {
        display_name: displayName,
        vrchat_user_id: userId ?? "",
        tier: "saved",
      });
      setTab("saved");
      setSelectedSpeakerId(selectedSpeakerId);
      await Promise.all([
        loadList(search, "saved"),
        loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery }),
      ]);
      showNotice(t("speakers.promotedToSaved"));
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSavingProfile(false);
    }
  };

  const handleMerge = async () => {
    if (!selectedSpeakerId || !mergeTargetId || mergeTargetId === selectedSpeakerId) return;
    try {
      const merged = await speakersApi.merge(selectedSpeakerId, mergeTargetId);
      setMergeTargetId("");
      setTab(merged.tier === "saved" ? "saved" : merged.tier);
      setSelectedSpeakerId(merged.id);
      setWorldFilter("");
      await loadList(search, merged.tier);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleConsolidateDuplicates = async () => {
    setConsolidating(true);
    try {
      const report = await speakersApi.consolidate();
      await loadList(search, activeTier);
      if (report.merged_count > 0 || report.removed_empty_count > 0) {
        showNotice(
          t("speakers.consolidateDone", {
            merged: report.merged_count,
            empty: report.removed_empty_count,
            remaining: report.remaining_count,
          }),
        );
      } else {
        showNotice(t("speakers.consolidateClean"));
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setConsolidating(false);
    }
  };

  const handleClearPasserby = async () => {
    setClearingPasserby(true);
    try {
      const res = await speakersApi.clearPasserby();
      setSelectedSpeakerId(null);
      setSpeakerTimeline(null);
      await loadList(search, activeTier);
      showNotice(t("speakers.clearPasserbyDone", { count: res.removed_count }));
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setClearingPasserby(false);
    }
  };

  const handleDeleteSpeaker = async () => {
    if (!selectedSpeakerId) return;
    try {
      await speakersApi.remove(selectedSpeakerId);
      setSelectedSpeakerId(null);
      setSpeakerTimeline(null);
      await loadList(search, activeTier);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleCreateSpeaker = async () => {
    if (!newSpeakerName.trim()) return;
    try {
      const created = await speakersApi.create({ display_name: newSpeakerName.trim() });
      setNewSpeakerName("");
      setCreatingSpeaker(false);
      setTab("saved");
      await loadList(search, "saved");
      setSelectedSpeakerId(created.id);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleReassignSubtitle = async (subtitleId: number, targetValue: string) => {
    if (!targetValue) return;
    try {
      if (targetValue === "__world__") {
        await speakersApi.markSubtitleWorld(subtitleId, false);
        showNotice(t("speakers.markedAsWorldNotice"));
      } else {
        await speakersApi.assignSubtitle(subtitleId, targetValue);
      }
      await loadList(search, activeTier);
      if (tab !== "worlds" && selectedSpeakerId) {
        await loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery });
      } else if (tab === "worlds" && selectedWorldName) {
        await loadWorldTimeline(selectedWorldName, { q: worldQuery });
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleCopyMarkdown = async (title: string, items: SpeakerTimelineItem[]) => {
    try {
      await navigator.clipboard.writeText(buildMarkdownTranscript(title, items, locale));
      setCopiedNotice(true);
      window.setTimeout(() => setCopiedNotice(false), 1800);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const mergeTargets = useMemo(
    () => savedProfilesForMerge.filter((p) => p.id !== selectedSpeakerId),
    [savedProfilesForMerge, selectedSpeakerId],
  );

  // Merge live room members and historical co-present players for one-click post-hoc binding!
  const quickBindCandidates = useMemo(() => {
    const out: Array<{ display_name: string; user_id: string | null; is_friend?: boolean; live?: boolean }> = [];
    const seen = new Set<string>();
    for (const m of scene.members) {
      if (m.is_self || !m.display_name.trim()) continue;
      const key = (m.user_id || m.display_name).toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({
        display_name: m.display_name,
        user_id: m.user_id ?? null,
        is_friend: m.is_friend,
        live: true,
      });
    }
    for (const co of speakerTimeline?.co_present ?? []) {
      const key = (co.user_id || co.display_name).toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({
        display_name: co.display_name,
        user_id: co.user_id ?? null,
        live: false,
      });
    }
    return out.slice(0, 10);
  }, [scene.members, speakerTimeline?.co_present]);

  const closestThreshold = useMemo(() => {
    return THRESHOLD_PRESETS.reduce((best, item) =>
      Math.abs(item.value - settings.match_threshold) < Math.abs(best.value - settings.match_threshold)
        ? item
        : best,
    ).value;
  }, [settings.match_threshold]);

  const activeRetentionDays = settings.audio_retention_days ?? (settings.save_audio_recordings ? 3 : 0);

  return (
    <div className="speakers-workspace">
      <header className="speakers-header">
        <div className="speakers-header-title">
          <div className="speakers-header-heading">
            <Waves size={20} />
            <h1>{t("speakers.title")}</h1>
          </div>
          <div className="speakers-scene-pill" data-connected={Boolean(scene.world_name)}>
            <Globe size={14} />
            {scene.world_name ? (
              <span>
                {scene.vrcx_state === "connected" ? "VRCX-0" : "VRChat"} · <strong>{scene.world_name}</strong>
                {scene.members.length > 0 && ` (${t("speakers.memberCount", { count: scene.members.length })})`}
              </span>
            ) : (
              <span>{t("speakers.noActiveRoom")}</span>
            )}
          </div>
        </div>

        <div className="speakers-header-controls">
          <button
            type="button"
            className={`speakers-toggle-btn ${settings.enabled ? "active" : ""}`}
            onClick={() => void handleToggleEnabled()}
          >
            <UserCheck size={14} />
            {settings.enabled ? t("speakers.autoIdOn") : t("speakers.autoIdOff")}
          </button>

          <label className="speakers-threshold-select" title={t("speakers.retentionTooltip")}>
            <ShieldCheck size={13} aria-hidden="true" />
            <span>{t("speakers.retentionLabel")}</span>
            <select
              value={activeRetentionDays}
              onChange={(e) => void handleRetentionChange(Number(e.target.value))}
            >
              {AUDIO_RETENTION_PRESETS.map((preset) => (
                <option key={preset.value} value={preset.value}>
                  {t(preset.labelKey)}
                </option>
              ))}
            </select>
          </label>

          <button
            type="button"
            className="secondary-button"
            disabled={purgingAudio}
            title={t("speakers.purgeAudioTooltip")}
            onClick={() => void handlePurgeCachedAudio()}
          >
            <Eraser size={14} />
            {purgingAudio ? t("common.loading") : t("speakers.purgeAudioBtn")}
          </button>

          <button
            type="button"
            className={`speakers-toggle-btn ${settings.auto_new_conversation ? "active" : ""}`}
            onClick={() => void handleToggleAutoNewConv()}
          >
            <FolderPlus size={14} />
            {settings.auto_new_conversation ? t("speakers.autoNewConvOn") : t("speakers.autoNewConvOff")}
          </button>

          <label className="speakers-threshold-select">
            <span>{t("speakers.sensitivity")}</span>
            <select
              value={closestThreshold}
              onChange={(e) => void handleThresholdChange(Number(e.target.value))}
            >
              {THRESHOLD_PRESETS.map((preset) => (
                <option key={preset.value} value={preset.value}>
                  {t(preset.labelKey)}
                </option>
              ))}
            </select>
          </label>

          <button
            type="button"
            className="secondary-button"
            disabled={consolidating || (tierCounts.saved + tierCounts.passerby) < 2}
            onClick={() => void handleConsolidateDuplicates()}
          >
            <Sparkles size={14} />
            {consolidating ? t("speakers.consolidating") : t("speakers.consolidate")}
          </button>

          <button
            type="button"
            className="secondary-button"
            onClick={() => setCreatingSpeaker((v) => !v)}
          >
            <Plus size={14} />
            {t("speakers.newProfile")}
          </button>

          <button
            type="button"
            className="secondary-button"
            disabled={loadingList}
            onClick={() => void loadList(search, activeTier)}
          >
            <RefreshCw size={14} className={loadingList ? "spin" : undefined} />
            {t("common.refresh")}
          </button>
        </div>
      </header>

      {!modelInstalled && (
        <div className="speakers-model-banner" role="status">
          <div>
            <strong>{t("speakers.modelMissingTitle")}</strong>
            <p>{t("speakers.modelMissingDesc")}</p>
          </div>
          <button
            type="button"
            className="primary-button"
            disabled={downloadingModel}
            onClick={() => void handleDownloadModel()}
          >
            <Download size={14} />
            {downloadingModel ? t("common.downloading") : t("speakers.downloadModel")}
          </button>
        </div>
      )}

      {creatingSpeaker && (
        <div className="speakers-create-bar">
          <input
            type="text"
            value={newSpeakerName}
            placeholder={t("speakers.newProfilePlaceholder")}
            onChange={(e) => setNewSpeakerName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void handleCreateSpeaker();
            }}
          />
          <button type="button" className="primary-button" onClick={() => void handleCreateSpeaker()}>
            {t("common.save")}
          </button>
          <button type="button" className="secondary-button" onClick={() => setCreatingSpeaker(false)}>
            {t("common.cancel")}
          </button>
        </div>
      )}

      {noticeBanner && (
        <div className="speakers-model-banner" role="status">
          <span>{noticeBanner}</span>
          <button type="button" className="secondary-button" onClick={() => setNoticeBanner(null)}>
            {t("common.close")}
          </button>
        </div>
      )}

      {error && (
        <div className="speakers-error" role="alert">
          <span>{error}</span>
          <button type="button" onClick={() => setError(null)}>{t("common.close")}</button>
        </div>
      )}

      <div className="speakers-shell">
        <aside className="speakers-sidebar">
          <div className="speakers-tabs" data-active-index={tab === "worlds" ? "1" : "0"}>
            <button
              type="button"
              className={tab === "saved" ? "active" : ""}
              onClick={() => setTab("saved")}
            >
              <Star size={14} />
              {t("speakers.tabSaved", { count: tierCounts.saved })}
            </button>
            <button
              type="button"
              className={tab === "worlds" ? "active" : ""}
              onClick={() => setTab("worlds")}
            >
              <Globe size={14} />
              {t("speakers.tabWorlds", { count: worlds.length })}
            </button>
          </div>

          <div className="speakers-pool-switcher">
            <button
              type="button"
              className={`speakers-pool-pill ${tab === "passerby" ? "active" : ""}`}
              onClick={() => setTab(tab === "passerby" ? "saved" : "passerby")}
            >
              <Users size={12} />
              <span>{t("speakers.tabPasserby", { count: tierCounts.passerby })}</span>
            </button>
            {tierCounts.ignored_world > 0 && (
              <button
                type="button"
                className={`speakers-pool-pill ${tab === "ignored_world" ? "active" : ""}`}
                onClick={() => setTab(tab === "ignored_world" ? "saved" : "ignored_world")}
              >
                <Tv size={12} />
                <span>{t("speakers.tabIgnoredWorld", { count: tierCounts.ignored_world })}</span>
              </button>
            )}
          </div>

          {tab === "passerby" && (
            <div className="speakers-pool-note">
              <span>{t("speakers.passerbyPoolHint")}</span>
              {tierCounts.passerby > 0 && (
                <button
                  type="button"
                  className="live-audio-link-btn"
                  disabled={clearingPasserby}
                  onClick={() => void handleClearPasserby()}
                >
                  {clearingPasserby ? t("common.loading") : t("speakers.clearPasserbyBtn")}
                </button>
              )}
            </div>
          )}

          <div className="speakers-search-box">
            <Search size={14} />
            <input
              type="search"
              value={search}
              placeholder={tab === "worlds" ? t("speakers.searchWorlds") : t("speakers.searchPeople")}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>

          <div className="speakers-list">
            {tab !== "worlds" ? (
              profiles.length === 0 ? (
                <div className="speakers-empty-list">
                  <Users size={24} />
                  <p>
                    {tab === "saved"
                      ? t("speakers.emptySaved")
                      : tab === "passerby"
                        ? t("speakers.emptyPasserby")
                        : t("speakers.emptyIgnoredWorld")}
                  </p>
                </div>
              ) : (
                profiles.map((profile) => {
                  const active = profile.id === selectedSpeakerId;
                  return (
                    <button
                      key={profile.id}
                      type="button"
                      className={`speaker-card ${active ? "active" : ""}`}
                      onClick={() => {
                        setSelectedSpeakerId(profile.id);
                        setWorldFilter("");
                        setTimelineQuery("");
                      }}
                    >
                      <span className="speaker-avatar" style={{ background: profile.color }}>
                        {initialChar(profile.display_name)}
                      </span>
                      <div className="speaker-card-body">
                        <div className="speaker-card-top">
                          <strong className="speaker-card-name">{profile.display_name}</strong>
                          {profile.vrchat_user_id && (
                            <span className="speaker-vrc-badge" title={profile.vrchat_user_id}>VRC</span>
                          )}
                        </div>
                        <div className="speaker-card-meta">
                          <span>{t("speakers.utteranceCount", { count: profile.utterance_count })}</span>
                          <span>·</span>
                          <span>{t("speakers.sampleCount", { count: profile.sample_count })}</span>
                        </div>
                        {profile.last_world_name && (
                          <div className="speaker-card-world">
                            <MapPin size={11} />
                            <span>{profile.last_world_name}</span>
                          </div>
                        )}
                      </div>
                    </button>
                  );
                })
              )
            ) : worlds.length === 0 ? (
              <div className="speakers-empty-list">
                <Globe size={24} />
                <p>{t("speakers.emptyWorlds")}</p>
              </div>
            ) : (
              worlds.map((world) => {
                const active = world.world_name === selectedWorldName;
                return (
                  <button
                    key={world.world_name}
                    type="button"
                    className={`speaker-card ${active ? "active" : ""}`}
                    onClick={() => {
                      setSelectedWorldName(world.world_name);
                      setWorldQuery("");
                    }}
                  >
                    <span className="speaker-avatar world-avatar">
                      <Globe size={16} />
                    </span>
                    <div className="speaker-card-body">
                      <div className="speaker-card-top">
                        <strong className="speaker-card-name">{world.world_name}</strong>
                      </div>
                      <div className="speaker-card-meta">
                        <span>{t("speakers.utteranceCount", { count: world.utterance_count })}</span>
                        <span>·</span>
                        <span>{t("speakers.speakerCount", { count: world.speaker_count })}</span>
                      </div>
                      {world.speakers.length > 0 && (
                        <div className="speaker-card-world">
                          <Users size={11} />
                          <span>{world.speakers.slice(0, 4).join(", ")}</span>
                        </div>
                      )}
                    </div>
                  </button>
                );
              })
            )}
          </div>
        </aside>

        <section className="speakers-detail">
          {tab !== "worlds" ? (
            !speakerTimeline ? (
              <div className="speakers-detail-empty">
                <Waves size={32} />
                <h3>{t("speakers.emptyDetailTitle")}</h3>
                <p>{t("speakers.emptyDetailDesc")}</p>
              </div>
            ) : (
              <>
                <div className="speaker-profile-header">
                  <div className="speaker-profile-editor">
                    <span
                      className="speaker-avatar large"
                      style={{ background: speakerTimeline.profile.color }}
                    >
                      {initialChar(editName || speakerTimeline.profile.display_name)}
                    </span>
                    <div className="speaker-profile-fields">
                      <div className="speaker-field-row">
                        <input
                          className="speaker-name-input"
                          type="text"
                          value={editName}
                          onChange={(e) => setEditName(e.target.value)}
                          placeholder={t("speakers.displayName")}
                        />
                        <input
                          className="speaker-uid-input"
                          type="text"
                          value={editVrcUid}
                          onChange={(e) => setEditVrcUid(e.target.value)}
                          placeholder="VRChat usr_..."
                        />
                        <button
                          type="button"
                          className="primary-button"
                          disabled={savingProfile || !editName.trim()}
                          onClick={() => void handleSaveProfile()}
                        >
                          {t("common.save")}
                        </button>
                      </div>
                      <div className="speaker-field-row">
                        <input
                          className="speaker-notes-input"
                          type="text"
                          value={editNotes}
                          onChange={(e) => setEditNotes(e.target.value)}
                          placeholder={t("speakers.notesPlaceholder")}
                        />
                      </div>
                    </div>
                  </div>

                  <div className="speaker-profile-actions">
                    {quickBindCandidates.length > 0 && speakerTimeline.profile.tier !== "ignored_world" && (
                      <div className="speaker-quick-bind">
                        <Link2 size={13} />
                        <span>{t("speakers.quickBindSessionMembers")}</span>
                        {quickBindCandidates.map((member) => (
                          <button
                            key={member.user_id ?? member.display_name}
                            type="button"
                            className="speaker-chip"
                            title={member.user_id ?? undefined}
                            onClick={() => void handleBindMember(member.display_name, member.user_id)}
                          >
                            {member.display_name}
                            {member.is_friend ? ` · ${t("speakers.friendBadge")}` : ""}
                          </button>
                        ))}
                      </div>
                    )}

                    <div className="speaker-action-row">
                      {speakerTimeline.profile.tier === "passerby" && (
                        <>
                          <button
                            type="button"
                            className="primary-button"
                            disabled={savingProfile}
                            onClick={() => void handleSetProfileTier(speakerTimeline.profile.id, "saved")}
                          >
                            <Star size={14} />
                            {t("speakers.promoteToSaved")}
                          </button>
                          <button
                            type="button"
                            className="secondary-button"
                            disabled={savingProfile}
                            onClick={() => void handleSetProfileTier(speakerTimeline.profile.id, "ignored_world")}
                          >
                            <Tv size={14} />
                            {t("speakers.markWorldAction")}
                          </button>
                        </>
                      )}

                      {speakerTimeline.profile.tier === "saved" && (
                        <button
                          type="button"
                          className="secondary-button"
                          disabled={savingProfile}
                          onClick={() => void handleSetProfileTier(speakerTimeline.profile.id, "passerby")}
                        >
                          <Undo2 size={14} />
                          {t("speakers.demoteToPasserby")}
                        </button>
                      )}

                      {speakerTimeline.profile.tier === "ignored_world" && (
                        <button
                          type="button"
                          className="secondary-button"
                          disabled={savingProfile}
                          onClick={() => void handleSetProfileTier(speakerTimeline.profile.id, "passerby")}
                        >
                          <Undo2 size={14} />
                          {t("speakers.restoreFromIgnored")}
                        </button>
                      )}

                      {mergeTargets.length > 0 && speakerTimeline.profile.tier !== "ignored_world" && (
                        <div className="speaker-merge-group">
                          <Merge size={13} />
                          <select
                            value={mergeTargetId}
                            onChange={(e) => setMergeTargetId(e.target.value)}
                          >
                            <option value="">{t("speakers.mergeSelect")}</option>
                            {mergeTargets.map((p) => (
                              <option key={p.id} value={p.id}>
                                {p.display_name} ({p.utterance_count})
                              </option>
                            ))}
                          </select>
                          <button
                            type="button"
                            className="secondary-button"
                            disabled={!mergeTargetId}
                            onClick={() => void handleMerge()}
                          >
                            {t("speakers.mergeConfirm")}
                          </button>
                        </div>
                      )}

                      <button
                        type="button"
                        className="secondary-button"
                        disabled={speakerTimeline.items.length === 0}
                        onClick={() => void handleCopyMarkdown(speakerTimeline.profile.display_name, speakerTimeline.items)}
                      >
                        {copiedNotice ? <Check size={14} /> : <Copy size={14} />}
                        {copiedNotice ? t("speakers.copied") : t("speakers.exportMarkdown")}
                      </button>

                      <button
                        type="button"
                        className="secondary-button danger-button"
                        onClick={() => void handleDeleteSpeaker()}
                      >
                        <Trash2 size={14} />
                        {t("common.delete")}
                      </button>
                    </div>
                  </div>

                  {(speakerTimeline.worlds.length > 0 || speakerTimeline.co_present.length > 0) && (
                    <div className="speaker-insights">
                      {speakerTimeline.worlds.length > 0 && (
                        <div className="speaker-insight-row">
                          <span className="insight-label">
                            <MapPin size={13} />
                            {t("speakers.visitedWorlds")}
                          </span>
                          <div className="insight-chips">
                            <button
                              type="button"
                              className={`speaker-chip ${worldFilter === "" ? "active" : ""}`}
                              onClick={() => setWorldFilter("")}
                            >
                              {t("speakers.allWorlds")}
                            </button>
                            {speakerTimeline.worlds.map((w) => (
                              <button
                                key={w.world_name}
                                type="button"
                                className={`speaker-chip ${worldFilter === w.world_name ? "active" : ""}`}
                                onClick={() => setWorldFilter(w.world_name)}
                              >
                                {w.world_name} ({w.utterance_count})
                              </button>
                            ))}
                          </div>
                        </div>
                      )}
                      {speakerTimeline.co_present.length > 0 && (
                        <div className="speaker-insight-row">
                          <span className="insight-label">
                            <Users size={13} />
                            {t("speakers.coPresentFriends")}
                          </span>
                          <div className="insight-chips">
                            {speakerTimeline.co_present.slice(0, 10).map((friend) => (
                              <span key={friend.user_id ?? friend.display_name} className="speaker-chip static">
                                {friend.display_name} ×{friend.count}
                              </span>
                            ))}
                          </div>
                        </div>
                      )}
                    </div>
                  )}

                  <div className="timeline-toolbar">
                    <div className="speakers-search-box inline">
                      <Search size={14} />
                      <input
                        type="search"
                        value={timelineQuery}
                        placeholder={t("speakers.searchUtterances")}
                        onChange={(e) => setTimelineQuery(e.target.value)}
                      />
                    </div>
                  </div>
                </div>

                <div className="speakers-timeline-list">
                  {speakerTimeline.items.length === 0 ? (
                    <div className="speakers-empty-list">
                      <p>{loadingTimeline ? t("common.loading") : t("speakers.noUtterances")}</p>
                    </div>
                  ) : (
                    <>
                      {speakerTimeline.items.map((item) => {
                        const coNames = item.room_members
                          .filter((m) => !m.is_self && m.display_name !== speakerTimeline.profile.display_name)
                          .map((m) => m.display_name);
                        return (
                          <article key={item.subtitle_id} className="timeline-item">
                            <div className="timeline-item-meta">
                              <time>{formatShortTime(item.created_at, locale)}</time>
                              {item.has_audio && (
                                <button
                                  type="button"
                                  className={`timeline-audio-btn ${playingSubtitleId === item.subtitle_id ? "playing" : ""}`}
                                  onClick={() => void handleTogglePlayAudio(item.subtitle_id)}
                                >
                                  {playingSubtitleId === item.subtitle_id ? <Square size={10} /> : <Play size={10} />}
                                  <span>{playingSubtitleId === item.subtitle_id ? t("speakers.stopAudio") : t("speakers.playAudio")}</span>
                                </button>
                              )}
                              {item.conversation_title && (
                                <span className="timeline-conv-tag">
                                  <MessageSquare size={11} />
                                  {item.conversation_title}
                                </span>
                              )}
                              {item.world_name && (
                                <span className="timeline-world-tag">
                                  <MapPin size={11} />
                                  {item.world_name}
                                </span>
                              )}
                              {coNames.length > 0 && (
                                <span className="timeline-co-tag" title={coNames.join(", ")}>
                                  <Users size={11} />
                                  {coNames.slice(0, 3).join(", ")}
                                  {coNames.length > 3 ? ` +${coNames.length - 3}` : ""}
                                </span>
                              )}
                              <select
                                className="timeline-reassign"
                                aria-label={t("speakers.reassign")}
                                defaultValue=""
                                onChange={(e) => {
                                  if (e.target.value) {
                                    void handleReassignSubtitle(item.subtitle_id, e.target.value);
                                    e.currentTarget.value = "";
                                  }
                                }}
                              >
                                <option value="">{t("speakers.reassign")}</option>
                                {mergeTargets.map((p) => (
                                  <option key={p.id} value={p.id}>{p.display_name}</option>
                                ))}
                                <option value="__world__">{t("speakers.markWorldAction")}</option>
                              </select>
                            </div>
                            <p className="timeline-item-text">{item.text}</p>
                            {item.translations.length > 0 && (
                              <p className="timeline-item-translation">{item.translations[0].text}</p>
                            )}
                          </article>
                        );
                      })}
                      {speakerTimeline.has_more && speakerTimeline.next_before_id && (
                        <button
                          type="button"
                          className="secondary-button load-more-btn"
                          disabled={loadingTimeline}
                          onClick={() => void loadSpeakerTimeline(speakerTimeline.profile.id, {
                            world: worldFilter,
                            q: timelineQuery,
                            beforeId: speakerTimeline.next_before_id ?? undefined,
                            append: true,
                          })}
                        >
                          {t("speakers.loadMore")}
                        </button>
                      )}
                    </>
                  )}
                </div>
              </>
            )
          ) : !worldTimeline ? (
            <div className="speakers-detail-empty">
              <Globe size={32} />
              <h3>{t("speakers.emptyWorldDetailTitle")}</h3>
              <p>{t("speakers.emptyWorldDetailDesc")}</p>
            </div>
          ) : (
            <>
              <div className="speaker-profile-header">
                <div className="world-detail-top">
                  <div className="world-detail-title">
                    <Globe size={20} />
                    <h2>{worldTimeline.world_name}</h2>
                  </div>
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={worldTimeline.items.length === 0}
                    onClick={() => void handleCopyMarkdown(worldTimeline.world_name, worldTimeline.items)}
                  >
                    {copiedNotice ? <Check size={14} /> : <Copy size={14} />}
                    {copiedNotice ? t("speakers.copied") : t("speakers.exportMarkdown")}
                  </button>
                </div>
                <div className="timeline-toolbar">
                  <div className="speakers-search-box inline">
                    <Search size={14} />
                    <input
                      type="search"
                      value={worldQuery}
                      placeholder={t("speakers.searchUtterances")}
                      onChange={(e) => setWorldQuery(e.target.value)}
                    />
                  </div>
                </div>
              </div>

              <div className="speakers-timeline-list">
                {worldTimeline.items.length === 0 ? (
                  <div className="speakers-empty-list">
                    <p>{loadingWorldTimeline ? t("common.loading") : t("speakers.noUtterances")}</p>
                  </div>
                ) : (
                  <>
                    {worldTimeline.items.map((item) => (
                      <article key={item.subtitle_id} className="timeline-item">
                        <div className="timeline-item-meta">
                          {item.speaker_name && item.speaker_profile_id ? (
                            <button
                              type="button"
                              className="timeline-speaker-pill"
                              onClick={() => {
                                setSelectedSpeakerId(item.speaker_profile_id);
                                setWorldFilter(worldTimeline.world_name);
                                void speakersApi
                                  .timeline(item.speaker_profile_id!, { limit: 1 })
                                  .then((resp) => setTab(resp.profile.tier === "passerby" ? "passerby" : "saved"))
                                  .catch(() => setTab("saved"));
                              }}
                            >
                              <span
                                className="speaker-dot"
                                style={{ background: item.speaker_color ?? "#60a5fa" }}
                              />
                              {item.speaker_name}
                            </button>
                          ) : item.source === "world" ? (
                            <span className="timeline-speaker-pill muted">{t("speakers.worldAudioLabel")}</span>
                          ) : (
                            <span className="timeline-speaker-pill muted">{t("speakers.unknownSpeaker")}</span>
                          )}
                          <time>{formatShortTime(item.created_at, locale)}</time>
                          {item.has_audio && (
                            <button
                              type="button"
                              className={`timeline-audio-btn ${playingSubtitleId === item.subtitle_id ? "playing" : ""}`}
                              onClick={() => void handleTogglePlayAudio(item.subtitle_id)}
                            >
                              {playingSubtitleId === item.subtitle_id ? <Square size={10} /> : <Play size={10} />}
                              <span>{playingSubtitleId === item.subtitle_id ? t("speakers.stopAudio") : t("speakers.playAudio")}</span>
                            </button>
                          )}
                          {item.conversation_title && (
                            <span className="timeline-conv-tag">
                              <MessageSquare size={11} />
                              {item.conversation_title}
                            </span>
                          )}
                          {item.room_members.length > 0 && (
                            <span className="timeline-co-tag">
                              <Users size={11} />
                              {item.room_members.filter((m) => !m.is_self).slice(0, 4).map((m) => m.display_name).join(", ")}
                            </span>
                          )}
                        </div>
                        <p className="timeline-item-text">{item.text}</p>
                        {item.translations.length > 0 && (
                          <p className="timeline-item-translation">{item.translations[0].text}</p>
                        )}
                      </article>
                    ))}
                    {worldTimeline.has_more && worldTimeline.next_before_id && (
                      <button
                        type="button"
                        className="secondary-button load-more-btn"
                        disabled={loadingWorldTimeline}
                        onClick={() => void loadWorldTimeline(worldTimeline.world_name, {
                          q: worldQuery,
                          beforeId: worldTimeline.next_before_id ?? undefined,
                          append: true,
                        })}
                      >
                        {t("speakers.loadMore")}
                      </button>
                    )}
                  </>
                )}
              </div>
            </>
          )}
        </section>
      </div>
    </div>
  );
}
