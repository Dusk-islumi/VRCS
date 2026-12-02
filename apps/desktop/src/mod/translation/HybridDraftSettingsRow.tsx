import { useCallback, useEffect, useState } from "react";
import { Download, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";

import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import { PreferenceToggle } from "../../settings/SettingsControls";
import type { TranslationBackend } from "../../settings/types";

export function HybridDraftSettingsRow({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  const { t } = useTranslation();
  const [opusModel, setOpusModel] = useState<LocalEngineModel | null>(null);
  const [nllbModel, setNllbModel] = useState<LocalEngineModel | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);

  const loadDraftModelsStatus = useCallback(async () => {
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
    void loadDraftModelsStatus();
    const timer = window.setInterval(() => {
      if (!cancelled && anyDraftBusy) {
        void loadDraftModelsStatus();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [loadDraftModelsStatus, anyDraftBusy]);

  const downloadDraftModel = async (id: string) => {
    setDownloadingId(id);
    try {
      await localEngineApi.download(id);
      await loadDraftModelsStatus();
    } finally {
      setDownloadingId(null);
    }
  };

  return (
    <div className="translation-config-row">
      <div className="translation-config-title">
        <Zap size={17} />
        <span><strong>{t("settings.translation.opusHybridDraft")}</strong></span>
      </div>
      <div className="field">
        <PreferenceToggle
          title={t("settings.translation.opusHybridDraft")}
          checked={checked}
          disabled={false}
          onChange={onChange}
        />
        <small>{t("settings.translation.opusHybridDraftHint")}</small>
        {((opusModel && opusModel.status !== "installed") || (nllbModel && nllbModel.status !== "installed")) && (
          <div style={{ marginTop: "8px", display: "flex", flexWrap: "wrap", alignItems: "center", gap: "8px" }}>
            {opusModel && opusModel.status !== "installed" && (
              <button
                className="secondary-button"
                type="button"
                disabled={downloadingId === "opus_mt_en_zh" || opusModel.status === "downloading" || opusModel.status === "verifying"}
                onClick={() => void downloadDraftModel("opus_mt_en_zh")}
              >
                <Download size={14} />
                {opusModel.status === "downloading" || downloadingId === "opus_mt_en_zh"
                  ? `${t("common.downloading")} OPUS-MT (${Math.round((opusModel.progress ?? 0) * 100)}%)`
                  : `${t("common.download")} OPUS-MT (en→zh)`}
              </button>
            )}
            {nllbModel && nllbModel.status !== "installed" && (
              <button
                className="secondary-button"
                type="button"
                disabled={downloadingId === "nllb_200_600m_zh" || nllbModel.status === "downloading" || nllbModel.status === "verifying"}
                onClick={() => void downloadDraftModel("nllb_200_600m_zh")}
              >
                <Download size={14} />
                {nllbModel.status === "downloading" || downloadingId === "nllb_200_600m_zh"
                  ? `${t("common.downloading")} NLLB-200 (${Math.round((nllbModel.progress ?? 0) * 100)}%)`
                  : `${t("common.download")} NLLB-200 (日/多语↔中 · 0 VRAM)`}
              </button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

export function ModTranslationRouteHint({ backend }: { backend?: TranslationBackend }) {
  const { t } = useTranslation();
  if (backend !== "opus_mt_local") return null;
  return (
    <div className="translation-live-route-hint" role="note">
      <strong>OPUS-MT (en→zh)</strong>
      <small>{t("settings.translation.opusMtMicRouteHint")}</small>
    </div>
  );
}
