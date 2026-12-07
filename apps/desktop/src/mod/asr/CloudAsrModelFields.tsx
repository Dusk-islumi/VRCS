import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { providersApi } from "../../providers/api";
import {
  currentRecognitionProfile,
  currentRecognitionService,
  liveTranslationServiceName,
  recognitionServicesForProfile,
} from "../../providers/recognition-services";
import type {
  ApiProfileView,
  AsrSettings,
  ProviderDefinition,
} from "../../providers/types";
import { EditableDropdownField } from "../../shared/ui/DropdownField";
import { Select } from "../../settings/SettingsControls";
import { RecognitionContextField } from "./RecognitionContextField";

export function CloudAsrModelFields({
  asr,
  apiProfiles,
  providerDefinitions,
  disabled,
  onSelectService,
  onUpdateServiceSettings,
}: {
  asr: Pick<AsrSettings, "backend" | "active_profile_id" | "service_settings">;
  apiProfiles: ApiProfileView[];
  providerDefinitions: ProviderDefinition[];
  disabled: boolean;
  onSelectService: (serviceId: string) => void;
  onUpdateServiceSettings: (serviceId: string, update: Partial<{ model: string; context: string }>) => void;
}) {
  const { t } = useTranslation();
  const selectedProfile = currentRecognitionProfile(asr as AsrSettings, apiProfiles);
  const services = recognitionServicesForProfile(selectedProfile, providerDefinitions);
  const service = currentRecognitionService(asr as AsrSettings, selectedProfile, providerDefinitions)
    ?? services[0];
  const serviceSettings = service
    ? asr.service_settings[service.id] ?? { model: service.models[0] ?? "", context: "" }
    : { model: "", context: "" };
  const [discoveredModels, setDiscoveredModels] = useState<string[]>([]);
  const [modelsLoading, setModelsLoading] = useState(false);

  useEffect(() => {
    if (!selectedProfile || !service?.model_listing) {
      setDiscoveredModels([]);
      setModelsLoading(false);
      return;
    }
    let cancelled = false;
    setDiscoveredModels([]);
    setModelsLoading(true);
    void providersApi.recognitionServiceModels(selectedProfile.id, service.id).then(
      (response) => {
        if (!cancelled) setDiscoveredModels(response.models);
      },
      () => {
        if (!cancelled) setDiscoveredModels([]);
      },
    ).finally(() => {
      if (!cancelled) setModelsLoading(false);
    });
    return () => {
      cancelled = true;
    };
  }, [selectedProfile?.id, service?.id, service?.model_listing]);

  const models = discoveredModels.length ? discoveredModels : service?.models ?? [];

  return (
    <>
      {services.length > 0 && (
        <Select
          label={t("modAsr.recognitionService")}
          value={service?.id ?? ""}
          options={services.map((item) => ({
            value: item.id,
            label: item.display_name,
            description: item.recognition_transport
              ? t(`settings.recognition.transports.${item.recognition_transport}`)
              : undefined,
          }))}
          disabled={disabled}
          onChange={onSelectService}
        />
      )}
      {service && (models.length > 0 || service.model_listing) && (
        <label className="field">
          <span>{t("settings.recognition.model")}</span>
          <EditableDropdownField
            label={t("settings.recognition.model")}
            value={serviceSettings.model}
            options={models.map((model) => ({ value: model, label: model }))}
            disabled={disabled}
            optionsDisabled={modelsLoading || !models.length}
            onChange={(model) => onUpdateServiceSettings(service.id, { model })}
          />
        </label>
      )}
      {service && (
        <RecognitionContextField
          backend={service.id}
          supportsContext={Boolean(service.supports_context)}
          value={serviceSettings.context}
          disabled={disabled}
          onCommit={(context) => onUpdateServiceSettings(service.id, { context })}
        />
      )}
      {Boolean(liveTranslationServiceName(service?.id)) && (
        <div className="cloud-transport-hint" role="note">
          <strong>{liveTranslationServiceName(service?.id)}</strong>
          <small>{t("settings.translation.liveTranslateHint")}</small>
          <small>{t("settings.translation.liveTranslatePreview")}</small>
        </div>
      )}
    </>
  );
}
