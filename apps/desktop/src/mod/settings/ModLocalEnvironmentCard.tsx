import { useEffect, useId, useRef, useState } from "react";
import { ChevronDown, RefreshCw, SlidersHorizontal } from "lucide-react";
import { useTranslation } from "react-i18next";

import { CapabilitySection, usePlatformCapabilities } from "../../core-client/capabilities";
import {
  buildGpuSelectOptions,
  FOLLOW_GLOBAL_GPU_VALUE,
  formatGpuPreferenceLabel,
  useLocalGpuInventory,
} from "../../settings/local-gpu";
import { LlamaRuntimePanel } from "../../settings/local-llama/LlamaRuntimePanel";
import { ModelDirectorySetting } from "../../settings/recognition/ModelDirectorySetting";
import { Select } from "../../settings/SettingsControls";
import type {
  ApplySettings,
  RecognitionActions,
  RecognitionModels,
  SaveState,
} from "../../settings/settings-types";
import type { Settings } from "../../settings/types";
import { resolveLocalRuntimeSummary } from "./local-models-layout";

export {
  MOD_LOCAL_MODELS_TABS,
  resolveLocalRuntimeSummary,
  type LocalEnvironmentRuntimeSummary,
  type LocalRuntimeSummaryKind,
  type ModLocalModelsTab,
} from "./local-models-layout";

export function ModLocalEnvironmentCard({
  settings,
  locale,
  disabled,
  saveState,
  models,
  actions,
  applySettings,
}: {
  settings: Settings;
  locale: string;
  disabled: boolean;
  saveState: SaveState;
  models: RecognitionModels;
  actions: RecognitionActions;
  applySettings?: ApplySettings;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
  const { inventory: gpuInventory, loading: gpuLoading, refresh: refreshGpus } = useLocalGpuInventory();
  const bodyId = useId();

  const runtimeSummary = resolveLocalRuntimeSummary(models.qwenRuntime);
  const [expanded, setExpanded] = useState<boolean>(() => runtimeSummary.needsAttention);
  const prevNeedsAttentionRef = useRef<boolean>(runtimeSummary.needsAttention);

  useEffect(() => {
    const prev = prevNeedsAttentionRef.current;
    prevNeedsAttentionRef.current = runtimeSummary.needsAttention;
    if (!prev && runtimeSummary.needsAttention) {
      setExpanded(true);
    }
  }, [runtimeSummary.needsAttention]);

  const globalGpuPreference = settings.local_inference?.gpu_preference ?? "auto";
  const allKnownGpus = gpuInventory.vulkan.length > 0 ? gpuInventory.vulkan : gpuInventory.directml;
  const qwenDownloading = models.qwen.some((model) =>
    model.status === "downloading" || model.status === "verifying");
  const runtimeInstalling = runtimeSummary.kind === "installing";
  const localTranslation = settings.local_translation;

  const runtimeBadgeLabel = (() => {
    switch (runtimeSummary.kind) {
      case "installed":
        return t("modModels.environment.runtimeInstalled");
      case "installing":
        return t("modModels.environment.runtimeInstalling", {
          percent: runtimeSummary.progressPercent ?? 0,
        });
      case "updateAvailable":
        return t("modModels.environment.runtimeUpdateAvailable");
      case "missing":
        return t("modModels.environment.runtimeMissing");
      case "error":
        return t("modModels.environment.runtimeError");
      case "unsupported":
        return t("modModels.environment.runtimeUnsupported");
      default:
        return t("modModels.environment.runtimeChecking");
    }
  })();

  const runtimeBadgeTone = runtimeSummary.kind === "installed"
    ? "is-ok"
    : runtimeSummary.needsAttention
      ? "is-warn"
      : "";

  const gpuSummaryLabel = t("modModels.environment.gpuSummary", {
    device: formatGpuPreferenceLabel(globalGpuPreference, t),
  });

  const plamoSummaryLabel = localTranslation && localTranslation.device !== "auto"
    ? t("modModels.environment.plamoSummary", {
        device: localTranslation.device === "gpu" ? "GPU" : "CPU",
      })
    : null;

  return (
    <section
      className="local-model-category mod-local-env-card"
      data-expanded={expanded ? "true" : "false"}
      aria-labelledby="mod-local-env-heading"
    >
      <button
        type="button"
        className="mod-collapsible-trigger mod-local-env-trigger"
        aria-expanded={expanded}
        aria-controls={bodyId}
        onClick={() => setExpanded((current) => !current)}
      >
        <span className="mod-collapsible-title mod-local-env-title">
          <SlidersHorizontal size={17} aria-hidden="true" />
          <h3 id="mod-local-env-heading">{t("modModels.environment.title")}</h3>
          <span className="mod-local-env-summary-pills">
            <span className={`mod-collapsible-badge mod-local-env-pill ${runtimeBadgeTone}`.trim()}>
              {runtimeBadgeLabel}
            </span>
            <span className="mod-collapsible-badge mod-local-env-pill">
              {gpuSummaryLabel}
            </span>
            {plamoSummaryLabel && (
              <span className="mod-collapsible-badge mod-local-env-pill">
                {plamoSummaryLabel}
              </span>
            )}
          </span>
        </span>
        <ChevronDown
          size={16}
          className={`mod-collapsible-chevron${expanded ? " expanded" : ""}`}
          aria-hidden="true"
        />
      </button>

      {expanded && (
        <div id={bodyId} className="mod-local-env-body">
          <div className="mod-local-env-block global-model-directory">
            <ModelDirectorySetting
              directoryText={models.directoryText}
              saveState={saveState}
              disabled={disabled}
              busy={Boolean(qwenDownloading || runtimeInstalling)}
              title={t("settings.modelAssignments.globalModelDirectory")}
              description={t("settings.modelAssignments.globalModelDirectoryDescription")}
              onSetDirectoryText={actions.setModelDirectoryText}
              onUpdateDirectory={actions.updateModelDirectory}
              onChooseDirectory={actions.chooseModelDirectory}
            />
          </div>

          {applySettings && (
            <div className="mod-local-env-block">
              <div className="mod-local-env-subhead">
                <strong>{t("modModels.environment.gpuSectionTitle")}</strong>
                <button
                  className="secondary-button mod-local-env-refresh-btn"
                  type="button"
                  disabled={disabled || gpuLoading}
                  onClick={() => void refreshGpus(true)}
                >
                  <RefreshCw size={13} className={gpuLoading ? "spinning" : undefined} />
                  {t("common.refresh")}
                </button>
              </div>
              <div className="mod-local-env-gpu-grid">
                <Select
                  label={t("settings.localGpu.defaultDevice")}
                  value={globalGpuPreference}
                  options={buildGpuSelectOptions(allKnownGpus, t, { currentValue: globalGpuPreference })}
                  disabled={disabled}
                  onChange={(gpu_preference) => applySettings((current) => ({
                    ...current,
                    local_inference: { ...current.local_inference, gpu_preference },
                  }))}
                />
                {localTranslation && (
                  <Select
                    label={t("modModels.environment.plamoDevice")}
                    value={localTranslation.device}
                    options={[
                      { value: "auto", label: t("common.autoSelect") },
                      ...(gpuInventory.vulkan.length > 0 ? [{ value: "gpu", label: "GPU (Vulkan)" }] : []),
                      ...(localTranslation.device === "gpu" && gpuInventory.vulkan.length === 0
                        ? [{ value: "gpu", label: `GPU (Vulkan) · ${t("common.unavailable")}` }]
                        : []),
                      { value: "cpu", label: "CPU" },
                    ]}
                    disabled={disabled}
                    onChange={(value) => applySettings((current) => ({
                      ...current,
                      local_translation: {
                        ...current.local_translation,
                        device: value as Settings["local_translation"]["device"],
                      },
                    }))}
                  />
                )}
                {localTranslation && localTranslation.device !== "cpu" && (
                  <Select
                    label={t("modModels.environment.plamoTargetGpu")}
                    value={localTranslation.gpu_device ?? FOLLOW_GLOBAL_GPU_VALUE}
                    options={buildGpuSelectOptions(gpuInventory.vulkan, t, {
                      includeFollowGlobal: true,
                      globalPreference: globalGpuPreference,
                      currentValue: localTranslation.gpu_device,
                    })}
                    disabled={disabled}
                    onChange={(value) => applySettings((current) => ({
                      ...current,
                      local_translation: {
                        ...current.local_translation,
                        gpu_device: value === FOLLOW_GLOBAL_GPU_VALUE ? null : value,
                      },
                    }))}
                  />
                )}
              </div>
            </div>
          )}

          <div className="mod-local-env-block">
            <div className="mod-local-env-subhead">
              <strong>{t("settings.localLlama.runtimeSectionTitle")}</strong>
            </div>
            <CapabilitySection capability={core?.inference.local_llama ?? core?.inference.qwen_cpu}>
              <LlamaRuntimePanel
                runtime={models.qwenRuntime}
                locale={locale}
                disabled={disabled}
                onDownload={actions.downloadQwenRuntime}
                onCancelDownload={actions.cancelQwenRuntimeDownload}
                embedded
              />
            </CapabilitySection>
          </div>
        </div>
      )}
    </section>
  );
}
