import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  BookOpenText,
  CheckSquare,
  ChevronDown,
  GraduationCap,
  MessageSquare,
  MessageSquarePlus,
  Mic,
  PanelLeftClose,
  Pin,
  PinOff,
  Plus,
  Search,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";

import type { Page } from "../../app/app-types";
import { useAnimatedPresence } from "../../shared/hooks/use-animated-presence";
import { ConfirmDialog } from "../../app/components/ConfirmDialog";
import type { ConversationIcon, ConversationSummary } from "../../conversations/conversations";
import {
  DEFAULT_CONVERSATION_SIDEBAR_WIDTH,
  MAX_CONVERSATION_SIDEBAR_WIDTH,
  MIN_CONVERSATION_SIDEBAR_WIDTH,
  normalizeConversationSidebarWidth,
} from "../../conversations/conversation-sidebar-width";
import {
  ConversationActionsPopover,
  conversationActionsPosition,
  type ConversationActionsPosition,
} from "../../conversations/ConversationActionsPopover";
import { ConversationRow } from "../../conversations/ConversationSidebarItems";
import { useConversationSidebarResize } from "../../conversations/useConversationSidebarResize";
import {
  modConversationsApi,
  type ModConversationMetaItem,
  type ModSegmentsStatus,
} from "../conversations/api";
import {
  ModConversationHoverCard,
  type HoverAnchorRect,
} from "../conversations/ModConversationHoverCard";
import {
  getCachedModSettings,
  loadModSettings,
  publishConversationPinUpdate,
  publishConversationSegmentsTrigger,
  subscribeConversationPinUpdate,
  subscribeConversationSummaryUpdate,
  subscribeModSettings,
} from "../conversations/mod-settings-store";
import {
  groupConversationsByTime,
  type ConversationTimeBucketKey,
} from "../conversations/time-groups";
import { ModCollapsedSidebar } from "./ModCollapsedSidebar";

const HOVER_OPEN_DELAY_MS = 220;
const HOVER_CLOSE_DELAY_MS = 120;
const META_MIN_FETCH_INTERVAL_MS = 3000;

type ModSidebarProps = {
  open: boolean;
  page?: Page;
  learningAvailable?: boolean;
  glossaryAvailable?: boolean;
  updateAvailable?: boolean;
  conversations: ConversationSummary[];
  activeId?: string;
  selectedId?: string;
  width: number;
  onPreviewWidth?: (width: number) => void;
  onWidthChange: (width: number) => void;
  onResizeStateChange: (resizing: boolean) => void;
  onToggle: () => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  onPageChange?: (page: Page) => void;
  onPageIntent?: (page: Page) => void;
  onRename: (id: string, title: string) => void;
  onIconChange: (id: string, icon: ConversationIcon | null) => void;
  onResetCustomization: (id: string) => void;
  onDelete: (id: string) => Promise<void>;
  onGenerateTitle: (id: string, regenerate: boolean) => Promise<void>;
  titleConfigured: boolean;
  onOpenTitleSettings: () => void;
  onOpenGlobalSearch: () => void;
};

type HoverPreviewState = {
  conversationId: string;
  rect: HoverAnchorRect;
};

function GroupSelectCheckbox({
  checked,
  indeterminate,
  label,
  onChange,
}: {
  checked: boolean;
  indeterminate: boolean;
  label: string;
  onChange: () => void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (inputRef.current) {
      inputRef.current.indeterminate = indeterminate;
    }
  }, [indeterminate]);
  return (
    <input
      ref={inputRef}
      type="checkbox"
      className="mod-sidebar-checkbox mod-group-checkbox"
      checked={checked}
      aria-label={label}
      onChange={onChange}
    />
  );
}

export const ModConversationSidebar = memo(function ModConversationSidebar({
  open,
  page = "live",
  learningAvailable = false,
  glossaryAvailable = false,
  updateAvailable = false,
  conversations,
  activeId,
  selectedId,
  width,
  onPreviewWidth,
  onWidthChange,
  onResizeStateChange,
  onToggle,
  onNew,
  onSelect,
  onPageChange,
  onPageIntent,
  onRename,
  onIconChange,
  onResetCustomization,
  onDelete,
  onGenerateTitle,
  titleConfigured,
  onOpenTitleSettings,
  onOpenGlobalSearch,
}: ModSidebarProps) {
  const { t } = useTranslation();
  const [collapsedGroups, setCollapsedGroups] = useState<Set<ConversationTimeBucketKey>>(
    () => new Set(),
  );
  const [autoNewConversation, setAutoNewConversation] = useState<boolean | null>(
    () => getCachedModSettings()?.auto_new_conversation ?? null,
  );
  const [metaById, setMetaById] = useState<Record<string, ModConversationMetaItem>>({});
  const [segmentsStatusById, setSegmentsStatusById] = useState<Record<string, ModSegmentsStatus>>({});
  const [hoverPreview, setHoverPreview] = useState<HoverPreviewState | null>(null);
  const hoverTimerRef = useRef<number | null>(null);
  const hoverCloseTimerRef = useRef<number | null>(null);
  const lastMetaFetchAtRef = useRef(0);
  const metaThrottleTimerRef = useRef<number | null>(null);

  const [selectMode, setSelectMode] = useState(false);
  const [selectedBulkIds, setSelectedBulkIds] = useState<Set<string>>(() => new Set());
  const [bulkBusy, setBulkBusy] = useState(false);
  const [pendingBulkDelete, setPendingBulkDelete] = useState<string[] | null>(null);

  const [actionsId, setActionsId] = useState<string | null>(null);
  const [actionsPopoverPosition, setActionsPopoverPosition] = useState<ConversationActionsPosition | null>(null);
  const [choosingIcon, setChoosingIcon] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState("");
  const [pendingDelete, setPendingDelete] = useState<ConversationSummary | null>(null);
  const [deleting, setDeleting] = useState(false);
  const actionsTriggerRef = useRef<HTMLButtonElement>(null);

  const pinnedIds = useMemo(() => {
    const next = new Set<string>();
    for (const [id, meta] of Object.entries(metaById)) {
      if (meta?.pinned_at) next.add(id);
    }
    return next;
  }, [metaById]);

  const timeGroups = useMemo(
    () => groupConversationsByTime(conversations, activeId, undefined, pinnedIds),
    [activeId, conversations, pinnedIds],
  );

  const cancelHoverClose = useCallback(() => {
    if (hoverCloseTimerRef.current !== null) {
      window.clearTimeout(hoverCloseTimerRef.current);
      hoverCloseTimerRef.current = null;
    }
  }, []);

  const clearHover = useCallback(() => {
    if (hoverTimerRef.current !== null) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
    cancelHoverClose();
    setHoverPreview(null);
  }, [cancelHoverClose]);

  const scheduleCloseHover = useCallback(() => {
    if (hoverTimerRef.current !== null) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
    cancelHoverClose();
    hoverCloseTimerRef.current = window.setTimeout(() => {
      hoverCloseTimerRef.current = null;
      setHoverPreview(null);
    }, HOVER_CLOSE_DELAY_MS);
  }, [cancelHoverClose]);

  useEffect(() => () => {
    if (hoverTimerRef.current !== null) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
    if (hoverCloseTimerRef.current !== null) {
      window.clearTimeout(hoverCloseTimerRef.current);
      hoverCloseTimerRef.current = null;
    }
    if (metaThrottleTimerRef.current !== null) {
      window.clearTimeout(metaThrottleTimerRef.current);
      metaThrottleTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    const unsubscribeSettings = subscribeModSettings((settings) => {
      setAutoNewConversation(settings.auto_new_conversation);
    });
    void loadModSettings()
      .then((settings) => setAutoNewConversation(settings.auto_new_conversation))
      .catch(() => undefined);
    return unsubscribeSettings;
  }, []);

  // Prune stale IDs from multi-select when conversations list changes
  useEffect(() => {
    const valid = new Set(conversations.map((c) => c.id));
    setSelectedBulkIds((prev) => {
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (valid.has(id)) next.add(id);
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [conversations]);

  const catalogSignature = useMemo(
    () => conversations.map((c) => `${c.id}:${c.endedAt ?? ""}:${c.summaryTitle ?? ""}`).join("|"),
    [conversations],
  );

  const fetchMetaNow = useCallback(async () => {
    lastMetaFetchAtRef.current = Date.now();
    try {
      const response = await modConversationsApi.meta();
      setMetaById(response.items ?? {});
      setAutoNewConversation((prev) => (prev === null ? response.auto_new_conversation : prev));
    } catch {
      // ignore transient errors while core starts up
    }
  }, []);

  const refreshMeta = useCallback((immediate = false) => {
    const now = Date.now();
    const elapsed = now - lastMetaFetchAtRef.current;
    if (immediate || lastMetaFetchAtRef.current === 0 || elapsed >= META_MIN_FETCH_INTERVAL_MS) {
      if (metaThrottleTimerRef.current !== null) {
        window.clearTimeout(metaThrottleTimerRef.current);
        metaThrottleTimerRef.current = null;
      }
      void fetchMetaNow();
      return;
    }
    if (metaThrottleTimerRef.current !== null) return;
    metaThrottleTimerRef.current = window.setTimeout(() => {
      metaThrottleTimerRef.current = null;
      void fetchMetaNow();
    }, META_MIN_FETCH_INTERVAL_MS - elapsed);
  }, [fetchMetaNow]);

  useEffect(() => {
    refreshMeta();
  }, [open, catalogSignature, refreshMeta]);

  useEffect(() => {
    const unsubSummary = subscribeConversationSummaryUpdate(({ conversationId, summary }) => {
      if (summary) {
        setMetaById((prev) => {
          const existing = prev[conversationId];
          return {
            ...prev,
            [conversationId]: {
              vrchat_world_name: existing?.vrchat_world_name ?? null,
              vrchat_room_type: existing?.vrchat_room_type ?? null,
              pinned_at: existing?.pinned_at ?? null,
              worlds: existing?.worlds ?? [],
              speakers: existing?.speakers ?? [],
              summary_text: summary.summary_text,
              summary_status: summary.summary_status,
              summary_error: summary.summary_error,
              summary_updated_at: summary.summary_updated_at,
            },
          };
        });
      } else {
        refreshMeta(true);
      }
    });
    const unsubPin = subscribeConversationPinUpdate(({ conversationId, pinned }) => {
      setMetaById((prev) => {
        const existing = prev[conversationId];
        return {
          ...prev,
          [conversationId]: {
            vrchat_world_name: existing?.vrchat_world_name ?? null,
            vrchat_room_type: existing?.vrchat_room_type ?? null,
            pinned_at: pinned ? new Date().toISOString() : null,
            worlds: existing?.worlds ?? [],
            speakers: existing?.speakers ?? [],
            summary_text: existing?.summary_text ?? null,
            summary_status: existing?.summary_status ?? "idle",
            summary_error: existing?.summary_error ?? null,
            summary_updated_at: existing?.summary_updated_at ?? null,
          },
        };
      });
    });
    return () => {
      unsubSummary();
      unsubPin();
    };
  }, [refreshMeta]);

  const closeActions = useCallback((restoreFocus = false) => {
    setActionsId(null);
    setChoosingIcon(false);
    if (restoreFocus) window.requestAnimationFrame(() => actionsTriggerRef.current?.focus());
  }, []);

  const resize = useConversationSidebarResize({
    width,
    onPreviewWidth,
    onWidthChange,
    onResizeStateChange,
    onBeforeStart: () => {
      closeActions();
      clearHover();
    },
  });

  useEffect(() => {
    if (!open || selectMode || editingId !== null || actionsId !== null || resize.resizing || pendingDelete !== null) {
      clearHover();
    }
  }, [actionsId, clearHover, editingId, open, pendingDelete, resize.resizing, selectMode]);

  const exitSelectMode = useCallback(() => {
    setSelectMode(false);
    setSelectedBulkIds(new Set());
  }, []);

  const handleToggle = () => {
    if (resize.resizing) resize.finish();
    closeActions();
    clearHover();
    exitSelectMode();
    setEditingId(null);
    onToggle();
  };

  const navigateTo = (next: Page) => {
    closeActions();
    clearHover();
    onPageChange?.(next);
  };

  const handleNew = () => {
    closeActions();
    clearHover();
    onNew();
    if (page !== "live") onPageChange?.("live");
  };

  const selectConversation = (id: string) => {
    closeActions();
    clearHover();
    onSelect(id);
    if (page !== "live") onPageChange?.("live");
  };

  const openActions = (
    conversation: ConversationSummary,
    target: HTMLButtonElement,
    clientX: number,
    clientY: number,
  ) => {
    if (selectMode) return;
    clearHover();
    actionsTriggerRef.current = target;
    setActionsPopoverPosition(conversationActionsPosition(clientX, clientY));
    setChoosingIcon(false);
    setActionsId(conversation.id);
    if (!conversation.active && conversation.subtitleCount > 0) {
      void modConversationsApi
        .timeline(conversation.id)
        .then((resp) => {
          setSegmentsStatusById((prev) => ({ ...prev, [conversation.id]: resp.segments_status }));
        })
        .catch(() => undefined);
    }
  };

  const handleTogglePin = async (conversationId: string, nextPinned: boolean) => {
    publishConversationPinUpdate({ conversationId, pinned: nextPinned });
    try {
      await modConversationsApi.setPinned(conversationId, nextPinned);
    } catch {
      publishConversationPinUpdate({ conversationId, pinned: !nextPinned });
    }
  };

  const handleRegenerateSegments = async (conversationId: string) => {
    setSegmentsStatusById((prev) => ({ ...prev, [conversationId]: "pending" }));
    try {
      await modConversationsApi.generateSegments(conversationId, true);
      publishConversationSegmentsTrigger({ conversationId });
    } catch {
      setSegmentsStatusById((prev) => ({ ...prev, [conversationId]: "failed" }));
    }
  };

  const startRename = (conversation: ConversationSummary) => {
    clearHover();
    setEditDraft(conversation.title);
    setEditingId(conversation.id);
    closeActions();
  };

  const toggleGroup = (key: ConversationTimeBucketKey) => {
    clearHover();
    setCollapsedGroups((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const toggleBulkId = (id: string) => {
    setSelectedBulkIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleGroupBulk = (items: ConversationSummary[]) => {
    setSelectedBulkIds((prev) => {
      const next = new Set(prev);
      const allSelected = items.every((item) => next.has(item.id));
      for (const item of items) {
        if (allSelected) next.delete(item.id);
        else next.add(item.id);
      }
      return next;
    });
  };

  const selectedBulkList = useMemo(
    () => conversations.filter((item) => selectedBulkIds.has(item.id)),
    [conversations, selectedBulkIds],
  );
  const allSelectedPinned = selectedBulkList.length > 0
    && selectedBulkList.every((item) => pinnedIds.has(item.id));
  const eligibleTitleTargets = useMemo(
    () => selectedBulkList.filter((item) => !item.active && item.subtitleCount > 0 && !item.hasCustomTitle),
    [selectedBulkList],
  );

  const runBulkGenerateTitles = async () => {
    if (bulkBusy || eligibleTitleTargets.length === 0) return;
    if (!titleConfigured) {
      onOpenTitleSettings();
      return;
    }
    setBulkBusy(true);
    try {
      for (const item of eligibleTitleTargets) {
        await onGenerateTitle(item.id, Boolean(item.summaryTitle));
      }
      exitSelectMode();
    } finally {
      setBulkBusy(false);
    }
  };

  const runBulkPin = async () => {
    if (bulkBusy || selectedBulkList.length === 0) return;
    const nextPinned = !allSelectedPinned;
    setBulkBusy(true);
    try {
      for (const item of selectedBulkList) {
        await handleTogglePin(item.id, nextPinned);
      }
      exitSelectMode();
    } finally {
      setBulkBusy(false);
    }
  };

  const confirmBulkDelete = async () => {
    if (!pendingBulkDelete || deleting) return;
    setDeleting(true);
    try {
      for (const id of pendingBulkDelete) {
        await onDelete(id);
      }
      setPendingBulkDelete(null);
      exitSelectMode();
    } finally {
      setDeleting(false);
    }
  };

  const handleRowPointerEnter = (conversationId: string, element: HTMLDivElement) => {
    if (!open || selectMode || editingId !== null || actionsId !== null || resize.resizing || pendingDelete !== null) {
      return;
    }
    cancelHoverClose();
    if (hoverTimerRef.current !== null) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
    const domRect = element.getBoundingClientRect();
    const rect: HoverAnchorRect = {
      top: domRect.top,
      right: domRect.right,
      bottom: domRect.bottom,
      left: domRect.left,
    };
    hoverTimerRef.current = window.setTimeout(() => {
      hoverTimerRef.current = null;
      setHoverPreview({ conversationId, rect });
    }, HOVER_OPEN_DELAY_MS);
  };

  const menuConversation = conversations.find((conversation) => conversation.id === actionsId);
  const actionsPresence = useAnimatedPresence(
    menuConversation && actionsPopoverPosition
      ? { conversation: menuConversation, position: actionsPopoverPosition, choosingIcon }
      : null,
    120,
  );

  const confirmDelete = async () => {
    if (!pendingDelete || deleting) return;
    setDeleting(true);
    try {
      await onDelete(pendingDelete.id);
    } finally {
      setDeleting(false);
      setPendingDelete(null);
    }
  };

  const activeHoverVisible =
    open
    && !selectMode
    && hoverPreview !== null
    && editingId === null
    && actionsId === null
    && !resize.resizing
    && pendingDelete === null;

  const menuSegmentsStatus = actionsPresence.value
    ? segmentsStatusById[actionsPresence.value.conversation.id]
    : undefined;
  const menuSegmentsRegenerateVisible =
    menuSegmentsStatus === "ready" || menuSegmentsStatus === "failed";
  const menuSegmentsGenerating =
    menuSegmentsStatus === "pending" || menuSegmentsStatus === "running";

  return (
    <aside
      className={[
        "conversation-sidebar",
        open ? "" : "conversation-sidebar-collapsed",
        resize.resizing ? "conversation-sidebar-resizing" : "",
        selectMode ? "conversation-sidebar-selecting" : "",
      ].filter(Boolean).join(" ")}
      aria-label={t("conversations.sidebar")}
    >
      {!open ? (
        <ModCollapsedSidebar
          page={page}
          learningAvailable={learningAvailable}
          glossaryAvailable={glossaryAvailable}
          updateAvailable={updateAvailable}
          autoNewConversation={autoNewConversation}
          conversations={conversations}
          activeId={activeId}
          selectedId={selectedId}
          pinnedIds={pinnedIds}
          onToggle={handleToggle}
          onNew={handleNew}
          onSelect={selectConversation}
          onSearch={onOpenGlobalSearch}
          onPageChange={navigateTo}
          onPageIntent={onPageIntent}
        />
      ) : (
        <>
          <div
            className="conversation-sidebar-resize-handle"
            role="separator"
            aria-label={t("conversations.sidebar")}
            aria-orientation="vertical"
            aria-valuemin={MIN_CONVERSATION_SIDEBAR_WIDTH}
            aria-valuemax={MAX_CONVERSATION_SIDEBAR_WIDTH}
            aria-valuenow={width}
            aria-valuetext={`${width}px`}
            tabIndex={0}
            onPointerDown={resize.start}
            onPointerMove={resize.resize}
            onPointerUp={resize.stop}
            onPointerCancel={resize.stop}
            onLostPointerCapture={resize.finish}
            onDoubleClick={() =>
              onWidthChange(normalizeConversationSidebarWidth(DEFAULT_CONVERSATION_SIDEBAR_WIDTH))
            }
            onKeyDown={resize.resizeWithKeyboard}
          />
          <div className="conversation-sidebar-header">
            <span className="conversation-sidebar-brand">VRCS</span>
            <div className="conversation-sidebar-header-actions">
              {autoNewConversation === true && (
                <button
                  className="sidebar-icon-button sidebar-new-compact"
                  type="button"
                  aria-label={t("conversations.startNew")}
                  data-tooltip={t("conversations.startNew")}
                  onClick={handleNew}
                >
                  <Plus size={18} />
                </button>
              )}
              <button
                className="sidebar-icon-button sidebar-search-trigger"
                type="button"
                aria-label={t("globalSearch.openTooltip")}
                data-tooltip={t("globalSearch.openTooltip")}
                onClick={onOpenGlobalSearch}
              >
                <Search size={18} />
              </button>
              <button
                className="sidebar-icon-button sidebar-collapse-trigger"
                type="button"
                aria-label={t("conversations.collapseSidebar")}
                data-tooltip={t("conversations.collapseSidebar")}
                aria-expanded="true"
                onClick={handleToggle}
              >
                <PanelLeftClose size={18} />
              </button>
            </div>
          </div>

          {autoNewConversation === false && (
            <button className="new-conversation-button" type="button" onClick={handleNew}>
              <MessageSquarePlus size={17} />
              <span>{t("conversations.startNew")}</span>
            </button>
          )}

          <nav className="mod-sidebar-nav" aria-label={t("navigation.main")}>
            {learningAvailable && (
              <button
                type="button"
                className={`mod-sidebar-nav-item ${page === "learning" ? "active" : ""}`}
                aria-current={page === "learning" ? "page" : undefined}
                onFocus={() => onPageIntent?.("learning")}
                onPointerDown={() => onPageIntent?.("learning")}
                onPointerEnter={() => onPageIntent?.("learning")}
                onClick={() => navigateTo("learning")}
              >
                <GraduationCap size={17} aria-hidden="true" />
                <span>{t("navigation.learning")}</span>
              </button>
            )}
            <button
              type="button"
              className={`mod-sidebar-nav-item ${page === "speakers" ? "active" : ""}`}
              aria-current={page === "speakers" ? "page" : undefined}
              onFocus={() => onPageIntent?.("speakers")}
              onPointerDown={() => onPageIntent?.("speakers")}
              onPointerEnter={() => onPageIntent?.("speakers")}
              onClick={() => navigateTo("speakers")}
            >
              <Mic size={17} aria-hidden="true" />
              <span>{t("navigation.speakersShort")}</span>
            </button>
            {glossaryAvailable && (
              <button
                type="button"
                className={`mod-sidebar-nav-item ${page === "glossary" ? "active" : ""}`}
                aria-current={page === "glossary" ? "page" : undefined}
                onFocus={() => onPageIntent?.("glossary")}
                onPointerDown={() => onPageIntent?.("glossary")}
                onPointerEnter={() => onPageIntent?.("glossary")}
                onClick={() => navigateTo("glossary")}
              >
                <BookOpenText size={17} aria-hidden="true" />
                <span>{t("navigation.glossary")}</span>
              </button>
            )}
          </nav>

          <div className="mod-sidebar-section-divider" aria-hidden="true" />

          <div
            id="mod-sidebar-history-list"
            className="conversation-sidebar-list"
            onScroll={() => {
              closeActions();
              clearHover();
            }}
          >
            {timeGroups.length > 0 ? timeGroups.map((group, groupIndex) => {
              const collapsed = collapsedGroups.has(group.key);
              const groupHeadingId = `conversation-group-${group.key}`;
              const groupListId = `conversation-group-items-${group.key}`;
              const groupSelectedCount = group.items.filter((item) => selectedBulkIds.has(item.id)).length;
              const groupAllSelected = group.items.length > 0 && groupSelectedCount === group.items.length;
              const groupIndeterminate = groupSelectedCount > 0 && !groupAllSelected;
              return (
                <section
                  key={group.key}
                  className={`conversation-group ${collapsed ? "is-collapsed" : ""}`}
                  aria-labelledby={groupHeadingId}
                >
                  <div className="mod-conversation-group-header-row">
                    {selectMode && (
                      <GroupSelectCheckbox
                        checked={groupAllSelected}
                        indeterminate={groupIndeterminate}
                        label={t("modConversations.multiSelect.selectGroup", {
                          group: t(`conversations.timeGroups.${group.key}`),
                        })}
                        onChange={() => toggleGroupBulk(group.items)}
                      />
                    )}
                    <h2 id={groupHeadingId} className="mod-conversation-group-heading">
                      <button
                        type="button"
                        className="mod-conversation-group-toggle"
                        aria-expanded={!collapsed}
                        aria-controls={groupListId}
                        onClick={() => toggleGroup(group.key)}
                      >
                        <ChevronDown
                          size={13}
                          className={`mod-conversation-group-chevron ${collapsed ? "collapsed" : ""}`}
                          aria-hidden="true"
                        />
                        {group.key === "pinned" && <Pin size={11} aria-hidden="true" />}
                        <span>{t(`conversations.timeGroups.${group.key}`)}</span>
                      </button>
                    </h2>
                    {groupIndex === 0 && (
                      <button
                        type="button"
                        className={`mod-sidebar-multiselect-trigger${selectMode ? " active" : ""}`}
                        aria-pressed={selectMode}
                        aria-label={t(selectMode ? "modConversations.multiSelect.exit" : "modConversations.multiSelect.enter")}
                        data-tooltip={t(selectMode ? "modConversations.multiSelect.exit" : "modConversations.multiSelect.enter")}
                        onClick={() => {
                          closeActions();
                          clearHover();
                          if (selectMode) exitSelectMode();
                          else setSelectMode(true);
                        }}
                      >
                        <CheckSquare size={14} aria-hidden="true" />
                      </button>
                    )}
                  </div>
                  {!collapsed && (
                    <div id={groupListId} className="mod-conversation-group-items">
                      {group.items.map((conversation) => {
                        const checked = selectedBulkIds.has(conversation.id);
                        return (
                          <div
                            key={conversation.id}
                            className={`mod-conversation-row-wrap${selectMode ? " is-selecting" : ""}${checked ? " is-checked" : ""}`}
                            onPointerEnter={(event) => handleRowPointerEnter(conversation.id, event.currentTarget)}
                            onPointerLeave={scheduleCloseHover}
                          >
                            {selectMode && (
                              <input
                                type="checkbox"
                                className="mod-sidebar-checkbox mod-row-checkbox"
                                checked={checked}
                                aria-label={conversation.title}
                                onChange={() => toggleBulkId(conversation.id)}
                              />
                            )}
                            <ConversationRow
                              conversation={conversation}
                              active={conversation.id === activeId}
                              selected={!selectMode && page === "live" && selectedId === conversation.id}
                              editing={!selectMode && editingId === conversation.id}
                              editDraft={editDraft}
                              actionsOpen={!selectMode && actionsId === conversation.id}
                              onDraftChange={setEditDraft}
                              onCommitRename={() => {
                                onRename(conversation.id, editDraft);
                                setEditingId(null);
                              }}
                              onCancelRename={() => setEditingId(null)}
                              onSelect={(id) => {
                                if (selectMode) toggleBulkId(id);
                                else selectConversation(id);
                              }}
                              onOpenActions={openActions}
                            />
                          </div>
                        );
                      })}
                    </div>
                  )}
                </section>
              );
            }) : (
              <div className="conversation-list-empty">
                <MessageSquare size={15} aria-hidden="true" />
                <span>{t("conversations.empty")}</span>
              </div>
            )}
          </div>

          {selectMode ? (
            <div className="mod-sidebar-footer mod-sidebar-bulk-bar" role="region" aria-label={t("modConversations.multiSelect.enter")}>
              <div className="mod-sidebar-bulk-row">
                <button
                  type="button"
                  className="secondary-button mod-sidebar-bulk-btn"
                  disabled={bulkBusy || eligibleTitleTargets.length === 0}
                  onClick={() => void runBulkGenerateTitles()}
                >
                  <Sparkles size={13} aria-hidden="true" />
                  <span>{t("modConversations.multiSelect.generateTitles")}</span>
                </button>
                <button
                  type="button"
                  className="secondary-button mod-sidebar-bulk-exit"
                  aria-label={t("modConversations.multiSelect.exit")}
                  onClick={exitSelectMode}
                >
                  <X size={14} aria-hidden="true" />
                </button>
              </div>
              <div className="mod-sidebar-bulk-row">
                <button
                  type="button"
                  className="secondary-button mod-sidebar-bulk-btn"
                  disabled={bulkBusy || selectedBulkList.length === 0}
                  onClick={() => void runBulkPin()}
                >
                  {allSelectedPinned ? <PinOff size={13} aria-hidden="true" /> : <Pin size={13} aria-hidden="true" />}
                  <span>
                    {t(allSelectedPinned ? "modConversations.pin.unpin" : "modConversations.pin.pin")}
                  </span>
                </button>
                <button
                  type="button"
                  className="secondary-button mod-sidebar-bulk-btn mod-sidebar-bulk-delete"
                  disabled={bulkBusy || selectedBulkList.length === 0}
                  onClick={() => setPendingBulkDelete(selectedBulkList.map((item) => item.id))}
                >
                  <Trash2 size={13} aria-hidden="true" />
                  <span>
                    {selectedBulkList.length > 0
                      ? `${t("conversations.delete")} (${selectedBulkList.length})`
                      : t("conversations.delete")}
                  </span>
                </button>
              </div>
            </div>
          ) : (
            <div className="mod-sidebar-footer">
              <button
                type="button"
                className={`mod-sidebar-nav-item mod-sidebar-settings-button ${page === "settings" ? "active" : ""}`}
                aria-current={page === "settings" ? "page" : undefined}
                onFocus={() => onPageIntent?.("settings")}
                onPointerDown={() => onPageIntent?.("settings")}
                onPointerEnter={() => onPageIntent?.("settings")}
                onClick={() => navigateTo("settings")}
              >
                <SlidersHorizontal size={17} aria-hidden="true" />
                <span>{t("navigation.settings")}</span>
                {updateAvailable && <span className="mod-sidebar-update-dot" aria-hidden="true" />}
              </button>
            </div>
          )}

          {activeHoverVisible && hoverPreview && (
            <ModConversationHoverCard
              conversationId={hoverPreview.conversationId}
              meta={metaById[hoverPreview.conversationId]}
              anchorRect={hoverPreview.rect}
              onPointerEnter={cancelHoverClose}
              onPointerLeave={scheduleCloseHover}
            />
          )}
          {actionsPresence.mounted && actionsPresence.value && (
            <ConversationActionsPopover
              conversation={actionsPresence.value.conversation}
              position={actionsPresence.value.position}
              closing={actionsPresence.closing}
              choosingIcon={actionsPresence.value.choosingIcon}
              pinned={pinnedIds.has(actionsPresence.value.conversation.id)}
              onTogglePin={() => {
                const target = actionsPresence.value!.conversation;
                closeActions();
                void handleTogglePin(target.id, !pinnedIds.has(target.id));
              }}
              segmentsRegenerateVisible={menuSegmentsRegenerateVisible}
              segmentsGenerating={menuSegmentsGenerating}
              onRegenerateSegments={() => {
                const target = actionsPresence.value!.conversation;
                closeActions();
                void handleRegenerateSegments(target.id);
              }}
              onChooseIcon={(icon) => {
                onIconChange(actionsPresence.value!.conversation.id, icon);
                closeActions();
              }}
              onStartRename={() => startRename(actionsPresence.value!.conversation)}
              onShowIconPicker={() => setChoosingIcon(true)}
              onResetCustomization={() => {
                onResetCustomization(actionsPresence.value!.conversation.id);
                closeActions();
              }}
              titleConfigured={titleConfigured}
              onGenerateTitle={() => {
                void onGenerateTitle(
                  actionsPresence.value!.conversation.id,
                  Boolean(actionsPresence.value!.conversation.summaryTitle),
                );
                closeActions();
              }}
              onOpenTitleSettings={() => {
                closeActions();
                onOpenTitleSettings();
              }}
              onDelete={() => {
                const target = actionsPresence.value!.conversation;
                closeActions();
                setPendingDelete(target);
              }}
              onClose={closeActions}
            />
          )}
          <ConfirmDialog
            open={Boolean(pendingDelete)}
            title={t("conversations.delete")}
            message={t("conversations.deleteConfirm", { title: pendingDelete?.title ?? "" })}
            confirmLabel={t("conversations.delete")}
            busy={deleting}
            icon={<Trash2 size={16} />}
            returnFocusRef={actionsTriggerRef}
            onClose={() => setPendingDelete(null)}
            onConfirm={confirmDelete}
          />
          <ConfirmDialog
            open={Boolean(pendingBulkDelete && pendingBulkDelete.length > 0)}
            title={t("conversations.delete")}
            message={t("modConversations.multiSelect.deleteConfirm", {
              count: pendingBulkDelete?.length ?? 0,
            })}
            confirmLabel={t("conversations.delete")}
            busy={deleting}
            icon={<Trash2 size={16} />}
            onClose={() => setPendingBulkDelete(null)}
            onConfirm={confirmBulkDelete}
          />
        </>
      )}
    </aside>
  );
});
