import { useCallback, useEffect, useState } from "react";
import { Cpu, Download, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";

import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import { formatBytes } from "../../settings/settings-derived";

export function LocalStreamingModelsPanel({
  locale,
  disabled,
  selectedEngine,
}: {
  locale: string;
  disabled: boolean;
  selectedEngine: string | null;
}) {
  const { t } = useTranslation();
  const [models, setModels] = useState<LocalEngineModel[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const resp = await localEngineApi.models();
      setModels(resp.models);
      setError("");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoading(false);
    }
  }, []);

  const anyBusy = models.some((m) => m.status === "downloading" || m.status === "verifying");

  useEffect(() => {
    let cancelled = false;
    void load();
    const timer = window.setInterval(() => {
      if (!cancelled && (anyBusy || busyId !== null)) {
        void load();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [anyBusy, busyId, load]);

  const startDownload = async (model: LocalEngineModel) => {
    setBusyId(model.id);
    try {
      await localEngineApi.download(model.id);
      await load();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <section className="model-section local-streaming-models" aria-labelledby="local-streaming-models-heading">
      <div className="section-heading">
        <div>
          <Cpu size={18} />
          <h3 id="local-streaming-models-heading">{t("settings.recognition.localStreamingModelsTitle")}</h3>
        </div>
        <button className="secondary-button" type="button" disabled={loading} onClick={() => void load()}>
          <RefreshCw size={14} className={loading ? "spin" : undefined} />
          {t("common.refresh")}
        </button>
      </div>
      {loading && models.length === 0 ? (
        <div className="model-list-pending" role="status">
          <RefreshCw size={16} className="spin" />
          <span>{t("settings.translation.checkingLocalModel")}</span>
        </div>
      ) : (
        <div className="model-list">
          {models.map((model) => {
            const downloading = model.status === "downloading" || model.status === "verifying";
            const inUse = selectedEngine === model.id;
            return (
              <article key={model.id} className={`model-row model-status-${model.status}`}>
                <div className="model-row-body">
                  <div className="model-row-title">
                    <strong>{model.name}</strong>
                    {inUse && <span className="model-active-chip">{t("settings.recognition.inUse")}</span>}
                    {model.status === "installed" && !inUse && (
                      <span className="model-active-chip">{t("settings.recognition.qwenStatus.installed")}</span>
                    )}
                    <span className="model-size">{formatBytes(model.total_bytes, locale)}</span>
                  </div>
                  <p>{model.description}</p>
                  {downloading && (
                    <div className="model-progress-wrap">
                      <div className="model-progress-track" role="progressbar"
                        aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(model.progress * 100)}>
                        <span style={{ width: `${Math.max(0.02, model.progress) * 100}%` }} />
                      </div>
                      <span>{Math.round(model.progress * 100)}%</span>
                    </div>
                  )}
                  {model.error && <p className="model-error" role="alert">{model.error}</p>}
                </div>
                <div className="model-row-action">
                  {model.status !== "installed" && !downloading && (
                    <button
                      className="model-download-button"
                      type="button"
                      disabled={disabled || busyId !== null}
                      onClick={() => void startDownload(model)}
                    >
                      <Download size={15} />
                      {t(model.status === "error" ? "common.retry" : "common.download")}
                    </button>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      )}
      {error && <p className="model-manager-feedback" role="alert">{error}</p>}
    </section>
  );
}
