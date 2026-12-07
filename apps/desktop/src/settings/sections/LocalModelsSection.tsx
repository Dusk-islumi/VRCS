import { AudioLines, Boxes, Cpu, Languages, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";

import type {
  ApplySettings,
  RecognitionActions,
  RecognitionModels,
  SaveState,
} from "../settings-types";
import type { Settings } from "../types";
import { LocalStreamingModelsPanel } from "../../mod/asr/LocalStreamingModelsPanel";
import { LOCAL_STREAMING_RECOGNITION_SOURCE } from "../../mod/asr/recognition-services";
import { LocalSpeakerModelPanel } from "../../mod/speakers/LocalSpeakerModelPanel";
import { LocalEngineTranslationModels } from "../../mod/translation/LocalEngineTranslationModels";
import { translationModelSelection } from "../model-selection";
import { OcrModelManagerPanel } from "../ocr/OcrModelManagerPanel";
import { CustomLocalModelsPanel } from "../local-llama/CustomLocalModelsPanel";
import { LlamaRuntimePanel } from "../local-llama/LlamaRuntimePanel";
import { ModelDirectorySetting } from "../recognition/ModelDirectorySetting";
import { ModelManagerPanel } from "../recognition/ModelManagerPanel";
import { LocalTranslationPanel } from "../translation/LocalTranslationPanel";
import { CapabilitySection, usePlatformCapabilities } from "../../core-client/capabilities";
import { Select } from "../SettingsControls";
import { buildGpuSelectOptions, useLocalGpuInventory } from "../local-gpu";

export function LocalModelsSection({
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
  const globalGpuPreference = settings.local_inference?.gpu_preference ?? "auto";
  const allKnownGpus = gpuInventory.vulkan.length > 0 ? gpuInventory.vulkan : gpuInventory.directml;
  const qwenDownloading = models.qwen.some((model) =>
    model.status === "downloading" || model.status === "verifying");
  const runtimeInstalling = models.qwenRuntime?.installation
    && ["downloading", "verifying"].includes(models.qwenRuntime.installation.status);
  const selectedStreamingEngine =
    settings.asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
      ? (settings.asr.local_streaming?.engine ?? "sensevoice_small")
      : null;

  return (
    <div className="model-assignments-section local-models-section settings-section-active">
      <div className="local-model-category global-model-directory">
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
        <div className="local-model-category">
          <section className="model-section" aria-labelledby="local-gpu-heading">
            <div className="section-heading">
              <div>
                <Cpu size={18} />
                <h3 id="local-gpu-heading">{t("settings.localGpu.title")}</h3>
              </div>
              <button
                className="secondary-button"
                type="button"
                disabled={disabled || gpuLoading}
                onClick={() => void refreshGpus(true)}
              >
                <RefreshCw size={14} className={gpuLoading ? "spinning" : undefined} />
                {t("common.refresh")}
              </button>
            </div>
            <div className="local-gpu-select-row">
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
            </div>
          </section>
        </div>
      )}

      <div className="local-model-category">
        <CapabilitySection capability={core?.inference.local_llama ?? core?.inference.qwen_cpu}>
          <LlamaRuntimePanel
            runtime={models.qwenRuntime}
            locale={locale}
            disabled={disabled}
            onDownload={actions.downloadQwenRuntime}
            onCancelDownload={actions.cancelQwenRuntimeDownload}
          />
        </CapabilitySection>
      </div>

      <div className="local-model-category mod-local-model-category" aria-labelledby="local-speech-models-heading">
        <div className="section-heading">
          <div>
            <AudioLines size={18} />
            <h3 id="local-speech-models-heading">{t("modModels.sections.speechModels")}</h3>
          </div>
        </div>
        <div className="mod-local-model-category-stack">
          <LocalStreamingModelsPanel
            locale={locale}
            disabled={disabled}
            selectedEngine={selectedStreamingEngine}
            embedded
          />
          <CapabilitySection capability={core?.inference.qwen_cpu}>
            <ModelManagerPanel
              qwen={{
                models: models.qwen,
                ready: models.qwenReady,
                message: models.qwenMessage,
                selectedId: settings.asr.backend === "qwen_local_managed"
                  ? settings.asr.managed_qwen.package_id
                  : null,
                onDownload: actions.downloadQwenModel,
                onCancel: actions.cancelQwenDownload,
                onRemove: actions.removeQwenModel,
              }}
              locale={locale}
              disabled={disabled}
              directoryText={models.directoryText}
              saveState={saveState}
              onSetDirectoryText={actions.setModelDirectoryText}
              onUpdateDirectory={actions.updateModelDirectory}
              onChooseDirectory={actions.chooseModelDirectory}
              showDirectory={false}
              embedded
            />
          </CapabilitySection>
        </div>
      </div>

      <div className="local-model-category mod-local-model-category" aria-labelledby="local-translation-models-heading">
        <div className="section-heading">
          <div>
            <Languages size={18} />
            <h3 id="local-translation-models-heading">{t("modModels.sections.translationModels")}</h3>
          </div>
        </div>
        <div className="mod-local-model-category-stack">
          <CapabilitySection capability={core?.inference.local_translation}>
            <LocalTranslationPanel
              locale={locale}
              disabled={disabled}
              runtimeUpdateAvailable={Boolean(models.qwenRuntime?.installation.update_available)}
              hideRuntimeRow
              runtimeAvailable={Boolean(models.qwenRuntime?.available)}
              localTranslation={settings.local_translation}
              globalGpuPreference={globalGpuPreference}
              onUpdateLocalTranslation={applySettings
                ? (local_translation) => applySettings((current) => ({ ...current, local_translation }))
                : undefined}
              embedded
            />
          </CapabilitySection>
          <LocalEngineTranslationModels
            locale={locale}
            disabled={disabled}
            activeModelId={
              translationModelSelection(settings).backend === "opus_mt_local"
                ? translationModelSelection(settings).model
                : null
            }
            embedded
          />
        </div>
      </div>

      <div className="local-model-category">
        <CapabilitySection capability={core?.inference.local_llama}>
          <CustomLocalModelsPanel
            locale={locale}
            disabled={disabled}
            hideRuntimeRow
            runtimeAvailable={Boolean(models.qwenRuntime?.available)}
          />
        </CapabilitySection>
      </div>

      <div className="local-model-category mod-local-model-category" aria-labelledby="local-other-models-heading">
        <div className="section-heading">
          <div>
            <Boxes size={18} />
            <h3 id="local-other-models-heading">{t("modModels.sections.otherModels")}</h3>
          </div>
        </div>
        <div className="mod-local-model-category-stack">
          <OcrModelManagerPanel locale={locale} disabled={disabled} embedded />
          <LocalSpeakerModelPanel locale={locale} disabled={disabled} embedded />
        </div>
      </div>
    </div>
  );
}
