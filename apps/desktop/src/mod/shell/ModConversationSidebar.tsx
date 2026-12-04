import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  BookOpenText,
  ChevronDown,
  Folder,
  FolderOpen,
  GraduationCap,
  MessageSquare,
  MessageSquarePlus,
  Mic,
  PanelLeftClose,
  Plus,
  Search,
  SlidersHorizontal,
  Trash2,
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
} from "../conversations/api";
import {
  ModConversationHoverCard,
  type HoverAnchorRect,
} from "../conversations/ModConversationHoverCard";
import {
  getCachedModSettings,
  loadModSettings,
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
  const timeGroups = useMemo(
    () => groupConversationsByTime(conversations, activeId),
    [activeId, conversations],
  );
  const [historyExpanded, setHistoryExpanded] = useState(true);
  const [collapsedGroups, setCollapsedGroups] = useState<Set<ConversationTimeBucketKey>>(
    () => new Set(),
  );
  const [autoNewConversation, setAutoNewConversation] = useState<boolean | null>(
    () => getCachedModSettings()?.auto_new_conversation ?? null,
  );
  const [metaById, setMetaById] = useState<Record<string, ModConversationMetaItem>>({});
  const [hoverPreview, setHoverPreview] = useState<HoverPreviewState | null>(null);
  const hoverTimerRef = useRef<number | null>(null);
  const hoverCloseTimerRef = useRef<number | null>(null);
  const lastMetaFetchAtRef = useRef(0);
  const metaThrottleTimerRef = useRef<number | null>(null);

  const [actionsId, setActionsId] = useState<string | null>(null);
  const [actionsPopoverPosition, setActionsPopoverPosition] = useState<ConversationActionsPosition | null>(null);
  const [choosingIcon, setChoosingIcon] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState("");
  const [pendingDelete, setPendingDelete] = useState<ConversationSummary | null>(null);
  const [deleting, setDeleting] = useState(false);
  const actionsTriggerRef = useRef<HTMLButtonElement>(null);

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
    if (!open) return;
    refreshMeta();
  }, [open, catalogSignature, refreshMeta]);

  useEffect(() => {
    return subscribeConversationSummaryUpdate(({ conversationId, summary }) => {
      if (summary) {
        setMetaById((prev) => {
          const existing = prev[conversationId];
          return {
            ...prev,
            [conversationId]: {
              vrchat_world_name: existing?.vrchat_world_name ?? null,
              vrchat_room_type: existing?.vrchat_room_type ?? null,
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
    if (!open || editingId !== null || actionsId !== null || resize.resizing || pendingDelete !== null) {
      clearHover();
    }
  }, [actionsId, clearHover, editingId, open, pendingDelete, resize.resizing]);

  const handleToggle = () => {
    if (resize.resizing) resize.finish();
    closeActions();
    clearHover();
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
    clearHover();
    actionsTriggerRef.current = target;
    setActionsPopoverPosition(conversationActionsPosition(clientX, clientY));
    setChoosingIcon(false);
    setActionsId(conversation.id);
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

  const handleRowPointerEnter = (conversationId: string, element: HTMLDivElement) => {
    if (!open || editingId !== null || actionsId !== null || resize.resizing || pendingDelete !== null) {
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
    && hoverPreview !== null
    && editingId === null
    && actionsId === null
    && !resize.resizing
    && pendingDelete === null;

  return (
    <aside
      className={[
        "conversation-sidebar",
        open ? "" : "conversation-sidebar-collapsed",
        resize.resizing ? "conversation-sidebar-resizing" : "",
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
            <button
              type="button"
              className="mod-sidebar-nav-item mod-sidebar-history-toggle"
              aria-expanded={historyExpanded}
              aria-controls="mod-sidebar-history-list"
              onClick={() => {
                closeActions();
                clearHover();
                setHistoryExpanded((v) => !v);
              }}
            >
              <span className="mod-sidebar-nav-item-main">
                {historyExpanded ? (
                  <FolderOpen size={17} aria-hidden="true" />
                ) : (
                  <Folder size={17} aria-hidden="true" />
                )}
                <span>{t("navigation.history")}</span>
              </span>
              <ChevronDown
                size={14}
                className={`mod-sidebar-history-chevron ${historyExpanded ? "" : "collapsed"}`}
                aria-hidden="true"
              />
            </button>
          </nav>

          <div
            id="mod-sidebar-history-list"
            className="conversation-sidebar-list"
            onScroll={() => {
              closeActions();
              clearHover();
            }}
          >
            {historyExpanded && (
              timeGroups.length > 0 ? timeGroups.map((group) => {
                const collapsed = collapsedGroups.has(group.key);
                const groupHeadingId = `conversation-group-${group.key}`;
                const groupListId = `conversation-group-items-${group.key}`;
                return (
                  <section
                    key={group.key}
                    className={`conversation-group ${collapsed ? "is-collapsed" : ""}`}
                    aria-labelledby={groupHeadingId}
                  >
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
                        <span>{t(`conversations.timeGroups.${group.key}`)}</span>
                      </button>
                    </h2>
                    {!collapsed && (
                      <div id={groupListId} className="mod-conversation-group-items">
                        {group.items.map((conversation) => (
                          <div
                            key={conversation.id}
                            className="mod-conversation-row-wrap"
                            onPointerEnter={(event) => handleRowPointerEnter(conversation.id, event.currentTarget)}
                            onPointerLeave={scheduleCloseHover}
                          >
                            <ConversationRow
                              conversation={conversation}
                              active={conversation.id === activeId}
                              selected={page === "live" && selectedId === conversation.id}
                              editing={editingId === conversation.id}
                              editDraft={editDraft}
                              actionsOpen={actionsId === conversation.id}
                              onDraftChange={setEditDraft}
                              onCommitRename={() => {
                                onRename(conversation.id, editDraft);
                                setEditingId(null);
                              }}
                              onCancelRename={() => setEditingId(null)}
                              onSelect={selectConversation}
                              onOpenActions={openActions}
                            />
                          </div>
                        ))}
                      </div>
                    )}
                  </section>
                );
              }) : (
                <div className="conversation-list-empty">
                  <MessageSquare size={15} aria-hidden="true" />
                  <span>{t("conversations.empty")}</span>
                </div>
              )
            )}
          </div>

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
                void onGenerateTitle(actionsPresence.value!.conversation.id, Boolean(actionsPresence.value!.conversation.summaryTitle));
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
        </>
      )}
    </aside>
  );
});
