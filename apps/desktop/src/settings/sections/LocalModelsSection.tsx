import { useState } from "react";
import { AudioLines, Boxes, Cpu, Languages, Layers2 } from "lucide-react";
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
import {
  MOD_LOCAL_MODELS_TABS,
  ModLocalEnvironmentCard,
  type ModLocalModelsTab,
} from "../../mod/settings/ModLocalEnvironmentCard";
import { LocalSpeakerModelPanel } from "../../mod/speakers/LocalSpeakerModelPanel";
import { LocalEngineTranslationModels } from "../../mod/translation/LocalEngineTranslationModels";
import { translationModelSelection } from "../model-selection";
import { OcrModelManagerPanel } from "../ocr/OcrModelManagerPanel";
import { CustomLocalModelsPanel } from "../local-llama/CustomLocalModelsPanel";
import { ModelManagerPanel } from "../recognition/ModelManagerPanel";
import { LocalTranslationPanel } from "../translation/LocalTranslationPanel";
import { CapabilitySection, usePlatformCapabilities } from "../../core-client/capabilities";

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
  const [activeTab, setActiveTab] = useState<ModLocalModelsTab>("speech");

  const selectedStreamingEngine =
    settings.asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
      ? (settings.asr.local_streaming?.engine ?? "sensevoice_small")
      : null;

  const activeTranslationSelection = translationModelSelection(settings);

  const tabMeta: Record<ModLocalModelsTab, { label: string; icon: typeof AudioLines }> = {
    speech: { label: t("modModels.tabs.speech"), icon: AudioLines },
    translation: { label: t("modModels.tabs.translation"), icon: Languages },
    custom: { label: t("modModels.tabs.custom"), icon: Cpu },
    other: { label: t("modModels.tabs.other"), icon: Boxes },
  };

  return (
    <div className="model-assignments-section local-models-section settings-section-active">
      <ModLocalEnvironmentCard
        settings={settings}
        locale={locale}
        disabled={disabled}
        saveState={saveState}
        models={models}
        actions={actions}
        applySettings={applySettings}
      />

      <section
        className="local-model-category mod-local-models-manager"
        aria-labelledby="mod-local-models-manager-heading"
      >
        <div className="mod-local-models-manager-header">
          <div className="mod-local-models-manager-title">
            <Layers2 size={17} aria-hidden="true" />
            <h3 id="mod-local-models-manager-heading">{t("modModels.managerTitle")}</h3>
          </div>
          <div
            className="theme-toggle-group mod-local-models-tabs"
            role="tablist"
            aria-label={t("modModels.managerTitle")}
          >
            {MOD_LOCAL_MODELS_TABS.map((tab) => {
              const Icon = tabMeta[tab].icon;
              const active = activeTab === tab;
              return (
                <button
                  key={tab}
                  id={`local-models-tab-${tab}`}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  aria-controls={`local-models-panel-${tab}`}
                  className={active ? "active" : ""}
                  onClick={() => setActiveTab(tab)}
                >
                  <Icon size={14} aria-hidden="true" />
                  <span>{tabMeta[tab].label}</span>
                </button>
              );
            })}
          </div>
        </div>

        {activeTab === "speech" && (
          <div
            id="local-models-panel-speech"
            role="tabpanel"
            aria-labelledby="local-models-tab-speech"
            className="mod-local-models-unified-list"
          >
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
        )}

        {activeTab === "translation" && (
          <div
            id="local-models-panel-translation"
            role="tabpanel"
            aria-labelledby="local-models-tab-translation"
            className="mod-local-models-unified-list"
          >
            <CapabilitySection capability={core?.inference.local_translation}>
              <LocalTranslationPanel
                locale={locale}
                disabled={disabled}
                runtimeUpdateAvailable={Boolean(models.qwenRuntime?.installation.update_available)}
                hideRuntimeRow
                runtimeAvailable={Boolean(models.qwenRuntime?.available)}
                isSelected={activeTranslationSelection.backend === "plamo_local"}
                embedded
              />
            </CapabilitySection>
            <LocalEngineTranslationModels
              locale={locale}
              disabled={disabled}
              activeModelId={
                activeTranslationSelection.backend === "opus_mt_local"
                  ? activeTranslationSelection.model
                  : null
              }
              embedded
            />
          </div>
        )}

        {activeTab === "custom" && (
          <div
            id="local-models-panel-custom"
            role="tabpanel"
            aria-labelledby="local-models-tab-custom"
            className="mod-local-models-unified-list"
          >
            <CapabilitySection capability={core?.inference.local_llama}>
              <CustomLocalModelsPanel
                locale={locale}
                disabled={disabled}
                hideRuntimeRow
                runtimeAvailable={Boolean(models.qwenRuntime?.available)}
                embedded
              />
            </CapabilitySection>
          </div>
        )}

        {activeTab === "other" && (
          <div
            id="local-models-panel-other"
            role="tabpanel"
            aria-labelledby="local-models-tab-other"
            className="mod-local-models-unified-list"
          >
            <OcrModelManagerPanel locale={locale} disabled={disabled} embedded />
            <LocalSpeakerModelPanel locale={locale} disabled={disabled} embedded />
          </div>
        )}
      </section>
    </div>
  );
}
