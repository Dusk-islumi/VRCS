import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { LoaderCircle, Sparkles, Users } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { ModConversationMetaItem } from "./api";

export interface HoverAnchorRect {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface HoverCardPosition {
  top: number;
  left: number;
}

const HOVER_CARD_WIDTH = 300;
const HOVER_CARD_ESTIMATED_HEIGHT = 188;
const HOVER_CARD_MAX_HEIGHT = 320;
const VIEWPORT_MARGIN = 12;
const HORIZONTAL_GAP = 10;

export function computeHoverCardPosition(
  anchorRect: HoverAnchorRect,
  viewportWidth: number,
  viewportHeight: number,
  cardHeight = HOVER_CARD_ESTIMATED_HEIGHT,
): HoverCardPosition {
  const effectiveHeight = Math.min(
    Math.max(cardHeight, 48),
    Math.min(HOVER_CARD_MAX_HEIGHT, Math.max(48, viewportHeight - VIEWPORT_MARGIN * 2)),
  );
  let left = anchorRect.right + HORIZONTAL_GAP;
  if (left + HOVER_CARD_WIDTH + VIEWPORT_MARGIN > viewportWidth) {
    const flippedLeft = anchorRect.left - HOVER_CARD_WIDTH - HORIZONTAL_GAP;
    left = flippedLeft >= VIEWPORT_MARGIN
      ? flippedLeft
      : Math.max(VIEWPORT_MARGIN, viewportWidth - HOVER_CARD_WIDTH - VIEWPORT_MARGIN);
  }
  const preferredTop = anchorRect.top - 4;
  const maxTop = Math.max(
    VIEWPORT_MARGIN,
    viewportHeight - effectiveHeight - VIEWPORT_MARGIN,
  );
  const top = Math.max(VIEWPORT_MARGIN, Math.min(preferredTop, maxTop));
  return { top: Math.round(top), left: Math.round(left) };
}

export function ModConversationHoverCardContent({
  conversationId,
  meta,
  anchorRect,
  position: initialPosition,
  onPointerEnter,
  onPointerLeave,
}: {
  conversationId: string;
  meta: ModConversationMetaItem | null | undefined;
  anchorRect?: HoverAnchorRect;
  position: HoverCardPosition;
  onPointerEnter?: () => void;
  onPointerLeave?: () => void;
}) {
  const { t } = useTranslation();
  const cardRef = useRef<HTMLDivElement>(null);
  const [measuredPosition, setMeasuredPosition] = useState<HoverCardPosition>(initialPosition);

  useLayoutEffect(() => {
    setMeasuredPosition(initialPosition);
    if (!anchorRect || !cardRef.current || typeof window === "undefined") return;
    const rect = cardRef.current.getBoundingClientRect();
    if (!rect || rect.height <= 0) return;
    const clamped = computeHoverCardPosition(
      anchorRect,
      window.innerWidth || 1280,
      window.innerHeight || 800,
      rect.height,
    );
    setMeasuredPosition((prev) =>
      prev.top === clamped.top && prev.left === clamped.left ? prev : clamped,
    );
  }, [anchorRect, initialPosition, meta?.summary_text, meta?.speakers?.length, meta?.summary_status]);

  const summaryText = meta?.summary_text?.trim() || "";
  const summaryGenerating =
    meta?.summary_status === "pending" || meta?.summary_status === "running";
  const speakers = meta?.speakers ?? [];

  return (
    <div
      ref={cardRef}
      className="mod-conversation-hover-card"
      role="tooltip"
      data-mod-hover-card={conversationId}
      style={{ top: `${measuredPosition.top}px`, left: `${measuredPosition.left}px` }}
      onPointerEnter={onPointerEnter}
      onPointerLeave={onPointerLeave}
    >
      <div className="mod-hover-section">
        <div className="mod-hover-heading">
          <Sparkles size={13} aria-hidden="true" />
          <span>{t("modConversations.hover.summaryLabel")}</span>
        </div>
        {summaryGenerating ? (
          <p className="mod-hover-summary muted">
            <LoaderCircle className="spinning" size={12} aria-hidden="true" />
            <span>{t("modConversations.summary.generating")}</span>
          </p>
        ) : summaryText ? (
          <p className="mod-hover-summary">{summaryText}</p>
        ) : (
          <p className="mod-hover-summary muted">{t("modConversations.hover.noSummary")}</p>
        )}
      </div>

      <div className="mod-hover-section">
        <div className="mod-hover-heading">
          <Users size={13} aria-hidden="true" />
          <span>{t("modConversations.hover.speakersLabel")}</span>
        </div>
        {speakers.length > 0 ? (
          <ul className="mod-hover-speakers">
            {speakers.map((speakerName) => (
              <li key={speakerName} className="mod-hover-speaker-chip">
                {speakerName}
              </li>
            ))}
          </ul>
        ) : (
          <p className="mod-hover-empty">{t("modConversations.hover.noSpeakers")}</p>
        )}
      </div>
    </div>
  );
}

export function ModConversationHoverCard({
  conversationId,
  meta,
  anchorRect,
  onPointerEnter,
  onPointerLeave,
}: {
  conversationId: string;
  meta: ModConversationMetaItem | null | undefined;
  anchorRect: HoverAnchorRect;
  onPointerEnter?: () => void;
  onPointerLeave?: () => void;
}) {
  if (typeof document === "undefined") return null;
  const position = computeHoverCardPosition(
    anchorRect,
    window.innerWidth || 1280,
    window.innerHeight || 800,
  );
  return createPortal(
    <ModConversationHoverCardContent
      conversationId={conversationId}
      meta={meta}
      anchorRect={anchorRect}
      position={position}
      onPointerEnter={onPointerEnter}
      onPointerLeave={onPointerLeave}
    />,
    document.body,
  );
}
