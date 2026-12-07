import type { TFunction } from "i18next";

import type { ApiProfileView, ProviderDefinition } from "../../providers/types";
import type { RecognitionActions, RecognitionModels } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";
import { LocalStreamingModelsPanel } from "./LocalStreamingModelsPanel";
import { MicrophoneAsrOverrideRow } from "./MicrophoneAsrOverrideRow";
import {
  LOCAL_MODEL_SERVICE_SOURCE,
  LOCAL_STREAMING_RECOGNITION_SOURCE,
} from "./recognition-services";

export function modRecognitionSourceOptions(t: TFunction) {
  return [
    {
      value: LOCAL_MODEL_SERVICE_SOURCE,
      label: t("modAsr.localModelServiceSource"),
    },
  ];
}

export function ModLocalModelsSlot({
  settings,
  locale,
  disabled,
}: {
  settings: Settings;
  locale: string;
  disabled: boolean;
}) {
  return (
    <div className="local-model-category">
      <LocalStreamingModelsPanel
        locale={locale}
        disabled={disabled}
        selectedEngine={
          settings.asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
            ? (settings.asr.local_streaming?.engine ?? "sensevoice_small")
            : null
        }
      />
    </div>
  );
}

export function ModRecognitionPanels({
  draft,
  apiProfiles = [],
  providerDefinitions = [],
  models,
  actions,
}: {
  draft: Settings;
  apiProfiles?: ApiProfileView[];
  providerDefinitions?: ProviderDefinition[];
  models?: RecognitionModels;
  actions?: RecognitionActions;
}) {
  return (
    <MicrophoneAsrOverrideRow
      draft={draft}
      apiProfiles={apiProfiles}
      providerDefinitions={providerDefinitions}
      models={models}
      disabled={false}
      onDownloadQwenRuntime={actions?.downloadQwenRuntime}
      onCancelQwenRuntimeDownload={actions?.cancelQwenRuntimeDownload}
    />
  );
}
