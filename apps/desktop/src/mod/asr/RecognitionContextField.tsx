import { useEffect, useState } from "react";
import { Eye, EyeOff, LoaderCircle } from "lucide-react";
import { useTranslation } from "react-i18next";

import {
  localEngineApi,
  type AsrContextPreviewResponse,
} from "../local-engine-api";

export function RecognitionContextField({
  backend,
  supportsContext,
  value,
  disabled,
  onCommit,
}: {
  backend: string;
  supportsContext: boolean;
  value: string;
  disabled: boolean;
  onCommit: (value: string) => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(value);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState("");
  const [previewData, setPreviewData] = useState<AsrContextPreviewResponse | null>(null);

  useEffect(() => {
    setDraft(value);
  }, [value]);

  useEffect(() => {
    setPreviewOpen(false);
    setPreviewData(null);
    setPreviewError("");
  }, [backend]);

  const loadPreview = async (manualContext: string) => {
    setPreviewLoading(true);
    setPreviewError("");
    try {
      const resp = await localEngineApi.previewAsrContext({
        backend,
        manual_context: manualContext,
      });
      setPreviewData(resp);
    } catch (reason) {
      setPreviewError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPreviewLoading(false);
    }
  };

  const togglePreview = () => {
    if (previewOpen) {
      setPreviewOpen(false);
      return;
    }
    if (draft !== value) {
      onCommit(draft);
    }
    setPreviewOpen(true);
    void loadPreview(draft);
  };

  if (!supportsContext) {
    return (
      <p className="settings-field-note mod-asr-context-unsupported">
        {t("modAsr.contextUnsupportedNote")}
      </p>
    );
  }

  return (
    <div className="field cloud-text-field cloud-context-field mod-asr-context-field">
      <div className="mod-asr-context-head">
        <span>{t("settings.recognition.context")}</span>
        <button
          type="button"
          className="secondary-button mod-asr-context-preview-btn"
          disabled={disabled || previewLoading}
          onClick={togglePreview}
        >
          {previewLoading ? (
            <LoaderCircle size={13} className="spin" aria-hidden="true" />
          ) : previewOpen ? (
            <EyeOff size={13} aria-hidden="true" />
          ) : (
            <Eye size={13} aria-hidden="true" />
          )}
          <span>
            {t(previewOpen ? "modAsr.hideContextPreview" : "modAsr.showContextPreview")}
          </span>
        </button>
      </div>
      <textarea
        value={draft}
        disabled={disabled}
        placeholder={t("settings.recognition.contextDescription")}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          if (draft !== value) {
            onCommit(draft);
            if (previewOpen) void loadPreview(draft);
          }
        }}
      />
      {previewOpen && (
        <div className="mod-asr-context-preview-box" role="region" aria-label={t("modAsr.contextPreviewTitle")}>
          <div className="mod-asr-context-preview-meta">
            <strong>{t("modAsr.contextPreviewTitle")}</strong>
            {previewData && previewData.context_max_chars !== null && (
              <span>
                {[...previewData.effective_text].length} / {previewData.context_max_chars}
              </span>
            )}
          </div>
          {previewLoading ? (
            <p className="settings-field-note">{t("common.loading")}</p>
          ) : previewError ? (
            <p className="model-error" role="alert">{previewError}</p>
          ) : previewData?.capability === "live_phrases" ? (
            <div className="mod-asr-context-preview-body">
              <p className="settings-field-note">
                {t("modAsr.contextLivePhrasesSummary", { count: previewData.live_phrases_count })}
              </p>
              {previewData.live_phrases.length > 0 && (
                <pre className="mod-asr-context-pre">{previewData.live_phrases.join(", ")}</pre>
              )}
            </div>
          ) : previewData?.capability === "prompt_text" ? (
            previewData.effective_text.trim() ? (
              <pre className="mod-asr-context-pre">{previewData.effective_text}</pre>
            ) : (
              <p className="settings-field-note">{t("modAsr.contextPreviewEmpty")}</p>
            )
          ) : (
            <p className="settings-field-note">{t("modAsr.contextUnsupportedNote")}</p>
          )}
        </div>
      )}
    </div>
  );
}
