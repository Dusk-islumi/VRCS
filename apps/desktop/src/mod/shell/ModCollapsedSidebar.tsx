import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  BookOpenText,
  GraduationCap,
  Mic,
  PanelLeftOpen,
  Plus,
  Search,
  SlidersHorizontal,
} from "lucide-react";
import { useTranslation } from "react-i18next";

import type { Page } from "../../app/app-types";
import type { ConversationSummary } from "../../conversations/conversations";
import { RailConversationButton } from "../../conversations/ConversationSidebarItems";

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

const TOOLTIP_HOVER_DELAY_MS = 180;
const TOOLTIP_SWITCH_DELAY_MS = 70;
const TOOLTIP_EXIT_MS = 110;

export function ModCollapsedSidebar({
  page = "live",
  learningAvailable = false,
  glossaryAvailable = false,
  updateAvailable = false,
  autoNewConversation = null,
  conversations,
  activeId,
  selectedId,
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
  const tooltipTimerRef = useRef<number | null>(null);
  const tooltipHideTimerRef = useRef<number | null>(null);
  const tooltipFrameRef = useRef<number | null>(null);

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
                onPageChange?.("glossary");
              }}
            >
              <BookOpenText size={18} />
            </button>
          )}
        </nav>

        <div className="sidebar-rail-divider" />

        <div
          className="sidebar-conversation-rail"
          aria-label={t("conversations.recent")}
          onScroll={hideTooltip}
        >
          {conversations.map((conversation) => (
            <RailConversationButton
              key={conversation.id}
              conversation={conversation}
              active={conversation.id === activeId}
              selected={page === "live" && conversation.id === selectedId}
              locale={locale}
              onSelect={(id) => {
                hideTooltip();
                onSelect(id);
              }}
              onShowTooltip={showTooltip}
              onHideTooltip={hideTooltip}
            />
          ))}
        </div>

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
              onPageChange?.("settings");
            }}
          >
            <SlidersHorizontal size={18} />
            {updateAvailable && <span className="mod-sidebar-update-dot" aria-hidden="true" />}
          </button>
        </div>
      </div>

      {tooltip &&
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
