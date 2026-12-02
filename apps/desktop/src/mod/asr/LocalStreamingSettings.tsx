import { useCallback, useEffect, useState } from "react";
import { Cpu, Download, HardDrive, Languages, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";

import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import { formatBytes } from "../../settings/settings-derived";
import { Select } from "../../settings/SettingsControls";
import type { Settings } from "../../settings/types";
import { RecognitionLanguageSelect } from "../../settings/recognition/RecognitionLanguageSelect";

const FALLBACK_ASR_MODELS: Pick<
  LocalEngineModel,
  "id" | "name" | "languages" | "default_language" | "manual_language_required" | "description"
>[] = [
  {
    id: "sensevoice_small",
    name: "SenseVoice-Small (INT8)",
    languages: ["auto", "en", "ja", "zh", "ko"],
    default_language: "auto",
    manual_language_required: false,
    description: "英/日/中/韩自动免切，单次推理 ~66ms，纯 CPU 0 显存，支持实时滑窗草稿",
  },
  {
    id: "funasr_nano",
    name: "Fun-ASR-Nano-2512 (INT8)",
    languages: ["auto", "en", "ja", "zh", "ko"],
    default_language: "auto",
    manual_language_required: false,
    description: "英/日/中/韩自动免切，2026 阿里新一代高精模型，标点与口语准确率极高",
  },
  {
    id: "parakeet_tdt_en",
    name: "NVIDIA Parakeet-TDT-0.6B-v2 (INT8)",
    languages: ["en"],
    default_language: "en",
    manual_language_required: false,
    description: "纯英语开源榜首，189ms 推理 / 零幻觉 / 标点大小写完美",
  },
  {
    id: "parakeet_tdt_v3_eu",
    name: "NVIDIA Parakeet-TDT-0.6B-v3 (INT8 · 25欧洲语种)",
    languages: ["auto", "en", "de", "fr", "es"],
    default_language: "auto",
    manual_language_required: false,
    description: "英/德/俄/法/西等25种欧洲语言自动免切，专治《德军总部》英德混杂及俄语，零幻觉",
  },
  {
    id: "moonshine_v2_medium",
    name: "Moonshine v2 Medium Streaming (中/英/日手动切换)",
    languages: ["en", "ja", "zh"],
    default_language: "en",
    manual_language_required: true,
    description: "真流式低 CPU（英 Medium / 日 Small / 中 Tiny），需手动选择当前识别语种以提高准确率",
  },
  {
    id: "moonshine_v2_small_en",
    name: "Moonshine v2 Small (EN)",
    languages: ["en"],
    default_language: "en",
    manual_language_required: false,
    description: "纯英语真流式，整机 CPU 仅 ~4%，句末定稿 ~399ms，0 显存",
  },
  {
    id: "moonshine_v2_small_ja",
    name: "Moonshine v2 Small (JA)",
    languages: ["ja"],
    default_language: "ja",
    manual_language_required: false,
    description: "纯日语真流式，整机 CPU <1%，日语准确度极高，0 显存",
  },
];

export function LocalStreamingSettings({
  draft,
  disabled,
  onUpdateAsr,
}: {
  draft: Settings;
  disabled: boolean;
  onUpdateAsr: <K extends keyof Settings["asr"]>(key: K, value: Settings["asr"][K]) => void;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? "zh-CN";
  const [models, setModels] = useState<LocalEngineModel[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [downloadingId, setDownloadingId] = useState<string | null>(null);

  const loadModels = useCallback(async () => {
    try {
      const resp = await localEngineApi.models();
      setModels(resp.models.filter((item) => item.kind === "asr"));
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
    void loadModels();
    const timer = window.setInterval(() => {
      if (!cancelled && (anyBusy || downloadingId !== null)) {
        void loadModels();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [anyBusy, downloadingId, loadModels]);

  const currentConfig = draft.asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 };
  const updateLocalStreaming = (patch: Partial<{ engine: string; threads: number }>) => {
    onUpdateAsr("local_streaming", {
      engine: currentConfig.engine ?? "sensevoice_small",
      threads: currentConfig.threads ?? 6,
      ...patch,
    });
  };
  const selectedEngine = currentConfig.engine || "sensevoice_small";
  const activeMeta = models.find((m) => m.id === selectedEngine)
    ?? FALLBACK_ASR_MODELS.find((m) => m.id === selectedEngine)
    ?? FALLBACK_ASR_MODELS[0];
  const liveRecord = models.find((m) => m.id === selectedEngine);

  const statusLabel = (status?: LocalEngineModel["status"]) => {
    if (!status) return "";
    if (status === "installed") return t("settings.recognition.qwenStatus.installed");
    if (status === "downloading") return t("settings.recognition.qwenStatus.downloading");
    if (status === "verifying") return t("settings.recognition.qwenStatus.verifying");
    if (status === "error") return t("settings.recognition.qwenStatus.error");
    return t("settings.recognition.qwenStatus.not_downloaded");
  };

  const options = (models.length ? models : FALLBACK_ASR_MODELS).map((item) => {
    const rec = models.find((m) => m.id === item.id);
    const suffix = rec ? ` · ${statusLabel(rec.status)}` : "";
    return { value: item.id, label: `${item.name}${suffix}` };
  });

  const handleEngineChange = (nextEngine: string) => {
    updateLocalStreaming({ engine: nextEngine });
    const meta = models.find((m) => m.id === nextEngine)
      ?? FALLBACK_ASR_MODELS.find((m) => m.id === nextEngine);
    if (!meta) return;
    if (meta.languages.length === 1) {
      onUpdateAsr("language", meta.languages[0] as Settings["asr"]["language"]);
    } else if (meta.manual_language_required && !meta.languages.includes(draft.asr.language)) {
      onUpdateAsr("language", meta.default_language as Settings["asr"]["language"]);
    } else if (!meta.manual_language_required && !meta.languages.includes(draft.asr.language)) {
      onUpdateAsr("language", "auto");
    }
  };

  const handleDownload = async () => {
    if (!liveRecord) return;
    setDownloadingId(liveRecord.id);
    try {
      await localEngineApi.download(
        liveRecord.id,
        liveRecord.manual_language_required ? draft.asr.language : undefined,
      );
      await loadModels();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setDownloadingId(null);
    }
  };

  const supportedLangs = activeMeta.languages.filter((l) =>
    ["auto", "en", "ja", "zh", "ko", "es", "fr", "de"].includes(l),
  );
  const lockedLanguage = supportedLangs.length === 1;
  const isDownloading = liveRecord?.status === "downloading" || liveRecord?.status === "verifying";

  return <>
    <div className="recognition-config-row">
      <div className="recognition-config-title">
        <HardDrive size={17} />
        <span><strong>{t("settings.recognition.localStreamingModel")}</strong></span>
      </div>
      <div className="recognition-config-fields">
        <Select
          label={t("settings.recognition.model")}
          value={selectedEngine}
          options={options}
          disabled={disabled}
          onChange={handleEngineChange}
        />
        <RecognitionLanguageSelect
          value={lockedLanguage ? (supportedLangs[0] as Settings["asr"]["language"]) : draft.asr.language}
          supportedLanguages={supportedLangs}
          disabled={disabled || lockedLanguage}
          onChange={(value) => onUpdateAsr("language", value)}
        />
      </div>
    </div>

    <div className="recognition-config-row">
      <div className="recognition-config-title">
        <Languages size={17} />
        <span><strong>{t("settings.recognition.localStreamingStatusTitle")}</strong></span>
      </div>
      <div className="recognition-config-fields">
        <article className={`model-row model-status-${liveRecord?.status ?? "not_downloaded"}`}>
          <div className="model-row-body">
            <div className="model-row-title">
              <strong>{activeMeta.name}</strong>
              {liveRecord && <span className="model-size">{formatBytes(liveRecord.total_bytes, locale)}</span>}
              {liveRecord?.status === "installed" && (
                <span className="model-active-chip">{statusLabel("installed")}</span>
              )}
            </div>
            <p>{activeMeta.description}</p>
            {activeMeta.manual_language_required && (
              <p className="settings-field-note">
                {t("settings.recognition.moonshineManualLanguageHint")}
              </p>
            )}
            {!activeMeta.manual_language_required && supportedLangs.includes("auto") && (
              <p className="settings-field-note">
                {t("settings.recognition.autoLanguageHint")}
              </p>
            )}
            {isDownloading && liveRecord && (
              <div className="model-progress-wrap">
                <div className="model-progress-track" role="progressbar"
                  aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(liveRecord.progress * 100)}>
                  <span style={{ width: `${Math.max(0.02, liveRecord.progress) * 100}%` }} />
                </div>
                <span>{Math.round(liveRecord.progress * 100)}%</span>
              </div>
            )}
            {(liveRecord?.error || error) && (
              <p className="model-error" role="alert">{liveRecord?.error || error}</p>
            )}
          </div>
          <div className="model-row-action">
            {loading ? (
              <RefreshCw size={15} className="spin" />
            ) : liveRecord && liveRecord.status !== "installed" && !isDownloading ? (
              <button
                className="model-download-button"
                type="button"
                disabled={disabled || downloadingId !== null}
                onClick={() => void handleDownload()}
              >
                <Download size={15} />
                {t(liveRecord.status === "error" ? "common.retry" : "common.download")}
              </button>
            ) : null}
          </div>
        </article>
      </div>
    </div>

    <div className="recognition-config-row">
      <div className="recognition-config-title">
        <Cpu size={17} />
        <span><strong>{t("settings.recognition.localStreamingThreads")}</strong></span>
      </div>
      <div className="recognition-config-fields">
        <Select
          label={t("settings.recognition.localStreamingThreads")}
          value={String(currentConfig.threads || 6)}
          options={[
            { value: "4", label: "4 Threads (省 CPU)" },
            { value: "6", label: "6 Threads (推荐 / 默认)" },
            { value: "8", label: "8 Threads (高速)" },
            { value: "12", label: "12 Threads (极速)" },
          ]}
          disabled={disabled}
          onChange={(value) => updateLocalStreaming({ threads: Number(value) || 6 })}
        />
      </div>
    </div>
  </>;
}
