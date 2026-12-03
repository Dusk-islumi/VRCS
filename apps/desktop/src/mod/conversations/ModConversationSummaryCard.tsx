import { memo, useCallback, useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  ChevronDown,
  LoaderCircle,
  RefreshCw,
  Settings,
  Sparkles,
} from "lucide-react";
import { useTranslation } from "react-i18next";

import { ApiError } from "../../core-client/api-error";
import {
  modConversationsApi,
  type ModConversationSummaryResponse,
} from "./api";
import {
  publishConversationSummaryUpdate,
  subscribeModSettings,
} from "./mod-settings-store";

const POLL_INTERVAL_MS = 1800;
const MAX_POLL_ATTEMPTS = 40;

export function summaryErrorMessageKey(code: string | null | undefined): string {
  switch (code) {
    case "mod.summary_empty":
      return "modConversations.summary.errors.empty";
    case "mod.summary_not_configured":
      return "modConversations.summary.errors.notConfigured";
    case "mod.summary_busy":
      return "modConversations.summary.errors.busy";
    case "mod.summary_interrupted":
      return "modConversations.summary.errors.interrupted";
    case "mod.summary_timeout":
      return "modConversations.summary.errors.timeout";
    case "mod.summary_service_failed":
      return "modConversations.summary.errors.serviceFailed";
    case "mod.summary_invalid_output":
      return "modConversations.summary.errors.invalidOutput";
    default:
      return "modConversations.summary.errors.failed";
  }
}

export interface ModConversationSummaryCardProps {
  conversationId: string;
  subtitleCount: number;
  onOpenTitleSettings: () => void;
  /** Optional initial summary data (used for deterministic testing). */
  initialSummary?: ModConversationSummaryResponse | null;
  /** Optional initial collapsed state (defaults to false). */
  initialCollapsed?: boolean;
}

export const ModConversationSummaryCard = memo(function ModConversationSummaryCard({
  conversationId,
  subtitleCount,
  onOpenTitleSettings,
  initialSummary = null,
  initialCollapsed = false,
}: ModConversationSummaryCardProps) {
  const { t } = useTranslation();
  const [summary, setSummary] = useState<ModConversationSummaryResponse | null>(initialSummary);
  const [collapsed, setCollapsed] = useState(initialCollapsed);
  const [submitting, setSubmitting] = useState(false);
  const [actionErrorCode, setActionErrorCode] = useState<string | null>(null);
  const pollTimerRef = useRef<number | null>(null);
  const pollAttemptsRef = useRef(0);
  const pollGenerationRef = useRef(0);
  const activeConversationRef = useRef(conversationId);
  activeConversationRef.current = conversationId;

  const stopPolling = useCallback(() => {
    pollGenerationRef.current += 1;
    if (pollTimerRef.current !== null) {
      window.clearTimeout(pollTimerRef.current);
      pollTimerRef.current = null;
    }
    pollAttemptsRef.current = 0;
  }, []);

  const fetchSummary = useCallback(async (
    targetId: string,
    expectedGeneration?: number,
  ): Promise<ModConversationSummaryResponse | null> => {
    try {
      const data = await modConversationsApi.getSummary(targetId);
      if (
        activeConversationRef.current !== targetId
        || (expectedGeneration !== undefined && pollGenerationRef.current !== expectedGeneration)
      ) {
        return null;
      }
      setSummary(data);
      if (data.summary_status === "ready" || data.summary_status === "failed") {
        publishConversationSummaryUpdate({ conversationId: targetId, summary: data });
      }
      return data;
    } catch {
      return null;
    }
  }, []);

  const schedulePoll = useCallback((targetId: string) => {
    stopPolling();
    const generation = pollGenerationRef.current;
    const tick = async () => {
      if (
        activeConversationRef.current !== targetId
        || pollGenerationRef.current !== generation
      ) {
        return;
      }
      if (pollAttemptsRef.current >= MAX_POLL_ATTEMPTS) {
        stopPolling();
        return;
      }
      pollAttemptsRef.current += 1;
      const latest = await fetchSummary(targetId, generation);
      if (
        activeConversationRef.current !== targetId
        || pollGenerationRef.current !== generation
      ) {
        return;
      }
      if (
        latest
        && (latest.summary_status === "pending" || latest.summary_status === "running")
      ) {
        pollTimerRef.current = window.setTimeout(() => {
          void tick();
        }, POLL_INTERVAL_MS);
      } else {
        stopPolling();
      }
    };
    pollTimerRef.current = window.setTimeout(() => {
      void tick();
    }, POLL_INTERVAL_MS);
  }, [fetchSummary, stopPolling]);

  useEffect(() => {
    stopPolling();
    const generation = pollGenerationRef.current;
    setSummary((prev) => (prev?.conversation_id === conversationId ? prev : null));
    setActionErrorCode(null);
    setSubmitting(false);
    let cancelled = false;
    void fetchSummary(conversationId, generation).then((data) => {
      if (
        cancelled
        || activeConversationRef.current !== conversationId
        || pollGenerationRef.current !== generation
      ) {
        return;
      }
      if (data && (data.summary_status === "pending" || data.summary_status === "running")) {
        schedulePoll(conversationId);
      }
    });
    return () => {
      cancelled = true;
      stopPolling();
    };
  }, [conversationId, fetchSummary, schedulePoll, stopPolling]);

  useEffect(() => {
    return subscribeModSettings((settings) => {
      setSummary((prev) => (prev
        ? { ...prev, auto_generate_summary: settings.auto_generate_summary }
        : prev));
    });
  }, []);

  const handleGenerate = async () => {
    if (submitting || subtitleCount === 0) return;
    setSubmitting(true);
    setActionErrorCode(null);
    setCollapsed(false);
    try {
      const queued = await modConversationsApi.generateSummary(conversationId);
      if (activeConversationRef.current !== conversationId) return;
      setSummary(queued);
      publishConversationSummaryUpdate({ conversationId, summary: queued });
      if (queued.summary_status === "pending" || queued.summary_status === "running") {
        schedulePoll(conversationId);
      }
    } catch (reason) {
      if (activeConversationRef.current !== conversationId) return;
      const code = reason instanceof ApiError ? reason.code : null;
      setActionErrorCode(code ?? "mod.summary_failed");
      if (code === "mod.summary_busy") {
        const latest = await fetchSummary(conversationId);
        if (latest && (latest.summary_status === "pending" || latest.summary_status === "running")) {
          schedulePoll(conversationId);
        }
      }
    } finally {
      if (activeConversationRef.current === conversationId) {
        setSubmitting(false);
      }
    }
  };

  const currentSummary = summary?.conversation_id === conversationId ? summary : null;
  const status = currentSummary?.summary_status ?? "idle";
  const summaryText = currentSummary?.summary_text?.trim() ?? "";
  const configured = currentSummary?.configured ?? true;
  const isGenerating = submitting || status === "pending" || status === "running";
  const isEmptyConversation = subtitleCount === 0 && !summaryText && status === "idle";
  const hasPreviousOrFailed = Boolean(summaryText) || status === "failed";
  const errorCode = actionErrorCode ?? (status === "failed" ? currentSummary?.summary_error ?? "mod.summary_failed" : null);
  const regenerateLabel = hasPreviousOrFailed
    ? t("modConversations.summary.regenerate")
    : t("modConversations.summary.generate");

  return (
    <section
      className={`mod-summary-card ${collapsed ? "is-collapsed" : ""} ${isEmptyConversation ? "is-quiet" : ""}`}
      aria-label={t("modConversations.summary.title")}
      data-summary-status={status}
    >
      <div className="mod-summary-card-header">
        <button
          type="button"
          className="mod-summary-toggle"
          aria-expanded={!collapsed}
          onClick={() => setCollapsed((prev) => !prev)}
        >
          <ChevronDown
            size={14}
            className={`mod-summary-chevron ${collapsed ? "collapsed" : ""}`}
            aria-hidden="true"
          />
          <Sparkles size={14} className="mod-summary-icon" aria-hidden="true" />
          <span className="mod-summary-title">{t("modConversations.summary.title")}</span>
          {isGenerating && (
            <span className="mod-summary-badge generating" role="status">
              <LoaderCircle size={12} className="spinning" aria-hidden="true" />
              {t("modConversations.summary.generating")}
            </span>
          )}
        </button>

        <div className="mod-summary-actions">
          {!configured && (
            <button
              type="button"
              className="mod-summary-action-btn"
              onClick={onOpenTitleSettings}
            >
              <Settings size={13} aria-hidden="true" />
              <span>{t("modConversations.summary.configureAction")}</span>
            </button>
          )}
          <button
            type="button"
            className="mod-summary-action-btn"
            disabled={isGenerating || subtitleCount === 0 || !configured}
            onClick={() => void handleGenerate()}
          >
            <RefreshCw size={13} className={isGenerating ? "spinning" : undefined} aria-hidden="true" />
            <span>{regenerateLabel}</span>
          </button>
        </div>
      </div>

      {!collapsed && (
        <div className="mod-summary-card-body">
          {!configured ? (
            <p className="mod-summary-hint">
              {t("modConversations.summary.notConfigured")}
            </p>
          ) : isGenerating ? (
            <p className="mod-summary-hint" role="status">
              <LoaderCircle size={13} className="spinning" aria-hidden="true" />
              <span>{t("modConversations.summary.generatingDetail")}</span>
            </p>
          ) : errorCode ? (
            <div className="mod-summary-error-block">
              <p className="mod-summary-error" role="alert">
                <AlertCircle size={13} aria-hidden="true" />
                <span>{t(summaryErrorMessageKey(errorCode))}</span>
              </p>
              {summaryText && <p className="mod-summary-text">{summaryText}</p>}
            </div>
          ) : summaryText ? (
            <p className="mod-summary-text">{summaryText}</p>
          ) : (
            <p className="mod-summary-hint">
              {isEmptyConversation
                ? t("modConversations.summary.emptyConversation")
                : t("modConversations.summary.empty")}
            </p>
          )}
        </div>
      )}
    </section>
  );
});
