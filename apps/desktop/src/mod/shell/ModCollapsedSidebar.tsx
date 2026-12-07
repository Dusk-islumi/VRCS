import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  BookOpenText,
  GraduationCap,
  History,
  Mic,
  PanelLeftOpen,
  Pin,
  Plus,
  Search,
  SlidersHorizontal,
} from "lucide-react";
import { useTranslation } from "react-i18next";

import { INTERFACE_LAYOUT_CHANGE_EVENT } from "../../app/interface-scale";
import type { Page } from "../../app/app-types";
import type { ConversationSummary } from "../../conversations/conversations";
import { ConversationIconView } from "../../conversations/ConversationSidebarItems";
import { conversationTime } from "../../app/app-utils";
import { groupConversationsByTime } from "../conversations/time-groups";

type SidebarTooltip = {
  top: number;
  left: number;
  maxWidth: number;
  title: string;
  detail?: string;
  current?: boolean;
  keyboard: boolean;
  visible: boolean;
};

type HistoryPopoverGeometry = {
  top: number;
  left: number;
  maxHeight: number;
};

const TOOLTIP_HOVER_DELAY_MS = 180;
const TOOLTIP_SWITCH_DELAY_MS = 70;
const TOOLTIP_EXIT_MS = 110;
const TOP_SAFE_MARGIN = 52;
const BOTTOM_SAFE_MARGIN = 16;
const SIDE_VIEWPORT_PADDING = 14;
const POPOVER_WIDTH = 284;

export function computeCollapsedHistoryGeometry(
  anchorRect: { top: number; right: number; bottom: number },
  viewportWidth: number,
  viewportHeight: number,
  naturalContentHeight?: number,
): HistoryPopoverGeometry {
  const usableHeight = Math.max(120, viewportHeight - TOP_SAFE_MARGIN - BOTTOM_SAFE_MARGIN);
  const maxHeight = Math.min(usableHeight, Math.max(120, Math.round(usableHeight * 0.85)));
  const effectiveHeight =
    naturalContentHeight !== undefined && naturalContentHeight > 0
      ? Math.min(maxHeight, naturalContentHeight)
      : maxHeight;
  const maxTop = Math.max(TOP_SAFE_MARGIN, viewportHeight - BOTTOM_SAFE_MARGIN - effectiveHeight);
  const preferredTop = Math.max(TOP_SAFE_MARGIN, anchorRect.top - 12);
  const top = Math.min(preferredTop, maxTop);
  const left = Math.min(
    Math.max(SIDE_VIEWPORT_PADDING, anchorRect.right + 10),
    Math.max(SIDE_VIEWPORT_PADDING, viewportWidth - POPOVER_WIDTH - SIDE_VIEWPORT_PADDING),
  );
  return {
    top: Math.round(top),
    left: Math.round(left),
    maxHeight: Math.round(maxHeight),
  };
}

export function ModCollapsedSidebar({
  page = "live",
  learningAvailable = false,
  glossaryAvailable = false,
  updateAvailable = false,
  autoNewConversation = null,
  conversations,
  activeId,
  selectedId,
  pinnedIds,
  onToggle,
  onNew,
  onSelect,
  onSearch,
  onPageChange,
  onPageIntent,
}: {
  page?: Page;
  learningAvailable?: boolean;
  glossaryAvailable?: boolean;
  updateAvailable?: boolean;
  autoNewConversation?: boolean | null;
  conversations: ConversationSummary[];
  activeId?: string;
  selectedId?: string;
  pinnedIds?: ReadonlySet<string>;
  onToggle: () => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  onSearch: () => void;
  onPageChange?: (page: Page) => void;
  onPageIntent?: (page: Page) => void;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? "en-US";
  const [tooltip, setTooltip] = useState<SidebarTooltip | null>(null);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [historyGeometry, setHistoryGeometry] = useState<HistoryPopoverGeometry>({
    top: 120,
    left: 68,
    maxHeight: 420,
  });
  const historyTriggerRef = useRef<HTMLButtonElement>(null);
  const historyPopoverRef = useRef<HTMLDivElement>(null);
  const tooltipTimerRef = useRef<number | null>(null);
  const tooltipHideTimerRef = useRef<number | null>(null);
  const tooltipFrameRef = useRef<number | null>(null);

  const groupedConversations = useMemo(
    () => groupConversationsByTime(conversations, activeId, undefined, pinnedIds),
    [activeId, conversations, pinnedIds],
  );

  const clearTooltipTimer = () => {
    if (tooltipTimerRef.current === null) return;
    window.clearTimeout(tooltipTimerRef.current);
    tooltipTimerRef.current = null;
  };

  const clearTooltipHideTimer = () => {
    if (tooltipHideTimerRef.current === null) return;
    window.clearTimeout(tooltipHideTimerRef.current);
    tooltipHideTimerRef.current = null;
  };

  const clearTooltipFrame = () => {
    if (tooltipFrameRef.current === null) return;
    window.cancelAnimationFrame(tooltipFrameRef.current);
    tooltipFrameRef.current = null;
  };

  const hideTooltip = () => {
    clearTooltipTimer();
    clearTooltipFrame();
    clearTooltipHideTimer();
    setTooltip((current) => (current ? { ...current, visible: false } : null));
    tooltipHideTimerRef.current = window.setTimeout(() => {
      setTooltip(null);
      tooltipHideTimerRef.current = null;
    }, TOOLTIP_EXIT_MS);
  };

  const showTooltip = (
    target: HTMLButtonElement,
    title: string,
    detail?: string,
    current = false,
    keyboard = false,
  ) => {
    if (historyOpen) return;
    clearTooltipTimer();
    clearTooltipHideTimer();
    clearTooltipFrame();
    const reveal = () => {
      const rect = target.getBoundingClientRect();
      const left = rect.right + 10;
      setTooltip({
        top: Math.max(
          30,
          Math.min(rect.top + rect.height / 2, window.innerHeight - 30),
        ),
        left,
        maxWidth: Math.max(140, Math.min(240, window.innerWidth - left - 12)),
        title,
        detail,
        current,
        keyboard,
        visible: keyboard,
      });
      if (!keyboard) {
        tooltipFrameRef.current = window.requestAnimationFrame(() => {
          setTooltip((currentTooltip) =>
            currentTooltip ? { ...currentTooltip, visible: true } : null,
          );
          tooltipFrameRef.current = null;
        });
      }
      tooltipTimerRef.current = null;
    };
    if (keyboard) reveal();
    else {
      tooltipTimerRef.current = window.setTimeout(
        reveal,
        tooltip ? TOOLTIP_SWITCH_DELAY_MS : TOOLTIP_HOVER_DELAY_MS,
      );
    }
  };

  const recalcHistoryGeometry = useCallback(() => {
    if (typeof window === "undefined") return;
    const trigger = historyTriggerRef.current;
    const rect = trigger?.getBoundingClientRect?.() ?? { top: 180, right: 56, bottom: 216 };
    const popover = historyPopoverRef.current;
    let naturalContentHeight: number | undefined;
    if (popover) {
      const headerEl = popover.querySelector<HTMLElement>(".mod-collapsed-history-header");
      const listEl = popover.querySelector<HTMLElement>(".mod-collapsed-history-list");
      if (listEl) {
        const headerHeight = headerEl?.getBoundingClientRect?.().height ?? 38;
        naturalContentHeight = headerHeight + listEl.scrollHeight + 4;
      }
    }
    setHistoryGeometry(
      computeCollapsedHistoryGeometry(
        rect,
        window.innerWidth || 1280,
        window.innerHeight || 800,
        naturalContentHeight,
      ),
    );
  }, []);

  useLayoutEffect(() => {
    if (!historyOpen) return;
    recalcHistoryGeometry();
  }, [historyOpen, recalcHistoryGeometry, conversations.length]);

  useEffect(() => {
    if (!historyOpen || typeof window === "undefined" || typeof document === "undefined") return;
    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (
        (historyPopoverRef.current && target && historyPopoverRef.current.contains(target))
        || (historyTriggerRef.current && target && historyTriggerRef.current.contains(target))
      ) {
        return;
      }
      setHistoryOpen(false);
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setHistoryOpen(false);
        historyTriggerRef.current?.focus();
      }
    };
    const handleResize = () => recalcHistoryGeometry();

    document.addEventListener("pointerdown", handlePointerDown, true);
    document.addEventListener("keydown", handleKeyDown);
    window.addEventListener("resize", handleResize);
    window.addEventListener(INTERFACE_LAYOUT_CHANGE_EVENT, handleResize);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown, true);
      document.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("resize", handleResize);
      window.removeEventListener(INTERFACE_LAYOUT_CHANGE_EVENT, handleResize);
    };
  }, [historyOpen, recalcHistoryGeometry]);

  useEffect(
    () => () => {
      clearTooltipTimer();
      clearTooltipHideTimer();
      clearTooltipFrame();
    },
    [],
  );

  const newButtonClass = autoNewConversation === false
    ? "sidebar-icon-button sidebar-new-icon"
    : "sidebar-icon-button sidebar-new-compact";

  return (
    <>
      <div className="conversation-sidebar-collapsed-content">
        <button
          className="sidebar-icon-button"
          type="button"
          aria-label={t("conversations.expandSidebar")}
          aria-expanded="false"
          onPointerEnter={(event) =>
            showTooltip(event.currentTarget, t("conversations.expandSidebar"))
          }
          onPointerLeave={hideTooltip}
          onFocus={(event) =>
            showTooltip(
              event.currentTarget,
              t("conversations.expandSidebar"),
              undefined,
              false,
              event.currentTarget.matches(":focus-visible"),
            )
          }
          onBlur={hideTooltip}
          onClick={() => {
            hideTooltip();
            setHistoryOpen(false);
            onToggle();
          }}
        >
          <PanelLeftOpen size={19} />
        </button>

        {autoNewConversation !== null && (
          <button
            className={newButtonClass}
            type="button"
            aria-label={t("conversations.startNew")}
            onPointerEnter={(event) =>
              showTooltip(event.currentTarget, t("conversations.startNew"))
            }
            onPointerLeave={hideTooltip}
            onFocus={(event) =>
              showTooltip(
                event.currentTarget,
                t("conversations.startNew"),
                undefined,
                false,
                event.currentTarget.matches(":focus-visible"),
              )
            }
            onBlur={hideTooltip}
            onClick={() => {
              hideTooltip();
              setHistoryOpen(false);
              onNew();
            }}
          >
            <Plus size={19} />
          </button>
        )}

        <button
          className="sidebar-icon-button sidebar-search-icon"
          type="button"
          aria-label={t("globalSearch.openTooltip")}
          onPointerEnter={(event) =>
            showTooltip(event.currentTarget, t("globalSearch.openTooltip"))
          }
          onPointerLeave={hideTooltip}
          onFocus={(event) =>
            showTooltip(
              event.currentTarget,
              t("globalSearch.openTooltip"),
              undefined,
              false,
              event.currentTarget.matches(":focus-visible"),
            )
          }
          onBlur={hideTooltip}
          onClick={() => {
            hideTooltip();
            setHistoryOpen(false);
            onSearch();
          }}
        >
          <Search size={18} />
        </button>

        <div className="sidebar-rail-divider" />

        <nav className="mod-collapsed-nav-group" aria-label={t("navigation.main")}>
          {learningAvailable && (
            <button
              className={`sidebar-icon-button mod-collapsed-nav-btn ${page === "learning" ? "active" : ""}`}
              type="button"
              aria-label={t("navigation.learning")}
              aria-current={page === "learning" ? "page" : undefined}
              onPointerEnter={(event) => {
                onPageIntent?.("learning");
                showTooltip(event.currentTarget, t("navigation.learning"));
              }}
              onPointerDown={() => onPageIntent?.("learning")}
              onPointerLeave={hideTooltip}
              onFocus={(event) => {
                onPageIntent?.("learning");
                showTooltip(
                  event.currentTarget,
                  t("navigation.learning"),
                  undefined,
                  false,
                  event.currentTarget.matches(":focus-visible"),
                );
              }}
              onBlur={hideTooltip}
              onClick={() => {
                hideTooltip();
                setHistoryOpen(false);
                onPageChange?.("learning");
              }}
            >
              <GraduationCap size={18} />
            </button>
          )}

          <button
            className={`sidebar-icon-button mod-collapsed-nav-btn ${page === "speakers" ? "active" : ""}`}
            type="button"
            aria-label={t("navigation.speakersShort")}
            aria-current={page === "speakers" ? "page" : undefined}
            onPointerEnter={(event) => {
              onPageIntent?.("speakers");
              showTooltip(event.currentTarget, t("navigation.speakersShort"));
            }}
            onPointerDown={() => onPageIntent?.("speakers")}
            onPointerLeave={hideTooltip}
            onFocus={(event) => {
              onPageIntent?.("speakers");
              showTooltip(
                event.currentTarget,
                t("navigation.speakersShort"),
                undefined,
                false,
                event.currentTarget.matches(":focus-visible"),
              );
            }}
            onBlur={hideTooltip}
            onClick={() => {
              hideTooltip();
              setHistoryOpen(false);
              onPageChange?.("speakers");
            }}
          >
            <Mic size={18} />
          </button>

          {glossaryAvailable && (
            <button
              className={`sidebar-icon-button mod-collapsed-nav-btn ${page === "glossary" ? "active" : ""}`}
              type="button"
              aria-label={t("navigation.glossary")}
              aria-current={page === "glossary" ? "page" : undefined}
              onPointerEnter={(event) => {
                onPageIntent?.("glossary");
                showTooltip(event.currentTarget, t("navigation.glossary"));
              }}
              onPointerDown={() => onPageIntent?.("glossary")}
              onPointerLeave={hideTooltip}
              onFocus={(event) => {
                onPageIntent?.("glossary");
                showTooltip(
                  event.currentTarget,
                  t("navigation.glossary"),
                  undefined,
                  false,
                  event.currentTarget.matches(":focus-visible"),
                );
              }}
              onBlur={hideTooltip}
              onClick={() => {
                hideTooltip();
                setHistoryOpen(false);
                onPageChange?.("glossary");
              }}
            >
              <BookOpenText size={18} />
            </button>
          )}
        </nav>

        <div className="sidebar-rail-divider" />

        <button
          ref={historyTriggerRef}
          className={`sidebar-icon-button mod-collapsed-nav-btn mod-collapsed-history-trigger ${historyOpen || page === "live" ? "active" : ""}`}
          type="button"
          aria-label={t("navigation.history")}
          aria-haspopup="dialog"
          aria-expanded={historyOpen}
          onPointerEnter={(event) =>
            showTooltip(event.currentTarget, t("navigation.history"))
          }
          onPointerLeave={hideTooltip}
          onFocus={(event) =>
            showTooltip(
              event.currentTarget,
              t("navigation.history"),
              undefined,
              false,
              event.currentTarget.matches(":focus-visible"),
            )
          }
          onBlur={hideTooltip}
          onClick={() => {
            hideTooltip();
            setHistoryOpen((open) => !open);
          }}
        >
          <History size={18} />
        </button>

        <div className="mod-collapsed-sidebar-footer">
          <button
            className={`sidebar-icon-button mod-collapsed-nav-btn mod-sidebar-settings-button ${page === "settings" ? "active" : ""}`}
            type="button"
            aria-label={t("navigation.settings")}
            aria-current={page === "settings" ? "page" : undefined}
            onPointerEnter={(event) => {
              onPageIntent?.("settings");
              showTooltip(event.currentTarget, t("navigation.settings"));
            }}
            onPointerDown={() => onPageIntent?.("settings")}
            onPointerLeave={hideTooltip}
            onFocus={(event) => {
              onPageIntent?.("settings");
              showTooltip(
                event.currentTarget,
                t("navigation.settings"),
                undefined,
                false,
                event.currentTarget.matches(":focus-visible"),
              );
            }}
            onBlur={hideTooltip}
            onClick={() => {
              hideTooltip();
              setHistoryOpen(false);
              onPageChange?.("settings");
            }}
          >
            <SlidersHorizontal size={18} />
            {updateAvailable && <span className="mod-sidebar-update-dot" aria-hidden="true" />}
          </button>
        </div>
      </div>

      {historyOpen &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={historyPopoverRef}
            className="mod-collapsed-history-popover"
            role="dialog"
            aria-label={t("navigation.history")}
            style={{
              top: `${historyGeometry.top}px`,
              left: `${historyGeometry.left}px`,
              maxHeight: `${historyGeometry.maxHeight}px`,
            }}
          >
            <div className="mod-collapsed-history-header">
              <strong>{t("navigation.history")}</strong>
              <span>{conversations.length}</span>
            </div>
            <div className="mod-collapsed-history-list">
              {groupedConversations.length > 0 ? (
                groupedConversations.map((group) => (
                  <section key={group.key} className="mod-collapsed-history-group">
                    <h3 className="mod-collapsed-history-group-title">
                      {group.key === "pinned" && <Pin size={11} aria-hidden="true" />}
                      <span>{t(`conversations.timeGroups.${group.key}`)}</span>
                    </h3>
                    <div className="mod-collapsed-history-items">
                      {group.items.map((conversation) => {
                        const isActive = conversation.id === activeId;
                        const isSelected = page === "live" && conversation.id === selectedId;
                        const time = conversationTime(
                          conversation.startedAt,
                          locale,
                          t("date.today"),
                          t("date.yesterday"),
                        );
                        return (
                          <button
                            key={conversation.id}
                            type="button"
                            className={`mod-collapsed-history-item${isSelected ? " selected" : ""}`}
                            aria-current={isSelected ? "true" : undefined}
                            onClick={() => {
                              setHistoryOpen(false);
                              onSelect(conversation.id);
                            }}
                          >
                            <span className="mod-collapsed-history-item-title">
                              <ConversationIconView icon={conversation.icon} size={15} />
                              <strong>{conversation.title}</strong>
                              {isActive && (
                                <i
                                  className="mod-collapsed-history-live-dot"
                                  aria-label={t("conversations.current")}
                                />
                              )}
                            </span>
                            <span className="mod-collapsed-history-item-meta">
                              <time>{time}</time>
                              <span>{t("conversations.subtitleCount", { count: conversation.subtitleCount })}</span>
                            </span>
                          </button>
                        );
                      })}
                    </div>
                  </section>
                ))
              ) : (
                <div className="mod-collapsed-history-empty">
                  {t("conversations.empty")}
                </div>
              )}
            </div>
          </div>,
          document.body,
        )}

      {tooltip &&
        !historyOpen &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            className={`sidebar-rail-tooltip ${tooltip.visible ? "visible" : ""} ${tooltip.keyboard ? "keyboard" : ""}`}
            role="tooltip"
            style={{
              top: tooltip.top,
              left: tooltip.left,
              maxWidth: tooltip.maxWidth,
            }}
          >
            <span className="sidebar-rail-tooltip-title">
              {tooltip.current && <i aria-hidden="true" />}
              <strong>{tooltip.title}</strong>
            </span>
            {tooltip.detail && (
              <span className="sidebar-rail-tooltip-detail">{tooltip.detail}</span>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
