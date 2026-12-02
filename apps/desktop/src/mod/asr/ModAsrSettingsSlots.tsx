import type { TFunction } from "i18next";

import type { RecognitionActions } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";
import { LocalStreamingModelsPanel } from "./LocalStreamingModelsPanel";
import { LocalStreamingSettings } from "./LocalStreamingSettings";
import { MicrophoneAsrOverrideRow } from "./MicrophoneAsrOverrideRow";
import { LOCAL_STREAMING_RECOGNITION_SOURCE } from "./recognition-services";

export function modRecognitionSourceOptions(t: TFunction) {
  return [
    {
      value: LOCAL_STREAMING_RECOGNITION_SOURCE,
      label: t("settings.recognition.localStreamingSource"),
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
        selectedEngine={settings.asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
          ? (settings.asr.local_streaming?.engine ?? "sensevoice_small")
          : null}
      />
    </div>
  );
}

export function ModRecognitionPanels({
  draft,
  onUpdateAsr,
}: {
  draft: Settings;
  onUpdateAsr: RecognitionActions["updateAsr"];
}) {
  const usesLocalStreaming = draft.asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE;
  return (
    <>
      {usesLocalStreaming && (
        <LocalStreamingSettings
          draft={draft}
          disabled={false}
          onUpdateAsr={onUpdateAsr}
        />
      )}
      <MicrophoneAsrOverrideRow draft={draft} disabled={false} />
    </>
  );
}
