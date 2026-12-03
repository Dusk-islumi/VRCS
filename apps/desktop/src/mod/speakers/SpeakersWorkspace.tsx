import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  Copy,
  Disc,
  Download,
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
  Sparkles,
  Square,
  Trash2,
  UserCheck,
  Users,
  Waves,
} from "lucide-react";

import { localEngineApi } from "../local-engine-api";
import { modConversationsApi } from "../conversations/api";
import {
  DEFAULT_SPEAKER_SETTINGS,
  publishAudioKeepUpdate,
  publishModSettings,
  subscribeAudioKeepUpdate,
  subscribeModSettings,
} from "../conversations/mod-settings-store";
import { ModSubtitleAudioKeepButton } from "./ModSubtitleAudioKeepButton";
import {
  speakersApi,
  type LiveSceneInfo,
  type SpeakerProfileSummary,
  type SpeakerSettings,
  type SpeakerTimelineItem,
  type SpeakerTimelineResponse,
  type WorldSummary,
  type WorldTimelineResponse,
} from "./api";

type SidebarTab = "speakers" | "worlds";

const THRESHOLD_PRESETS = [
  { value: 0.35, labelKey: "speakers.thresholdLoose" },
  { value: 0.42, labelKey: "speakers.thresholdBalanced" },
  { value: 0.50, labelKey: "speakers.thresholdStrict" },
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
  const [tab, setTab] = useState<SidebarTab>("speakers");
  const [profiles, setProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [worlds, setWorlds] = useState<WorldSummary[]>([]);
  const [settings, setSettings] = useState<SpeakerSettings>(DEFAULT_SPEAKER_SETTINGS);
  const [keepingSubtitleIds, setKeepingSubtitleIds] = useState<Set<number>>(() => new Set());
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
    setTab("speakers");
    setSelectedSpeakerId(initialSpeakerId);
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
  const [exportingAudio, setExportingAudio] = useState(false);
  const [consolidating, setConsolidating] = useState(false);
  const [consolidateNotice, setConsolidateNotice] = useState<string | null>(null);

  const loadList = useCallback(async (q?: string) => {
    setLoadingList(true);
    try {
      const [speakersResp, worldsResp] = await Promise.all([
        speakersApi.list(q),
        speakersApi.listWorlds(q),
      ]);
      setProfiles(speakersResp.profiles);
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
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadList(search);
    }, search ? 180 : 0);
    return () => window.clearTimeout(timer);
  }, [loadList, search]);

  useEffect(() => {
    if (!downloadingModel) return;
    const timer = window.setInterval(() => {
      void speakersApi.list().then((resp) => {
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
    if (tab !== "speakers" || !selectedSpeakerId) {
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
    const unsubscribeSettings = subscribeModSettings((next) => {
      setSettings(next);
    });
    const unsubscribeAudioKeep = subscribeAudioKeepUpdate(({ subtitleIds, kept }) => {
      if (!subtitleIds.length) return;
      const idSet = new Set(subtitleIds);
      setSpeakerTimeline((prev) => (prev
        ? {
            ...prev,
            items: prev.items.map((item) => (
              idSet.has(item.subtitle_id) ? { ...item, audio_kept: kept } : item
            )),
          }
        : prev));
      setWorldTimeline((prev) => (prev
        ? {
            ...prev,
            items: prev.items.map((item) => (
              idSet.has(item.subtitle_id) ? { ...item, audio_kept: kept } : item
            )),
          }
        : prev));
    });
    return () => {
      unsubscribeSettings();
      unsubscribeAudioKeep();
    };
  }, []);

  const handleToggleAudioKeep = useCallback(async (subtitleId: number, nextKept: boolean) => {
    setKeepingSubtitleIds((prev) => {
      const next = new Set(prev);
      next.add(subtitleId);
      return next;
    });
    try {
      const update = await modConversationsApi.setSubtitleAudioKeep(subtitleId, nextKept);
      publishAudioKeepUpdate({ subtitleIds: update.subtitle_ids, kept: update.kept });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setKeepingSubtitleIds((prev) => {
        const next = new Set(prev);
        next.delete(subtitleId);
        return next;
      });
    }
  }, []);

  const handleToggleEnabled = async () => {
    try {
      const updated = await speakersApi.updateSettings({
        ...settings,
        enabled: !settings.enabled,
      });
      setSettings(updated);
      publishModSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleToggleSaveAudio = async () => {
    try {
      const updated = await speakersApi.updateSettings({
        ...settings,
        save_audio_recordings: !settings.save_audio_recordings,
      });
      setSettings(updated);
      publishModSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleToggleAutoNewConv = async () => {
    try {
      const updated = await speakersApi.updateSettings({
        ...settings,
        auto_new_conversation: !settings.auto_new_conversation,
      });
      setSettings(updated);
      publishModSettings(updated);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleThresholdChange = async (value: number) => {
    try {
      const updated = await speakersApi.updateSettings({
        ...settings,
        match_threshold: value,
      });
      setSettings(updated);
      publishModSettings(updated);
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
      await speakersApi.update(selectedSpeakerId, {
        display_name: editName.trim(),
        vrchat_user_id: editVrcUid.trim(),
        notes: editNotes.trim(),
      });
      await Promise.all([
        loadList(search),
        loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery }),
      ]);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSavingProfile(false);
    }
  };

  const handleBindLiveMember = async (displayName: string, userId?: string | null) => {
    if (!selectedSpeakerId) return;
    setEditName(displayName);
    setEditVrcUid(userId ?? "");
    setSavingProfile(true);
    try {
      await speakersApi.update(selectedSpeakerId, {
        display_name: displayName,
        vrchat_user_id: userId ?? "",
      });
      await Promise.all([
        loadList(search),
        loadSpeakerTimeline(selectedSpeakerId, { world: worldFilter, q: timelineQuery }),
      ]);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSavingProfile(false);
    }
  };

  const handleMerge = async () => {
    if (!selectedSpeakerId || !mergeTargetId || mergeTargetId === selectedSpeakerId) return;
    try {
      await speakersApi.merge(selectedSpeakerId, mergeTargetId);
      setMergeTargetId("");
      setSelectedSpeakerId(mergeTargetId);
      setWorldFilter("");
      await loadList(search);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleConsolidateDuplicates = async () => {
    setConsolidating(true);
    setConsolidateNotice(null);
    try {
      const report = await speakersApi.consolidate();
      await loadList(search);
      if (report.merged_count > 0 || report.removed_empty_count > 0) {
        setConsolidateNotice(
          t("speakers.consolidateDone", {
            merged: report.merged_count,
            empty: report.removed_empty_count,
            remaining: report.remaining_count,
          }),
        );
      } else {
        setConsolidateNotice(t("speakers.consolidateClean"));
      }
      window.setTimeout(() => setConsolidateNotice(null), 5000);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setConsolidating(false);
    }
  };

  const handleDeleteSpeaker = async () => {
    if (!selectedSpeakerId) return;
    try {
      await speakersApi.remove(selectedSpeakerId);
      setSelectedSpeakerId(null);
      setSpeakerTimeline(null);
      await loadList(search);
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
      await loadList(search);
      setTab("speakers");
      setSelectedSpeakerId(created.id);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleReassignSubtitle = async (subtitleId: number, targetProfileId: string) => {
    if (!targetProfileId) return;
    try {
      await speakersApi.assignSubtitle(subtitleId, targetProfileId);
      await loadList(search);
      if (tab === "speakers" && selectedSpeakerId) {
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

  const handleExportSpeakerAudio = async (profileId: string, displayName: string) => {
    setExportingAudio(true);
    try {
      await speakersApi.downloadSpeakerAudio(profileId, {
        world: worldFilter || undefined,
        filename: `${displayName}_voice.wav`,
      });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setExportingAudio(false);
    }
  };

  const otherProfiles = useMemo(
    () => profiles.filter((p) => p.id !== selectedSpeakerId),
    [profiles, selectedSpeakerId],
  );

  const liveOtherMembers = useMemo(
    () => scene.members.filter((m) => !m.is_self),
    [scene.members],
  );

  const closestThreshold = useMemo(() => {
    return THRESHOLD_PRESETS.reduce((best, item) =>
      Math.abs(item.value - settings.match_threshold) < Math.abs(best.value - settings.match_threshold)
        ? item
        : best,
    ).value;
  }, [settings.match_threshold]);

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

          <button
            type="button"
            className={`speakers-toggle-btn ${settings.save_audio_recordings ? "active" : ""}`}
            onClick={() => void handleToggleSaveAudio()}
          >
            <Disc size={14} />
            {settings.save_audio_recordings ? t("speakers.saveAudioOn") : t("speakers.saveAudioOff")}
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
            disabled={consolidating || profiles.length < 2}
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
            onClick={() => void loadList(search)}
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

      {consolidateNotice && (
        <div className="speakers-model-banner" role="status">
          <span>{consolidateNotice}</span>
          <button type="button" className="secondary-button" onClick={() => setConsolidateNotice(null)}>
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
          <div className="speakers-tabs" data-active-index={tab === "speakers" ? "0" : "1"}>
            <button
              type="button"
              className={tab === "speakers" ? "active" : ""}
              onClick={() => setTab("speakers")}
            >
              <Users size={14} />
              {t("speakers.tabPeople", { count: profiles.length })}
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

          <div className="speakers-search-box">
            <Search size={14} />
            <input
              type="search"
              value={search}
              placeholder={tab === "speakers" ? t("speakers.searchPeople") : t("speakers.searchWorlds")}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>

          <div className="speakers-list">
            {tab === "speakers" ? (
              profiles.length === 0 ? (
                <div className="speakers-empty-list">
                  <Users size={24} />
                  <p>{t("speakers.emptyPeople")}</p>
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
          {tab === "speakers" ? (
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
                    {liveOtherMembers.length > 0 && (
                      <div className="speaker-quick-bind">
                        <Link2 size={13} />
                        <span>{t("speakers.quickBindVrcx")}</span>
                        {liveOtherMembers.slice(0, 6).map((member) => (
                          <button
                            key={member.user_id ?? member.display_name}
                            type="button"
                            className="speaker-chip"
                            onClick={() => void handleBindLiveMember(member.display_name, member.user_id)}
                          >
                            {member.display_name}
                          </button>
                        ))}
                      </div>
                    )}

                    <div className="speaker-action-row">
                      {otherProfiles.length > 0 && (
                        <div className="speaker-merge-group">
                          <Merge size={13} />
                          <select
                            value={mergeTargetId}
                            onChange={(e) => setMergeTargetId(e.target.value)}
                          >
                            <option value="">{t("speakers.mergeSelect")}</option>
                            {otherProfiles.map((p) => (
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
                        disabled={exportingAudio || !speakerTimeline.items.some((item) => item.has_audio)}
                        onClick={() => void handleExportSpeakerAudio(
                          speakerTimeline.profile.id,
                          speakerTimeline.profile.display_name,
                        )}
                      >
                        <Download size={14} />
                        {exportingAudio ? t("speakers.exportingAudio") : t("speakers.exportAudio")}
                      </button>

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
                                <>
                                  <button
                                    type="button"
                                    className={`timeline-audio-btn ${playingSubtitleId === item.subtitle_id ? "playing" : ""}`}
                                    onClick={() => void handleTogglePlayAudio(item.subtitle_id)}
                                  >
                                    {playingSubtitleId === item.subtitle_id ? <Square size={10} /> : <Play size={10} />}
                                    <span>{playingSubtitleId === item.subtitle_id ? t("speakers.stopAudio") : t("speakers.playAudio")}</span>
                                  </button>
                                  <ModSubtitleAudioKeepButton
                                    compact
                                    subtitleId={item.subtitle_id}
                                    clip={{ has_audio: item.has_audio, kept: Boolean(item.audio_kept) }}
                                    busy={keepingSubtitleIds.has(item.subtitle_id)}
                                    onToggle={handleToggleAudioKeep}
                                  />
                                </>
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
                              {otherProfiles.length > 0 && (
                                <select
                                  className="timeline-reassign"
                                  aria-label={t("speakers.reassign")}
                                  defaultValue=""
                                  onChange={(e) => {
                                    if (e.target.value) {
                                      void handleReassignSubtitle(item.subtitle_id, e.target.value);
                                    }
                                  }}
                                >
                                  <option value="">{t("speakers.reassign")}</option>
                                  {otherProfiles.map((p) => (
                                    <option key={p.id} value={p.id}>{p.display_name}</option>
                                  ))}
                                </select>
                              )}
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
                                setTab("speakers");
                                setSelectedSpeakerId(item.speaker_profile_id);
                                setWorldFilter(worldTimeline.world_name);
                              }}
                            >
                              <span
                                className="speaker-dot"
                                style={{ background: item.speaker_color ?? "#60a5fa" }}
                              />
                              {item.speaker_name}
                            </button>
                          ) : (
                            <span className="timeline-speaker-pill muted">{t("speakers.unknownSpeaker")}</span>
                          )}
                          <time>{formatShortTime(item.created_at, locale)}</time>
                          {item.has_audio && (
                            <>
                              <button
                                type="button"
                                className={`timeline-audio-btn ${playingSubtitleId === item.subtitle_id ? "playing" : ""}`}
                                onClick={() => void handleTogglePlayAudio(item.subtitle_id)}
                              >
                                {playingSubtitleId === item.subtitle_id ? <Square size={10} /> : <Play size={10} />}
                                <span>{playingSubtitleId === item.subtitle_id ? t("speakers.stopAudio") : t("speakers.playAudio")}</span>
                              </button>
                              <ModSubtitleAudioKeepButton
                                compact
                                subtitleId={item.subtitle_id}
                                clip={{ has_audio: item.has_audio, kept: Boolean(item.audio_kept) }}
                                busy={keepingSubtitleIds.has(item.subtitle_id)}
                                onToggle={handleToggleAudioKeep}
                              />
                            </>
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
