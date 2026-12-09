import { useCallback, useEffect, useState } from "react";
import { Download, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Select } from "../../settings/SettingsControls";
import type { Settings } from "../../settings/types";
import { PLAMO_LOCAL_MODEL_ID } from "../../translation/translation-languages";
import type { LocalDraftEngine } from "../conversations/api";
import {
  DEFAULT_MOD_CONVERSATION_SETTINGS,
  getCachedConversationSettings,
  loadConversationSettings,
  subscribeConversationSettings,
  updateConversationSettings,
} from "../conversations/mod-settings-store";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import {
  NLLB_LOCAL_MODEL_ID,
  OPUS_MT_LOCAL_MODEL_ID,
} from "./local-backends";

type DraftSelectionValue = "off" | LocalDraftEngine;

export function ModFastDraftCard({
  settings,
  onChangeHybridDraft,
}: {
  settings: Settings;
  onChangeHybridDraft: (enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  const [draftEngine, setDraftEngine] = useState<LocalDraftEngine>(
    () => getCachedConversationSettings()?.local_draft_engine ?? DEFAULT_MOD_CONVERSATION_SETTINGS.local_draft_engine,
  );
  const [draftSaving, setDraftSaving] = useState(false);
  const [opusModel, setOpusModel] = useState<LocalEngineModel | null>(null);
  const [nllbModel, setNllbModel] = useState<LocalEngineModel | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);

  useEffect(() => {
    const unsubscribe = subscribeConversationSettings((next) => {
      setDraftEngine(next.local_draft_engine);
    });
    void loadConversationSettings()
      .then((loaded) => setDraftEngine(loaded.local_draft_engine))
      .catch(() => undefined);
    return unsubscribe;
  }, []);

  const loadDraftModels = useCallback(async () => {
    try {
      const resp = await localEngineApi.models();
      setOpusModel(resp.models.find((m) => m.id === "opus_mt_en_zh") ?? null);
      setNllbModel(resp.models.find((m) => m.id === "nllb_200_600m_zh") ?? null);
    } catch {
      setOpusModel(null);
      setNllbModel(null);
    }
  }, []);

  const anyDraftBusy = Boolean(
    downloadingId
    || opusModel?.status === "downloading"
    || opusModel?.status === "verifying"
    || nllbModel?.status === "downloading"
    || nllbModel?.status === "verifying",
  );

  useEffect(() => {
    let cancelled = false;
    void loadDraftModels();
    const timer = window.setInterval(() => {
      if (!cancelled && anyDraftBusy) {
        void loadDraftModels();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [anyDraftBusy, loadDraftModels]);

  const currentDraftValue: DraftSelectionValue = settings.translation.opus_hybrid_draft
    ? draftEngine
    : "off";

  const handleDraftSelection = async (next: DraftSelectionValue) => {
    if (draftSaving) return;
    if (next === "off") {
      onChangeHybridDraft(false);
      return;
    }
    onChangeHybridDraft(true);
    setDraftEngine(next);
    setDraftSaving(true);
    try {
      const saved = await updateConversationSettings({ local_draft_engine: next });
      setDraftEngine(saved.local_draft_engine);
    } catch {
      // Keep local selection and let next load sync.
    } finally {
      setDraftSaving(false);
    }
  };

  const downloadDraftModel = async (id: string) => {
    setDownloadingId(id);
    try {
      await localEngineApi.download(id);
      await loadDraftModels();
    } finally {
      setDownloadingId(null);
    }
  };

  const needsOpusDownload = (currentDraftValue === "auto" || currentDraftValue === "opus_mt")
    && opusModel
    && opusModel.status !== "installed";
  const needsNllbDownload = (currentDraftValue === "auto" || currentDraftValue === "nllb")
    && nllbModel
    && nllbModel.status !== "installed";

  return (
    <section className="system-settings-group mod-fast-draft-card">
      <div className="mod-fast-draft-row">
        <div className="mod-fast-draft-copy">
          <span className="model-selection-icon mod-fast-draft-icon" aria-hidden="true">
            <Zap size={16} />
          </span>
          <div className="mod-fast-draft-text">
            <strong>{t("modTranslation.fastDraftLabel")}</strong>
            <small>{t("modTranslation.fastDraftHint")}</small>
          </div>
        </div>
        <div className="mod-fast-draft-control">
          <Select
            label={t("modTranslation.fastDraftLabel")}
            hideLabel
            value={currentDraftValue}
            disabled={draftSaving}
            options={[
              { value: "off", label: t("modTranslation.draftModes.off") },
              { value: "auto", label: t("modTranslation.draftModes.auto") },
              { value: "opus_mt", label: t("modTranslation.draftModes.opus_mt") },
              { value: "nllb", label: t("modTranslation.draftModes.nllb") },
            ]}
            onChange={(val) => void handleDraftSelection(val as DraftSelectionValue)}
          />
        </div>
      </div>
      {(needsOpusDownload || needsNllbDownload) && (
        <div className="mod-draft-download-actions">
          {needsOpusDownload && opusModel && (
            <button
              className="secondary-button"
              type="button"
              disabled={downloadingId === "opus_mt_en_zh" || opusModel.status === "downloading" || opusModel.status === "verifying"}
              onClick={() => void downloadDraftModel("opus_mt_en_zh")}
            >
              <Download size={13} />
              {opusModel.status === "downloading" || downloadingId === "opus_mt_en_zh"
                ? `${t("common.downloading")} OPUS-MT (${Math.round((opusModel.progress ?? 0) * 100)}%)`
                : `${t("common.download")} OPUS-MT`}
            </button>
          )}
          {needsNllbDownload && nllbModel && (
            <button
              className="secondary-button"
              type="button"
              disabled={downloadingId === "nllb_200_600m_zh" || nllbModel.status === "downloading" || nllbModel.status === "verifying"}
              onClick={() => void downloadDraftModel("nllb_200_600m_zh")}
            >
              <Download size={13} />
              {nllbModel.status === "downloading" || downloadingId === "nllb_200_600m_zh"
                ? `${t("common.downloading")} NLLB-200 (${Math.round((nllbModel.progress ?? 0) * 100)}%)`
                : `${t("common.download")} NLLB-200`}
            </button>
          )}
        </div>
      )}
    </section>
  );
}

export const LOCAL_TRANSLATION_MODEL_CHOICES = [
  {
    value: `plamo_local::${PLAMO_LOCAL_MODEL_ID}`,
    backend: "plamo_local" as const,
    model: PLAMO_LOCAL_MODEL_ID,
  },
  {
    value: `opus_mt_local::${OPUS_MT_LOCAL_MODEL_ID}`,
    backend: "opus_mt_local" as const,
    model: OPUS_MT_LOCAL_MODEL_ID,
  },
  {
    value: `opus_mt_local::${NLLB_LOCAL_MODEL_ID}`,
    backend: "opus_mt_local" as const,
    model: NLLB_LOCAL_MODEL_ID,
  },
];
