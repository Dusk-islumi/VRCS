import { useCallback, useEffect, useRef, useState } from "react";
import { Download, Languages, RefreshCw, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "../../app/components/ConfirmDialog";
import { formatBytes } from "../../settings/settings-derived";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import {
  ModelCapabilityBadges,
  type ModelCapabilityTagKey,
  type ModelRatings,
} from "../shared/ModelCapabilityBadges";

const TRANSLATION_MODEL_META: Record<
  string,
  { tags: readonly ModelCapabilityTagKey[]; ratings: ModelRatings; descriptionKey: string }
> = {
  opus_mt_en_zh: {
    tags: ["local", "cpu", "noContext", "enToZh"],
    ratings: { accuracy: 3, speed: 5, memory: 5 },
    descriptionKey: "modModels.descriptions.opus_mt_en_zh",
  },
  nllb_200_600m_zh: {
    tags: ["local", "cpu", "noContext", "multilingual"],
    ratings: { accuracy: 2, speed: 3, memory: 3 },
    descriptionKey: "modModels.descriptions.nllb_200_600m_zh",
  },
};

export function LocalEngineTranslationModels({
  locale,
  disabled,
  activeModelId,
  embedded = false,
}: {
  locale: string;
  disabled: boolean;
  activeModelId: string | null;
  embedded?: boolean;
}) {
  const { t } = useTranslation();
  const [models, setModels] = useState<LocalEngineModel[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [pendingDelete, setPendingDelete] = useState<LocalEngineModel | null>(null);
  const returnFocusRef = useRef<HTMLButtonElement>(null);

  const load = useCallback(async () => {
    try {
      const resp = await localEngineApi.models();
      setModels(resp.models.filter((item) => item.kind === "translation"));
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

  const confirmDelete = async () => {
    if (!pendingDelete || busyId !== null) return;
    const target = pendingDelete;
    setBusyId(target.id);
    try {
      await localEngineApi.remove(target.id);
      setPendingDelete(null);
      await load();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      setPendingDelete(null);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <section
      className={`model-section local-engine-translation-models${embedded ? " is-embedded" : ""}`}
      aria-labelledby={embedded ? undefined : "local-engine-translation-heading"}
    >
      {!embedded && (
        <div className="section-heading">
          <div>
            <Languages size={18} />
            <h3 id="local-engine-translation-heading">
              {t("modTranslation.localFastModelsTitle")}
            </h3>
          </div>
          <button className="secondary-button" type="button" disabled={loading} onClick={() => void load()}>
            <RefreshCw size={14} className={loading ? "spin" : undefined} />
            {t("common.refresh")}
          </button>
        </div>
      )}

      {loading && models.length === 0 ? (
        <div className="model-list-pending" role="status">
          <RefreshCw size={16} className="spin" />
          <span>{t("settings.translation.checkingLocalModel")}</span>
        </div>
      ) : (
        <div className="model-list">
          {models.map((model) => {
            const downloading = model.status === "downloading" || model.status === "verifying";
            const inUse = activeModelId !== null && activeModelId === model.folder_name;
            const meta = TRANSLATION_MODEL_META[model.id] ?? {
              tags: ["local", "cpu", "noContext"] as const,
              ratings: { accuracy: 3, speed: 3, memory: 3 } as ModelRatings,
              descriptionKey: "",
            };
            return (
              <article key={model.id} className={`model-row model-status-${model.status}`}>
                <div className="model-row-body">
                  <div className="model-row-title">
                    <strong>{model.name}</strong>
                    {inUse && <span className="model-active-chip">{t("settings.recognition.inUse")}</span>}
                    {model.status === "installed" && !inUse && (
                      <span className="model-active-chip">{t("settings.recognition.qwenStatus.installed")}</span>
                    )}
                    <span className="model-size">{formatBytes(model.total_bytes || model.approx_bytes, locale)}</span>
                  </div>
                  <ModelCapabilityBadges tags={meta.tags} ratings={meta.ratings} />
                  <p>
                    {meta.descriptionKey
                      ? t(meta.descriptionKey, { defaultValue: model.description })
                      : model.description}
                  </p>
                  {downloading && (
                    <div className="model-progress-wrap">
                      <div
                        className="model-progress-track"
                        role="progressbar"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={Math.round(model.progress * 100)}
                      >
                        <span style={{ width: `${Math.max(0.02, model.progress) * 100}%` }} />
                      </div>
                      <span>{Math.round(model.progress * 100)}%</span>
                    </div>
                  )}
                  {model.error && <p className="model-error" role="alert">{model.error}</p>}
                </div>
                <div className="model-row-action">
                  {model.status === "installed" && !downloading ? (
                    <button
                      className="model-delete-button"
                      type="button"
                      disabled={disabled || busyId !== null}
                      aria-label={t("settings.recognition.deleteModel", { name: model.name })}
                      onClick={(event) => {
                        returnFocusRef.current = event.currentTarget;
                        setPendingDelete(model);
                      }}
                    >
                      <Trash2 size={15} />
                      {t("common.delete")}
                    </button>
                  ) : !downloading ? (
                    <button
                      className="model-download-button"
                      type="button"
                      disabled={disabled || busyId !== null}
                      onClick={() => void startDownload(model)}
                    >
                      <Download size={15} />
                      {t(model.status === "error" ? "common.retry" : "common.download")}
                    </button>
                  ) : null}
                </div>
              </article>
            );
          })}
        </div>
      )}

      {error && <p className="model-manager-feedback" role="alert">{error}</p>}
      <ConfirmDialog
        open={Boolean(pendingDelete)}
        title={t("common.delete")}
        message={t("settings.recognition.confirmDelete", { name: pendingDelete?.name ?? "" })}
        confirmLabel={t("common.delete")}
        busy={busyId !== null}
        icon={<Trash2 size={16} />}
        returnFocusRef={returnFocusRef}
        onClose={() => setPendingDelete(null)}
        onConfirm={() => void confirmDelete()}
      />
    </section>
  );
}
