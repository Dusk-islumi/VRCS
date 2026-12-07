import { useCallback, useEffect, useState } from "react";
import { Cpu, HardDrive } from "lucide-react";
import { useTranslation } from "react-i18next";

import { usePlatformCapabilities } from "../../core-client/capabilities";
import { managedQwenModelLabel } from "../../providers/recognition-services";
import type { AsrSettings, QwenModelRecord, QwenRuntimeStatus } from "../../providers/types";
import { InlineAlert } from "../../shared/ui/InlineAlert";
import { QwenRuntimePanel } from "../../settings/recognition/ManagedQwenSettings";
import { Select } from "../../settings/SettingsControls";
import {
  buildGpuSelectOptions,
  FOLLOW_GLOBAL_GPU_VALUE,
  useLocalGpuInventory,
} from "../../settings/local-gpu";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import {
  LOCAL_ASR_CATALOG,
  LOCAL_STREAMING_RECOGNITION_SOURCE,
} from "./recognition-services";

export function LocalAsrModelFields({
  asr,
  qwenModels,
  qwenReady,
  qwenRuntime,
  disabled,
  onSelectLocalService,
  onSelectStreamingEngine,
  onUpdateManagedQwen,
  onDownloadQwenRuntime,
  onCancelQwenRuntimeDownload,
}: {
  asr: Pick<AsrSettings, "backend" | "local_streaming" | "managed_qwen" | "speaker_languages">;
  qwenModels: QwenModelRecord[];
  qwenReady: boolean;
  qwenRuntime: QwenRuntimeStatus | null;
  disabled: boolean;
  onSelectLocalService: (service: "local_streaming_asr" | "qwen_local_managed") => void;
  onSelectStreamingEngine: (engine: string) => void;
  onUpdateManagedQwen: <K extends keyof AsrSettings["managed_qwen"]>(
    key: K,
    value: AsrSettings["managed_qwen"][K],
  ) => void;
  onDownloadQwenRuntime?: () => Promise<void>;
  onCancelQwenRuntimeDownload?: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
  const [models, setModels] = useState<LocalEngineModel[]>([]);

  const isQwen = asr.backend === "qwen_local_managed";
  const qwenSupported = core?.inference.qwen_cpu.supported ?? true;

  const loadModels = useCallback(async () => {
    try {
      const resp = await localEngineApi.models();
      setModels(resp.models.filter((item) => item.kind === "asr"));
    } catch {
      // Keep catalog defaults if local engine is still starting
    }
  }, []);

  const anyBusy = models.some((m) => m.status === "downloading" || m.status === "verifying");

  useEffect(() => {
    if (isQwen) return;
    let cancelled = false;
    void loadModels();
    const timer = window.setInterval(() => {
      if (!cancelled && anyBusy) {
        void loadModels();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [anyBusy, isQwen, loadModels]);

  const currentStreaming = asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 };
  const selectedEngine = currentStreaming.engine || "sensevoice_small";

  const statusLabel = (status?: LocalEngineModel["status"]) => {
    if (!status) return "";
    if (status === "installed") return t("settings.recognition.qwenStatus.installed");
    if (status === "downloading") return t("settings.recognition.qwenStatus.downloading");
    if (status === "verifying") return t("settings.recognition.qwenStatus.verifying");
    if (status === "error") return t("settings.recognition.qwenStatus.error");
    return t("settings.recognition.qwenStatus.not_downloaded");
  };

  const serviceOptions = [
    {
      value: LOCAL_STREAMING_RECOGNITION_SOURCE,
      label: t("modAsr.localStreamingService"),
    },
    {
      value: "qwen_local_managed",
      label: t("modAsr.managedQwenService"),
      disabled: !qwenSupported,
      description: !qwenSupported ? t("platform.qwen_unavailable") : undefined,
    },
  ];

  const streamingOptions = LOCAL_ASR_CATALOG.map((item) => {
    const rec = models.find((m) => m.id === item.id);
    const suffix = rec ? ` · ${statusLabel(rec.status)}` : "";
    return { value: item.id, label: `${rec?.name ?? item.name}${suffix}` };
  });

  const qwenInstallation = qwenRuntime?.installation;
  const qwenInstalling = qwenInstallation?.status === "downloading" || qwenInstallation?.status === "verifying";

  return (
    <>
      <Select
        label={t("modAsr.recognitionService")}
        value={isQwen ? "qwen_local_managed" : LOCAL_STREAMING_RECOGNITION_SOURCE}
        options={serviceOptions}
        disabled={disabled}
        onChange={(value) => {
          if (value === "qwen_local_managed" || value === LOCAL_STREAMING_RECOGNITION_SOURCE) {
            onSelectLocalService(value);
          }
        }}
      />

      {isQwen ? (
        <>
          {qwenRuntime && !qwenRuntime.available && qwenInstallation && (
            onDownloadQwenRuntime && onCancelQwenRuntimeDownload ? (
              <QwenRuntimePanel
                runtime={qwenRuntime}
                disabled={disabled || !qwenSupported}
                onDownload={onDownloadQwenRuntime}
                onCancelDownload={onCancelQwenRuntimeDownload}
              />
            ) : (
              <p className="settings-field-note local-model-runtime-note" role="status">
                {qwenInstalling
                  ? t(`settings.recognition.qwenStatus.${qwenInstallation.status}`)
                  : t("settings.recognition.qwenRuntimeMissing")}
              </p>
            )
          )}
          <Select
            label={t("settings.recognition.model")}
            value={asr.managed_qwen.package_id}
            options={[
              ...(!asr.managed_qwen.package_id
                ? [{ value: "", label: t("settings.recognition.modelStatus.notSelected") }]
                : []),
              ...(qwenModels.length
                ? qwenModels.map((model) => ({
                    value: model.id,
                    label: `${managedQwenModelLabel(model.id)} · ${t(`settings.recognition.qwenStatus.${model.status}`)}`,
                  }))
                : asr.managed_qwen.package_id
                  ? [{ value: asr.managed_qwen.package_id, label: managedQwenModelLabel(asr.managed_qwen.package_id) }]
                  : []),
            ]}
            disabled={disabled || !qwenSupported || !qwenReady}
            onChange={(value) => onUpdateManagedQwen("package_id", value)}
          />
          <p className="settings-field-note mod-asr-context-unsupported">
            {t("modAsr.contextUnsupportedNote")}
          </p>
        </>
      ) : (
        <>
          <Select
            label={t("settings.recognition.model")}
            value={selectedEngine}
            options={streamingOptions}
            disabled={disabled}
            onChange={onSelectStreamingEngine}
          />
          <p className="settings-field-note mod-asr-context-unsupported">
            {t("modAsr.contextUnsupportedNote")}
          </p>
        </>
      )}
    </>
  );
}

export function LocalAsrRuntimeFields({
  asr,
  qwenRuntime,
  globalGpuPreference = "auto",
  disabled,
  onUpdateThreads,
  onUpdateQwenDevice,
  onUpdateQwenGpuDevice,
}: {
  asr: Pick<AsrSettings, "backend" | "local_streaming" | "managed_qwen">;
  qwenRuntime: QwenRuntimeStatus | null;
  globalGpuPreference?: string;
  disabled: boolean;
  onUpdateThreads: (threads: number) => void;
  onUpdateQwenDevice: (device: "auto" | "cpu" | "gpu") => void;
  onUpdateQwenGpuDevice?: (gpuDevice: string | null) => void;
}) {
  const { t } = useTranslation();
  const { inventory: gpuInventory } = useLocalGpuInventory();
  const isQwen = asr.backend === "qwen_local_managed";
  const threads = asr.local_streaming?.threads || 6;

  if (isQwen) {
    const hasVulkanGpu = Boolean(qwenRuntime?.gpu_devices.length || gpuInventory.vulkan.length);
    const gpuDeviceValue = asr.managed_qwen.gpu_device ?? FOLLOW_GLOBAL_GPU_VALUE;
    return (
      <>
        <Select
          label={t("settings.recognition.device")}
          value={asr.managed_qwen.device}
          options={[
            { value: "auto", label: t("common.autoSelect") },
            { value: "cpu", label: "CPU" },
            ...(hasVulkanGpu ? [{ value: "gpu", label: "GPU (Vulkan)" }] : []),
            ...(asr.managed_qwen.device === "gpu" && !hasVulkanGpu
              ? [{ value: "gpu", label: `GPU (Vulkan) · ${t("common.unavailable")}` }]
              : []),
          ]}
          disabled={disabled}
          onChange={(value) => onUpdateQwenDevice(value as "auto" | "cpu" | "gpu")}
        />
        {onUpdateQwenGpuDevice && asr.managed_qwen.device !== "cpu" && (
          <Select
            label={t("settings.localGpu.targetGpu")}
            value={gpuDeviceValue}
            options={buildGpuSelectOptions(gpuInventory.vulkan, t, {
              includeFollowGlobal: true,
              globalPreference: globalGpuPreference,
              currentValue: asr.managed_qwen.gpu_device,
            })}
            disabled={disabled}
            onChange={(value) => onUpdateQwenGpuDevice(
              value === FOLLOW_GLOBAL_GPU_VALUE ? null : value,
            )}
          />
        )}
        {qwenRuntime?.status === "ready" && qwenRuntime.device === "gpu" && qwenRuntime.device_name && (
          <p className="model-manager-feedback" role="status">
            {t("settings.localGpu.activeDevice", { device: `GPU (Vulkan) · ${qwenRuntime.device_name}` })}
          </p>
        )}
        {qwenRuntime?.fallback && (
          <p className="model-manager-feedback" role="status">
            {t("settings.recognition.qwenCpuFallback")}
          </p>
        )}
        {qwenRuntime?.error && (
          <InlineAlert tone="error" compact className="model-error">
            {qwenRuntime.error}
          </InlineAlert>
        )}
      </>
    );
  }

  return (
    <>
      <div className="field">
        <span>{t("settings.recognition.device")}</span>
        <div className="mod-asr-device-readonly">
          <Cpu size={14} aria-hidden="true" />
          <span>{t("modAsr.localStreamingDeviceCpu")}</span>
        </div>
      </div>
      <Select
        label={t("settings.recognition.localStreamingThreads")}
        value={String(threads)}
        options={[
          { value: "4", label: t("modAsr.threadsOption4") },
          { value: "6", label: t("modAsr.threadsOption6") },
          { value: "8", label: t("modAsr.threadsOption8") },
          { value: "12", label: t("modAsr.threadsOption12") },
        ]}
        disabled={disabled}
        onChange={(value) => onUpdateThreads(Number(value) || 6)}
      />
    </>
  );
}

export function LocalStreamingRuntimeRow({
  asr,
  qwenRuntime,
  globalGpuPreference = "auto",
  disabled,
  onUpdateThreads,
  onUpdateQwenDevice,
  onUpdateQwenGpuDevice,
}: {
  asr: Pick<AsrSettings, "backend" | "local_streaming" | "managed_qwen">;
  qwenRuntime: QwenRuntimeStatus | null;
  globalGpuPreference?: string;
  disabled: boolean;
  onUpdateThreads: (threads: number) => void;
  onUpdateQwenDevice: (device: "auto" | "cpu" | "gpu") => void;
  onUpdateQwenGpuDevice?: (gpuDevice: string | null) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="recognition-config-row">
      <div className="recognition-config-title">
        <HardDrive size={17} />
        <span><strong>{t("settings.recognition.execution")}</strong></span>
      </div>
      <div className="recognition-config-fields">
        <LocalAsrRuntimeFields
          asr={asr}
          qwenRuntime={qwenRuntime}
          globalGpuPreference={globalGpuPreference}
          disabled={disabled}
          onUpdateThreads={onUpdateThreads}
          onUpdateQwenDevice={onUpdateQwenDevice}
          onUpdateQwenGpuDevice={onUpdateQwenGpuDevice}
        />
      </div>
    </div>
  );
}
