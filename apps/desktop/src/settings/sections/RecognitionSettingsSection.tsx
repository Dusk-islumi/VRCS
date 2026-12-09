import { AudioLines, HardDrive, KeyRound, Languages } from "lucide-react";
import { useTranslation } from "react-i18next";

import {
  MANAGED_QWEN_RECOGNITION_SOURCE,
  currentRecognitionProfile,
  currentRecognitionService,
  liveTranslationServiceName,
  recognitionProfiles,
  recognitionServicesForProfile,
  updateRecognitionServiceSettings,
} from "../../providers/recognition-services";
import type {
  ApiProfileView,
  ProviderDefinition,
} from "../../providers/types";
import type { Settings } from "../types";
import { CloudAsrModelFields } from "../../mod/asr/CloudAsrModelFields";
import {
  LocalAsrModelFields,
  LocalStreamingRuntimeRow,
} from "../../mod/asr/LocalStreamingSettings";
import {
  ModRecognitionPanels,
  modRecognitionSourceOptions,
} from "../../mod/asr/ModAsrSettingsSlots";
import {
  coerceLanguagesForLocalEngine,
  isLocalAsrBackend,
  LOCAL_MODEL_SERVICE_SOURCE,
  LOCAL_STREAMING_RECOGNITION_SOURCE,
  localAsrSupportedLanguages,
} from "../../mod/asr/recognition-services";
import { RecognitionLanguagesGroup } from "../recognition/RecognitionLanguageSelect";
import { VadSettings } from "../recognition/VadSettings";
import { recognitionSourceValue } from "../settings-derived";
import type { RecognitionActions, RecognitionModels } from "../settings-types";
import { Select } from "../SettingsControls";
import { CapabilityNotice, usePlatformCapabilities } from "../../core-client/capabilities";

export function RecognitionSettingsSection({
  draft,
  apiProfiles,
  providerDefinitions,
  models,
  actions,
  onManageLocalModels,
  onConfigureModels,
}: {
  draft: Settings;
  apiProfiles: ApiProfileView[];
  providerDefinitions: ProviderDefinition[];
  modelStatus: string;
  models: RecognitionModels;
  actions: RecognitionActions;
  onManageLocalModels?: () => void;
  onConfigureModels?: () => void;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
  const usesManagedQwen = draft.asr.backend === "qwen_local_managed";
  const usesLocalAsr = isLocalAsrBackend(draft.asr.backend);
  const recognitionSource = usesLocalAsr ? LOCAL_MODEL_SERVICE_SOURCE : recognitionSourceValue(draft.asr);
  const sourceOptions = [
    ...modRecognitionSourceOptions(t),
    ...recognitionProfiles(apiProfiles)
      .map((profile) => {
        const providerLabel = profile.provider_display_name;
        return {
          value: profile.id,
          label: profile.name.toLocaleLowerCase() === providerLabel.toLocaleLowerCase()
            ? profile.name
            : `${profile.name} · ${providerLabel}`,
        };
      }),
  ];
  if (!recognitionSource) {
    sourceOptions.unshift({ value: "", label: t("settings.recognition.selectApiProfile") });
  }
  const selectedProfile = usesLocalAsr ? undefined : currentRecognitionProfile(draft.asr, apiProfiles);
  const services = usesLocalAsr ? [] : recognitionServicesForProfile(selectedProfile, providerDefinitions);
  const service = usesLocalAsr
    ? undefined
    : (currentRecognitionService(draft.asr, selectedProfile, providerDefinitions) ?? services[0]);
  const languageMode = usesLocalAsr
    ? "single"
    : (service?.recognition_language_mode ?? (liveTranslationServiceName(service?.id) ? "auto_only" : "single"));
  const languageModel = usesLocalAsr
    ? undefined
    : (service ? (draft.asr.service_settings[service.id]?.model ?? service.models[0] ?? "") : "");
  const supportedLanguages = usesLocalAsr
    ? localAsrSupportedLanguages(draft.asr)
    : service?.recognition_languages;

  const handleSelectLocalService = (nextService: "local_streaming_asr" | "qwen_local_managed") => {
    actions.updateRecognitionSource(
      nextService === "qwen_local_managed"
        ? MANAGED_QWEN_RECOGNITION_SOURCE
        : LOCAL_STREAMING_RECOGNITION_SOURCE,
    );
  };

  const handleSelectStreamingEngine = (engine: string) => {
    const threads = draft.asr.local_streaming?.threads ?? 6;
    actions.updateAsr("local_streaming", { engine, threads });
    const nextSpeakerLangs = coerceLanguagesForLocalEngine(engine, draft.asr.speaker_languages);
    if (JSON.stringify(nextSpeakerLangs) !== JSON.stringify(draft.asr.speaker_languages)) {
      actions.updateAsr("speaker_languages", nextSpeakerLangs);
    }
  };

  return (
    <div className="settings-section settings-section-active recognition-section" id="settings-panel-recognition" role="tabpanel" aria-labelledby="settings-tab-recognition">
      <div className="section-heading">
        <div>
          <AudioLines size={18} />
          <h2>{t("settings.recognition.title")}</h2>
        </div>
        {onConfigureModels ? (
          <button className="secondary-button" type="button" onClick={onConfigureModels}>
            <KeyRound size={15} />
            {t("modSettings.api.configureModels")}
          </button>
        ) : usesLocalAsr && onManageLocalModels ? (
          <button className="secondary-button" type="button" onClick={onManageLocalModels}>
            <HardDrive size={15} />
            {t("settings.modelAssignments.manageLocalModels")}
          </button>
        ) : null}
      </div>
      {usesManagedQwen && <CapabilityNotice capability={core?.inference.qwen_cpu} />}
      <div className="recognition-config">
        <div className="recognition-config-row recognition-source-row">
          <div className="recognition-config-title">
            <Languages size={17} />
            <span><strong>{t("modAsr.providerLabel")}</strong></span>
          </div>
          <div className="recognition-config-fields">
            <Select
              label={t("modAsr.providerLabel")}
              hideLabel
              value={recognitionSource}
              options={sourceOptions}
              disabled={false}
              onChange={(value) => { if (value) actions.updateRecognitionSource(value); }}
            />
          </div>
        </div>

        <div className="recognition-config-row">
          <div className="recognition-config-title">
            <HardDrive size={17} />
            <span><strong>{t("modAsr.recognitionModelSection")}</strong></span>
          </div>
          <div className="recognition-config-fields">
            {usesLocalAsr ? (
              <LocalAsrModelFields
                asr={draft.asr}
                qwenModels={models.qwen}
                qwenReady={models.qwenReady}
                qwenRuntime={models.qwenRuntime}
                disabled={false}
                onSelectLocalService={handleSelectLocalService}
                onSelectStreamingEngine={handleSelectStreamingEngine}
                onUpdateManagedQwen={actions.updateManagedQwen}
                onDownloadQwenRuntime={actions.downloadQwenRuntime}
                onCancelQwenRuntimeDownload={actions.cancelQwenRuntimeDownload}
              />
            ) : (
              <CloudAsrModelFields
                asr={draft.asr}
                apiProfiles={apiProfiles}
                providerDefinitions={providerDefinitions}
                disabled={false}
                onSelectService={actions.updateRecognitionService}
                onUpdateServiceSettings={(serviceId, patch) => {
                  const next = updateRecognitionServiceSettings(draft.asr, serviceId, patch);
                  actions.updateAsr("service_settings", next.service_settings);
                }}
              />
            )}
          </div>
        </div>

        {usesLocalAsr && (
          <LocalStreamingRuntimeRow
            asr={draft.asr}
            qwenRuntime={models.qwenRuntime}
            globalGpuPreference={draft.local_inference?.gpu_preference ?? "auto"}
            disabled={usesManagedQwen ? !core?.inference.qwen_cpu.supported : false}
            onUpdateThreads={(threads) => actions.updateAsr("local_streaming", {
              engine: draft.asr.local_streaming?.engine ?? "sensevoice_small",
              threads,
            })}
            onUpdateQwenDevice={(device) => actions.updateManagedQwen("device", device)}
            onUpdateQwenGpuDevice={(gpuDevice) => actions.updateManagedQwen("gpu_device", gpuDevice)}
          />
        )}

        <div className="recognition-config-row">
          <div className="recognition-config-title">
            <Languages size={17} />
            <span><strong>{t("settings.recognition.recognitionLanguage")}</strong></span>
          </div>
          <div className="recognition-config-fields">
            <RecognitionLanguagesGroup
              speakerLanguages={draft.asr.speaker_languages}
              microphoneLanguages={draft.asr.microphone_languages}
              mode={languageMode}
              model={languageModel}
              disabled={usesManagedQwen ? !core?.inference.qwen_cpu.supported : false}
              supportedLanguages={supportedLanguages}
              onChangeSpeaker={(value) => actions.updateAsr("speaker_languages", value)}
              onChangeMicrophone={(value) => actions.updateAsr("microphone_languages", value)}
            />
          </div>
        </div>

        <ModRecognitionPanels
          draft={draft}
          apiProfiles={apiProfiles}
          providerDefinitions={providerDefinitions}
          models={models}
          actions={actions}
        />

        <VadSettings
          vad={draft.vad}
          backend={draft.asr.backend}
          service={service}
          disabled={false}
          onUpdate={actions.updateVad}
        />
      </div>
    </div>
  );
}
