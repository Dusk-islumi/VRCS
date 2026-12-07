import { useCallback, useEffect, useMemo, useState, type RefObject } from "react";
import { Globe2, ListTree, LoaderCircle, Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { Subtitle } from "../../subtitles/types";
import {
  modConversationsApi,
  type ModConversationSettings,
  type ModConversationTimelineResponse,
} from "./api";
import {
  DEFAULT_MOD_CONVERSATION_SETTINGS,
  getCachedConversationSettings,
  loadConversationSettings,
  subscribeConversationSegmentsTrigger,
  subscribeConversationSettings,
} from "./mod-settings-store";

interface TimelineTick {
  key: string;
  label: string;
  empty?: boolean;
  subtitleId: number | null;
  worldName?: string;
}

export function ModConversationTimelineRail({
  conversationId,
  isActiveConversation,
  subtitleCount,
  subtitles,
  scrollContainerRef,
  onJumpToSubtitle,
}: {
  conversationId: string;
  isActiveConversation: boolean;
  subtitleCount: number;
  subtitles: Subtitle[];
  scrollContainerRef: RefObject<HTMLDivElement | null>;
  onJumpToSubtitle: (conversationId: string, subtitleId: number) => void;
}) {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<ModConversationSettings>(
    () => getCachedConversationSettings() ?? DEFAULT_MOD_CONVERSATION_SETTINGS,
  );
  const [timeline, setTimeline] = useState<ModConversationTimelineResponse | null>(null);
  const [generating, setGenerating] = useState(false);
  const [errorText, setErrorText] = useState("");
  const [activeKey, setActiveKey] = useState<string | null>(null);

  useEffect(() => {
    const unsub = subscribeConversationSettings((next) => setSettings(next));
    void loadConversationSettings()
      .then((loaded) => setSettings(loaded))
      .catch(() => undefined);
    return unsub;
  }, []);

  const fetchTimeline = useCallback(async () => {
    try {
      const resp = await modConversationsApi.timeline(conversationId);
      setTimeline(resp);
      setErrorText("");
    } catch {
      // ignore transient errors
    }
  }, [conversationId]);

  useEffect(() => {
    setTimeline(null);
    setActiveKey(null);
    setErrorText("");
    void fetchTimeline();
  }, [conversationId, subtitleCount, fetchTimeline]);

  useEffect(() => {
    return subscribeConversationSegmentsTrigger(({ conversationId: triggeredId }) => {
      if (triggeredId === conversationId) {
        void fetchTimeline();
      }
    });
  }, [conversationId, fetchTimeline]);

  const segmentsBusy =
    timeline?.segments_status === "pending" || timeline?.segments_status === "running";

  useEffect(() => {
    if (!segmentsBusy) return;
    const timer = window.setInterval(() => {
      void fetchTimeline();
    }, 2000);
    return () => window.clearInterval(timer);
  }, [segmentsBusy, fetchTimeline]);

  const effectiveMode = useMemo<"world" | "ai">(() => {
    if (settings.timeline_mode === "ai") return "ai";
    const worldsCount = timeline?.worlds?.length ?? 0;
    if (worldsCount <= 1 && settings.timeline_fallback_ai) return "ai";
    return "world";
  }, [settings.timeline_fallback_ai, settings.timeline_mode, timeline?.worlds?.length]);

  // Reverse chronological -> chronological lookup for matching world markers in DOM
  const worldSubtitleIdByName = useMemo(() => {
    const map = new Map<string, number>();
    for (let i = subtitles.length - 1; i >= 0; i -= 1) {
      const item = subtitles[i];
      if (item.id === null) continue;
      if (item.source === "world") {
        const key = item.text.trim().toLowerCase();
        if (key && !map.has(key)) map.set(key, item.id);
      }
    }
    return map;
  }, [subtitles]);

  const ticks = useMemo<TimelineTick[]>(() => {
    if (!timeline) return [];
    if (effectiveMode === "world") {
      return timeline.worlds.map((world, idx) => ({
        key: `w-${idx}-${world.world_name}`,
        label: world.display_label || world.world_name,
        empty: world.subtitle_count === 0,
        subtitleId: worldSubtitleIdByName.get(world.world_name.trim().toLowerCase()) ?? null,
        worldName: world.world_name,
      }));
    }
    return timeline.segments.map((seg, idx) => ({
      key: `s-${idx}-${seg.subtitle_id ?? idx}`,
      label: seg.title,
      subtitleId: seg.subtitle_id,
    }));
  }, [effectiveMode, timeline, worldSubtitleIdByName]);

  const jumpToTick = (tick: TimelineTick) => {
    setActiveKey(tick.key);
    const container = scrollContainerRef.current;
    if (tick.subtitleId !== null) {
      const target = container?.querySelector<HTMLElement>(
        `[data-subtitle-id="${tick.subtitleId}"]`,
      );
      if (target) {
        target.scrollIntoView({ behavior: "smooth", block: "center" });
        return;
      }
      onJumpToSubtitle(conversationId, tick.subtitleId);
      return;
    }
    if (tick.worldName && container) {
      const markers = [...container.querySelectorAll<HTMLElement>(".world-marker")];
      const normalized = tick.worldName.trim().toLowerCase();
      const match = markers.find((el) =>
        (el.textContent ?? "").toLowerCase().includes(normalized),
      );
      if (match) {
        match.scrollIntoView({ behavior: "smooth", block: "center" });
      }
    }
  };

  const handleGenerateSegments = async () => {
    if (generating || segmentsBusy) return;
    setGenerating(true);
    setErrorText("");
    try {
      await modConversationsApi.generateSegments(conversationId, true);
      await fetchTimeline();
    } catch (reason) {
      setErrorText(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setGenerating(false);
    }
  };

  if (subtitleCount <= 0) return null;

  const isAiMode = effectiveMode === "ai";
  const hasReadySegments =
    timeline?.segments_status === "ready" && (timeline.segments?.length ?? 0) > 0;
  // User rule: show "Generate AI Segments" button directly on right rail ONLY when not yet generated;
  // once generated ("ready"), regeneration moves to the conversation's right-click/context menu.
  const showGenerateButton = isAiMode && !isActiveConversation && !hasReadySegments;

  if (!showGenerateButton && ticks.length === 0) return null;

  return (
    <aside
      className="mod-timeline-rail"
      aria-label={t(
        isAiMode
          ? "modConversations.timeline.aiAriaLabel"
          : "modConversations.timeline.worldAriaLabel",
      )}
    >
      {showGenerateButton ? (
        <div className="mod-timeline-generate-wrap">
          <button
            type="button"
            className="mod-timeline-generate-btn"
            disabled={generating || segmentsBusy || (timeline !== null && !timeline.configured)}
            title={
              timeline && !timeline.configured
                ? t("modConversations.timeline.notConfigured")
                : errorText || undefined
            }
            onClick={() => void handleGenerateSegments()}
          >
            {generating || segmentsBusy ? (
              <LoaderCircle size={13} className="spinning" aria-hidden="true" />
            ) : (
              <Sparkles size={13} aria-hidden="true" />
            )}
            <span>
              {t(
                generating || segmentsBusy
                  ? "modConversations.timeline.generating"
                  : "modConversations.timeline.generateSegments",
              )}
            </span>
          </button>
          {(errorText || timeline?.segments_status === "failed") && (
            <span className="mod-timeline-error-dot" title={errorText || timeline?.segments_error || ""} />
          )}
        </div>
      ) : (
        <div className="mod-timeline-ticks-shell">
          <div className="mod-timeline-mode-badge" aria-hidden="true">
            {isAiMode ? <ListTree size={12} /> : <Globe2 size={12} />}
            <span>
              {t(
                isAiMode
                  ? "modConversations.settings.timelineModes.ai"
                  : "modConversations.settings.timelineModes.world",
              )}
            </span>
          </div>
          <nav className="mod-timeline-ticks">
            {ticks.map((tick) => (
              <button
                key={tick.key}
                type="button"
                className={[
                  "mod-timeline-tick",
                  activeKey === tick.key ? "active" : "",
                  tick.empty ? "is-empty" : "",
                ].filter(Boolean).join(" ")}
                title={tick.label}
                onClick={() => jumpToTick(tick)}
              >
                <span className="mod-timeline-tick-label">{tick.label}</span>
                <span className="mod-timeline-tick-bar" aria-hidden="true" />
              </button>
            ))}
          </nav>
        </div>
      )}
    </aside>
  );
}
