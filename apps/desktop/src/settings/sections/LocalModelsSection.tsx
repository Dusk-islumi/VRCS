import { AudioLines, Boxes, Languages } from "lucide-react";
import { useTranslation } from "react-i18next";

import type {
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
import { ModelDirectorySetting } from "../recognition/ModelDirectorySetting";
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
}: {
  settings: Settings;
  locale: string;
  disabled: boolean;
  saveState: SaveState;
  models: RecognitionModels;
  actions: RecognitionActions;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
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
              runtime={models.qwenRuntime}
              onDownloadRuntime={actions.downloadQwenRuntime}
              onCancelRuntimeDownload={actions.cancelQwenRuntimeDownload}
              showInstalledRuntime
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
