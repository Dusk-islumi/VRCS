import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
// 底栏复用了上游 chatbox-* 类名，必须自带这份样式：
// 上游只有 ChatboxComposer 引入它，而普通窗口已经不再渲染那个组件。
import "../../styles/chatbox.css";
import { useTranslation } from "react-i18next";
import {
  ChevronDown,
  ChevronUp,
  Languages,
  LoaderCircle,
  Send,
} from "lucide-react";

import {
  type ChatboxDraft,
  updateChatboxTranslation,
} from "../../chatbox/chatbox";
import type { ChatboxMessageFormat, ChatboxPreview } from "../../chatbox/types";
import { applyLocalSmartTruncatePreview } from "./preview-truncate";
import type { DropdownOption } from "../../shared/ui/DropdownField";
import { LanguagePicker } from "../../shared/ui/LanguagePicker";
import {
  languageSearchText,
  localizedLanguageName,
  translationLanguage,
} from "../../translation/translation-languages";

const FOLLOW_TRANSLATION_VALUE = "__follow_translation__";
export const CHATBOX_BAR_COLLAPSED_STORAGE_KEY = "vrcs.mod.chatboxBarCollapsed";

export function readStoredChatboxBarCollapsed(): boolean | null {
  try {
    if (typeof localStorage === "undefined") return null;
    const raw = localStorage.getItem(CHATBOX_BAR_COLLAPSED_STORAGE_KEY);
    if (raw === "true") return true;
    if (raw === "false") return false;
    return null;
  } catch {
    return null;
  }
}

export function writeStoredChatboxBarCollapsed(collapsed: boolean): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(CHATBOX_BAR_COLLAPSED_STORAGE_KEY, collapsed ? "true" : "false");
  } catch {
    // Keep control usable when storage is unavailable.
  }
}

export function resolveChatboxBarCollapsed({
  storedCollapsed,
  settingsReady,
  oscEnabled,
  unitextEnabled,
}: {
  storedCollapsed: boolean | null;
  settingsReady: boolean;
  oscEnabled: boolean;
  unitextEnabled: boolean;
}): boolean {
  if (storedCollapsed !== null) return storedCollapsed;
  if (!settingsReady) return true;
  return !(oscEnabled || unitextEnabled);
}

export function ModBottomChatboxBar({
  draft,
  preferredTarget,
  preview,
  busy,
  feedback,
  translationStale,
  settingsReady = true,
  oscEnabled,
  unitextEnabled = false,
  messageFormat,
  customFormat,
  languageCodes,
  allowCustomLanguage,
  onDraftChange,
  onTranslate,
  onSend,
}: {
  draft: ChatboxDraft;
  preferredTarget: string;
  preview: ChatboxPreview;
  busy: "translate" | "send" | null;
  feedback: { tone: "success" | "error"; text: string } | null;
  translationStale: boolean;
  settingsReady?: boolean;
  oscEnabled: boolean;
  unitextEnabled?: boolean;
  messageFormat?: ChatboxMessageFormat;
  customFormat?: string | null;
  languageCodes: readonly string[];
  allowCustomLanguage: boolean;
  onDraftChange: (draft: ChatboxDraft) => void;
  onTranslate: () => Promise<void>;
  onSend: () => Promise<boolean>;
}) {
  const { t, i18n } = useTranslation();
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const originalRef = useRef<HTMLTextAreaElement | null>(null);
  const [storedCollapsed, setStoredCollapsed] = useState<boolean | null>(
    () => readStoredChatboxBarCollapsed(),
  );
  const [detailsExpanded, setDetailsExpanded] = useState(false);
  const [disabledSendError, setDisabledSendError] = useState(false);

  const outputEnabled = oscEnabled || unitextEnabled;
  const bothOutputsEnabled = oscEnabled && unitextEnabled;
  const collapsed = resolveChatboxBarCollapsed({
    storedCollapsed,
    settingsReady,
    oscEnabled,
    unitextEnabled,
  });

  useEffect(() => {
    if (outputEnabled) {
      setDisabledSendError(false);
    }
  }, [outputEnabled]);

  useLayoutEffect(() => {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    const wrap = wrapRef.current;
    const updateHeight = () => {
      const footerEl = wrap?.closest(".workspace-footer") as HTMLElement | null;
      const height = footerEl?.offsetHeight ?? wrap?.offsetHeight ?? (collapsed ? 38 : 84);
      root.style.setProperty("--mod-chatbox-footer-height", `${height}px`);
    };
    updateHeight();
    if (typeof ResizeObserver === "undefined" || !wrap) {
      return () => {
        root.style.removeProperty("--mod-chatbox-footer-height");
      };
    }
    const observer = new ResizeObserver(updateHeight);
    observer.observe(wrap);
    return () => {
      observer.disconnect();
      root.style.removeProperty("--mod-chatbox-footer-height");
    };
  }, [collapsed, detailsExpanded, disabledSendError, feedback]);

  const toggleCollapsed = () => {
    const next = !collapsed;
    setStoredCollapsed(next);
    writeStoredChatboxBarCollapsed(next);
    if (next) {
      setDetailsExpanded(false);
      setDisabledSendError(false);
    }
  };

  const update = (partial: Partial<ChatboxDraft>) => {
    if (disabledSendError) setDisabledSendError(false);
    onDraftChange({ ...draft, ...partial });
  };

  const controlsDisabled = busy !== null;
  const usesTranslation = draft.send_mode !== "original";
  const effectiveTarget = draft.follow_translation_settings ? preferredTarget : draft.target_language;
  const locale = i18n.resolvedLanguage ?? "en-US";

  const followLanguageOptions = useMemo<DropdownOption[]>(() => {
    const preferredLanguage = translationLanguage(preferredTarget);
    const followLabel = t("chatbox.followTranslationSettings");
    return [{
      value: FOLLOW_TRANSLATION_VALUE,
      label: `${followLabel} · ${localizedLanguageName(preferredTarget, locale)}`,
      description: preferredTarget,
      searchText: `${followLabel} ${preferredLanguage ? languageSearchText(preferredLanguage, locale) : preferredTarget}`,
    }];
  }, [locale, preferredTarget, t]);

  const modeSummary = usesTranslation
    ? `${t(`chatbox.modes.${draft.send_mode}`)} · ${localizedLanguageName(effectiveTarget, locale)}`
    : t("chatbox.modes.original");

  const translationAvailable = Boolean(draft.translation?.trim());
  const translationPending = usesTranslation && (!translationAvailable || translationStale);
  const displayPreview = useMemo(
    () => applyLocalSmartTruncatePreview(preview, draft, { messageFormat, customFormat }),
    [customFormat, draft, messageFormat, preview],
  );
  const previewLimit = displayPreview.limit;
  const previewBlocked = !translationPending && displayPreview.over_limit && !displayPreview.sendable;
  const previewTruncated = !translationPending && displayPreview.truncated;
  const overLimitReason = outputEnabled && previewBlocked && previewLimit !== null
    ? t("chatbox.overLimitHint", { limit: previewLimit })
    : null;
  const canSendWhenEnabled = outputEnabled
    && !controlsDisabled
    && Boolean(draft.original.trim())
    && (translationPending || displayPreview.sendable);
  // Keep Send clickable when output is disabled so clicking triggers the D11 on-demand red hint.
  const sendButtonDisabled = outputEnabled ? !canSendWhenEnabled : controlsDisabled;

  const inputCount = [...draft.original].length;
  const inputOverLimit = previewLimit !== null && inputCount > previewLimit;
  const sendLabel = busy === "translate"
    ? t("translation.translating")
    : busy === "send"
      ? t("chatbox.sending")
      : t("chatbox.send");

  const submit = () => {
    if (controlsDisabled) return;
    if (!outputEnabled) {
      setDisabledSendError(true);
      return;
    }
    if (!canSendWhenEnabled) return;
    void onSend().then((sent) => {
      if (sent) originalRef.current?.focus();
    });
  };

  if (collapsed) {
    return (
      <div className="mod-chatbox-bar-wrap" ref={wrapRef} data-chatbox-collapsed="true">
        <div className="mod-chatbox-bar-collapsed">
          <button
            type="button"
            className="mod-chatbox-bar-toggle mod-chatbox-bar-expand-pill"
            aria-expanded="false"
            aria-label={t("modChatbox.expandBar")}
            data-tooltip={t("modChatbox.expandBar")}
            onClick={toggleCollapsed}
          >
            <ChevronUp size={16} strokeWidth={2} />
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="mod-chatbox-bar-wrap" ref={wrapRef} data-chatbox-collapsed="false">
      <button
        type="button"
        className="mod-chatbox-bar-toggle mod-chatbox-bar-collapse-tab"
        aria-expanded="true"
        aria-label={t("modChatbox.collapseBar")}
        data-tooltip={t("modChatbox.collapseBar")}
        onClick={toggleCollapsed}
      >
        <ChevronDown size={14} strokeWidth={2} />
      </button>

      <section
        className={`mod-chatbox-bar ${detailsExpanded ? "expanded" : "compact"}`}
        aria-label={t("chatbox.title")}
        aria-busy={busy === "translate" || busy === "send"}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
          if (event.key === "Escape" && detailsExpanded) {
            event.preventDefault();
            event.stopPropagation();
            setDetailsExpanded(false);
            originalRef.current?.focus();
            return;
          }
          if (event.key === "Enter" && event.ctrlKey && !event.shiftKey) {
            event.preventDefault();
            submit();
          }
        }}
      >
        {detailsExpanded && (
          <div className="chatbox-details" id="mod-chatbox-details">
            <header className="chatbox-details-header">
              <h2>{t("chatbox.detailsTitle")}</h2>
              <div className="chatbox-details-controls">
                {bothOutputsEnabled && (
                  <SegmentedControl
                    label={t("chatbox.outputTarget")}
                    value={draft.output_target}
                    disabled={controlsDisabled}
                    options={[
                      { value: "osc", label: t("chatbox.outputTargets.osc") },
                      { value: "unitext", label: t("chatbox.outputTargets.unitext") },
                      { value: "both", label: t("chatbox.outputTargets.both") },
                    ]}
                    onChange={(output_target) => update({ output_target })}
                  />
                )}
                <SegmentedControl
                  label={t("chatbox.sendMode")}
                  value={draft.send_mode}
                  disabled={controlsDisabled}
                  options={[
                    { value: "original", label: t("chatbox.modes.original") },
                    { value: "translation", label: t("chatbox.modes.translation") },
                    { value: "bilingual", label: t("chatbox.modes.bilingual") },
                  ]}
                  onChange={(send_mode) => update({ send_mode })}
                />
              </div>
            </header>

            {usesTranslation && (
              <>
                <div className="chatbox-language-control">
                  <LanguagePicker
                    compact
                    floating
                    label={t("chatbox.targetLanguage")}
                    value={draft.follow_translation_settings ? FOLLOW_TRANSLATION_VALUE : draft.target_language}
                    disabled={controlsDisabled}
                    languageCodes={languageCodes}
                    leadingOptions={followLanguageOptions}
                    allowCustom={allowCustomLanguage}
                    onChange={(next) => (next === FOLLOW_TRANSLATION_VALUE
                      ? update({ follow_translation_settings: true })
                      : update({ follow_translation_settings: false, target_language: next }))}
                  />
                  <button
                    className="chatbox-secondary-button"
                    type="button"
                    disabled={controlsDisabled || !draft.original.trim()}
                    onClick={() => void onTranslate()}
                  >
                    {busy === "translate" ? <LoaderCircle className="chatbox-spinner" size={16} /> : <Languages size={16} />}
                    {t(busy === "translate" ? "translation.translating" : "chatbox.translate")}
                  </button>
                </div>

                <label className={`chatbox-text-field ${translationStale ? "stale" : ""}`}>
                  <span>
                    {t("chatbox.translation")}
                    {translationStale && <small>{t("chatbox.translationStale")}</small>}
                  </span>
                  <textarea
                    value={draft.translation ?? ""}
                    maxLength={5000}
                    placeholder={t("chatbox.translationPlaceholder")}
                    disabled={controlsDisabled}
                    onChange={(event) => {
                      if (disabledSendError) setDisabledSendError(false);
                      onDraftChange(updateChatboxTranslation(draft, event.target.value));
                    }}
                  />
                </label>
              </>
            )}

            <div className={`chatbox-preview ${previewBlocked ? "over-limit" : ""} ${previewTruncated ? "truncated" : ""}`}>
              <div className="chatbox-preview-heading">
                <span>{t("chatbox.preview")}</span>
                <output>
                  {previewLimit === null
                    ? (translationPending ? "—" : displayPreview.char_count)
                    : translationPending
                      ? `— / ${previewLimit}`
                      : previewTruncated
                        ? `${t("chatbox.truncatedBadge")} · ${displayPreview.char_count} / ${previewLimit}`
                        : `${displayPreview.char_count} / ${previewLimit}`}
                </output>
              </div>
              <p className={translationPending || !displayPreview.text ? "is-placeholder" : undefined}>
                {translationPending
                  ? t("chatbox.translationPreviewPending")
                  : displayPreview.text || t("chatbox.previewEmpty")}
              </p>
              {previewLimit !== null && (
                <label className="chatbox-checkbox">
                  <input
                    type="checkbox"
                    checked={draft.overflow_policy === "smart_truncate"}
                    disabled={controlsDisabled}
                    onChange={(event) => update({
                      overflow_policy: event.target.checked ? "smart_truncate" : "block",
                    })}
                  />
                  <span>{t("chatbox.smartTruncate")}</span>
                </label>
              )}
            </div>
          </div>
        )}

        <div className="chatbox-quick-row">
          <button
            className="chatbox-expand-button"
            type="button"
            aria-expanded={detailsExpanded}
            aria-controls="mod-chatbox-details"
            aria-label={t(detailsExpanded ? "chatbox.collapseDetails" : "chatbox.expandDetails")}
            data-tooltip={t(detailsExpanded ? "chatbox.collapseDetails" : "chatbox.expandDetails")}
            onClick={() => setDetailsExpanded((v) => !v)}
          >
            <ChevronUp
              size={20}
              className={`chatbox-expand-chevron ${detailsExpanded ? "rotated" : ""}`}
            />
          </button>

          <div
            className={`chatbox-quick-input ${inputOverLimit ? "over-limit" : ""} ${!outputEnabled ? "is-output-disabled" : ""}`}
          >
            <label className="sr-only" htmlFor="mod-chatbox-original-input">{t("chatbox.original")}</label>
            <textarea
              id="mod-chatbox-original-input"
              ref={originalRef}
              rows={1}
              value={draft.original}
              maxLength={5000}
              placeholder={outputEnabled ? t("chatbox.originalPlaceholder") : t("modChatbox.outputDisabled")}
              disabled={controlsDisabled}
              onChange={(event) => update({ original: event.target.value })}
              onKeyDown={(event) => {
                if (
                  event.key !== "Enter"
                  || event.shiftKey
                  || event.nativeEvent.isComposing
                  || event.nativeEvent.keyCode === 229
                ) {
                  return;
                }
                event.preventDefault();
                event.stopPropagation();
                submit();
              }}
            />
            <div className="chatbox-quick-meta">
              <button
                type="button"
                className="chatbox-mode-badge"
                aria-label={t(detailsExpanded ? "chatbox.collapseDetails" : "chatbox.expandDetails")}
                onClick={() => setDetailsExpanded((v) => !v)}
              >
                {modeSummary}
              </button>
              <output aria-label={t("chatbox.inputCount", { count: inputCount })}>
                {inputOverLimit ? `${inputCount}/${previewLimit}` : inputCount}
              </output>
            </div>
          </div>

          <button
            className={`chatbox-send-button ${!outputEnabled ? "is-output-disabled" : ""}`}
            type="button"
            disabled={sendButtonDisabled}
            aria-label={sendLabel}
            data-tooltip={!controlsDisabled && overLimitReason ? overLimitReason : sendLabel}
            onClick={submit}
          >
            {controlsDisabled
              ? <LoaderCircle className="chatbox-spinner" size={20} />
              : <Send size={20} />}
          </button>
        </div>

        {!outputEnabled && disabledSendError && (
          <p className="chatbox-inline-message error mod-chatbox-disabled-error" role="alert">
            {t("modChatbox.outputDisabled")}
          </p>
        )}
        {feedback && (
          <p className={`chatbox-inline-message ${feedback.tone}`} role="status">
            {feedback.text}
          </p>
        )}
        {outputEnabled && !feedback && !detailsExpanded && Boolean(draft.original.trim()) && overLimitReason && (
          <p className="chatbox-inline-message error" role="status">
            {overLimitReason}
          </p>
        )}
      </section>
    </div>
  );
}

function SegmentedControl<T extends string>({
  label,
  value,
  disabled = false,
  options,
  onChange,
}: {
  label: string;
  value: T;
  disabled?: boolean;
  options: Array<{ value: T; label: string }>;
  onChange: (value: T) => void;
}) {
  return (
    <div className="theme-toggle-group chatbox-segmented" role="group" aria-label={label}>
      {options.map((option) => (
        <button
          type="button"
          key={option.value}
          disabled={disabled}
          className={option.value === value ? "active" : ""}
          aria-pressed={option.value === value}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
