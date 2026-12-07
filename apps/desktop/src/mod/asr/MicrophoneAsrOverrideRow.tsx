import { useCallback, useEffect, useState } from "react";
import { ChevronDown, LoaderCircle, Mic, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";

import {
  recognitionProfiles,
  recognitionServicesForProfile,
  selectRecognitionProfile,
  selectRecognitionService,
  updateRecognitionServiceSettings,
} from "../../providers/recognition-services";
import type {
  ApiProfileView,
  AsrSettings,
  ProviderDefinition,
} from "../../providers/types";
import { InlineAlert } from "../../shared/ui/InlineAlert";
import { PreferenceToggle, Select } from "../../settings/SettingsControls";
import type { RecognitionModels } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";
import {
  getCachedModSettings,
  loadModSettings,
  subscribeModSettings,
  updateModSettings,
} from "../conversations/mod-settings-store";
import type { MicrophoneAsrOverride, SpeakerSettings } from "../speakers/api";
import { CloudAsrModelFields } from "./CloudAsrModelFields";
import { LocalAsrModelFields, LocalAsrRuntimeFields } from "./LocalStreamingSettings";
import {
  isLocalAsrBackend,
  LOCAL_MODEL_SERVICE_SOURCE,
  LOCAL_STREAMING_RECOGNITION_SOURCE,
  summarizeAsrSelection,
} from "./recognition-services";

function cloneMainAsrOverride(asr: AsrSettings): MicrophoneAsrOverride {
  return {
    backend: asr.backend || LOCAL_STREAMING_RECOGNITION_SOURCE,
    active_profile_id: asr.active_profile_id ?? null,
    service_settings: structuredClone(asr.service_settings ?? {}),
    managed_qwen: structuredClone(asr.managed_qwen ?? { package_id: "qwen3-asr-0.6b-q8_0", device: "auto" }),
    local_streaming: structuredClone(asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 }),
  };
}

function asAsrSettings(override: MicrophoneAsrOverride, fallback: AsrSettings): AsrSettings {
  return {
    ...fallback,
    backend: override.backend,
    active_profile_id: override.active_profile_id,
    service_settings: override.service_settings,
    managed_qwen: override.managed_qwen,
    local_streaming: override.local_streaming,
  };
}

function extractOverride(nextAsr: AsrSettings): MicrophoneAsrOverride {
  return {
    backend: nextAsr.backend,
    active_profile_id: nextAsr.active_profile_id ?? null,
    service_settings: nextAsr.service_settings ?? {},
    managed_qwen: nextAsr.managed_qwen,
    local_streaming: nextAsr.local_streaming ?? { engine: "sensevoice_small", threads: 6 },
  };
}

export function MicrophoneAsrOverrideRow({
  draft,
  apiProfiles = [],
  providerDefinitions = [],
  models,
  disabled,
  onDownloadQwenRuntime,
  onCancelQwenRuntimeDownload,
}: {
  draft: Settings;
  apiProfiles?: ApiProfileView[];
  providerDefinitions?: ProviderDefinition[];
  models?: RecognitionModels;
  disabled: boolean;
  onDownloadQwenRuntime?: () => Promise<void>;
  onCancelQwenRuntimeDownload?: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const [speakerSettings, setSpeakerSettings] = useState<SpeakerSettings | null>(
    () => getCachedModSettings(),
  );
  const [loading, setLoading] = useState(speakerSettings === null);
  const [loadFailed, setLoadFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);
  const [applyError, setApplyError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setLoadFailed(false);
    try {
      const loaded = await loadModSettings(true);
      setSpeakerSettings(loaded);
      setApplyError(loaded.microphone_asr_apply_error ?? null);
    } catch {
      setLoadFailed(true);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    const unsubscribe = subscribeModSettings((next) => {
      setSpeakerSettings(next);
      setLoadFailed(false);
    });
    void load();
    return unsubscribe;
  }, [load]);

  const override = speakerSettings?.microphone_asr ?? null;
  const independentEnabled = override !== null;

  const persistOverride = async (nextOverride: MicrophoneAsrOverride | null) => {
    if (!speakerSettings || saving) return;
    const previous = speakerSettings;
    setSpeakerSettings({
      ...previous,
      microphone_asr: nextOverride,
      microphone_asr_engine: "follow",
    });
    setSaving(true);
    setSaveFailed(false);
    setApplyError(null);
    try {
      const saved = await updateModSettings({
        microphone_asr: nextOverride,
        microphone_asr_engine: "follow",
      });
      setSpeakerSettings(saved);
      setApplyError(saved.microphone_asr_apply_error ?? null);
    } catch {
      setSpeakerSettings(previous);
      setSaveFailed(true);
    } finally {
      setSaving(false);
    }
  };

  const handleToggle = (checked: boolean) => {
    if (checked) {
      const cloned = cloneMainAsrOverride(draft.asr);
      setExpanded(false);
      void persistOverride(cloned);
    } else {
      setExpanded(false);
      void persistOverride(null);
    }
  };

  const updateOverride = (transform: (current: AsrSettings) => AsrSettings) => {
    if (!override) return;
    const nextAsr = transform(asAsrSettings(override, draft.asr));
    void persistOverride(extractOverride(nextAsr));
  };

  const providerOptions = [
    { value: LOCAL_MODEL_SERVICE_SOURCE, label: t("modAsr.localModelServiceSource") },
    ...recognitionProfiles(apiProfiles).map((profile) => {
      const providerLabel = profile.provider_display_name;
      return {
        value: profile.id,
        label:
          profile.name.toLocaleLowerCase() === providerLabel.toLocaleLowerCase()
            ? profile.name
            : `${profile.name} · ${providerLabel}`,
      };
    }),
  ];

  const overrideUsesLocal = override ? isLocalAsrBackend(override.backend) : false;
  const overrideProviderValue = override
    ? (overrideUsesLocal ? LOCAL_MODEL_SERVICE_SOURCE : (override.active_profile_id ?? ""))
    : "";
  if (override && !overrideProviderValue) {
    providerOptions.unshift({ value: "", label: t("settings.recognition.selectApiProfile") });
  }

  const summaryText = override
    ? summarizeAsrSelection({
        asr: override,
        apiProfiles,
        providerDefinitions,
        localProviderLabel: t("modAsr.localModelServiceSource"),
        localStreamingServiceLabel: t("modAsr.localStreamingService"),
        qwenServiceLabel: t("modAsr.managedQwenService"),
        unconfiguredLabel: t("settings.apiManagement.notConfigured"),
      })
    : "";

  return (
    <div className="recognition-config-row mod-mic-independent-row">
      <div className="recognition-config-title">
        <Mic size={17} />
        <span><strong>{t("modAsr.micIndependentTitle")}</strong></span>
      </div>
      <div className="recognition-config-fields">
        <PreferenceToggle
          title={t("modAsr.micIndependentToggle")}
          description={t("modAsr.micIndependentDesc")}
          checked={independentEnabled}
          disabled={disabled || saving || loading || !speakerSettings}
          onChange={handleToggle}
        />

        {loadFailed && !speakerSettings && (
          <div className="mod-settings-inline-error" role="status">
            <span>{t("modConversations.settings.loadFailed")}</span>
            <button
              type="button"
              className="secondary-button"
              disabled={loading}
              onClick={() => void load()}
            >
              <RefreshCw size={12} aria-hidden="true" />
              <span>{t("common.refresh")}</span>
            </button>
          </div>
        )}

        {override && (
          <div className="mod-mic-independent-card" data-expanded={expanded ? "true" : "false"}>
            <button
              type="button"
              className="mod-mic-independent-summary"
              aria-expanded={expanded}
              onClick={() => setExpanded((current) => !current)}
            >
              <div className="mod-mic-independent-summary-copy">
                <span className="mod-mic-independent-summary-label">
                  {t("modAsr.micIndependentSummaryLabel")}
                </span>
                <strong>{summaryText}</strong>
              </div>
              <span className="mod-mic-independent-summary-right">
                {saving && <LoaderCircle size={14} className="spin" aria-hidden="true" />}
                <ChevronDown
                  size={15}
                  className={`mod-collapsible-chevron${expanded ? " expanded" : ""}`}
                  aria-hidden="true"
                />
              </span>
            </button>

            {expanded && (
              <div className="mod-mic-independent-body">
                <div className="mod-mic-provider-field">
                  <Select
                    label={t("modAsr.providerLabel")}
                    value={overrideProviderValue}
                    options={providerOptions}
                    disabled={disabled || saving}
                    onChange={(source) => {
                      if (!source) return;
                      updateOverride((current) =>
                        selectRecognitionProfile(current, source, apiProfiles, providerDefinitions),
                      );
                    }}
                  />
                </div>

                {overrideUsesLocal ? (
                  <>
                    <LocalAsrModelFields
                      asr={{
                        ...override,
                        speaker_languages: draft.asr.microphone_languages,
                      }}
                      qwenModels={models?.qwen ?? []}
                      qwenReady={models?.qwenReady ?? false}
                      qwenRuntime={models?.qwenRuntime ?? null}
                      disabled={disabled || saving}
                      onSelectLocalService={(service) => {
                        updateOverride((current) => ({
                          ...current,
                          backend: service,
                          active_profile_id: null,
                        }));
                      }}
                      onSelectStreamingEngine={(engine) => {
                        updateOverride((current) => ({
                          ...current,
                          backend: LOCAL_STREAMING_RECOGNITION_SOURCE,
                          local_streaming: {
                            engine,
                            threads: current.local_streaming?.threads ?? 6,
                          },
                        }));
                      }}
                      onUpdateManagedQwen={(key, value) => {
                        updateOverride((current) => ({
                          ...current,
                          managed_qwen: { ...current.managed_qwen, [key]: value },
                        }));
                      }}
                      onDownloadQwenRuntime={onDownloadQwenRuntime}
                      onCancelQwenRuntimeDownload={onCancelQwenRuntimeDownload}
                    />
                    <div className="mod-mic-independent-device-block">
                      <LocalAsrRuntimeFields
                        asr={override}
                        qwenRuntime={models?.qwenRuntime ?? null}
                        disabled={disabled || saving}
                        onUpdateThreads={(threads) => {
                          updateOverride((current) => ({
                            ...current,
                            local_streaming: {
                              engine: current.local_streaming?.engine ?? "sensevoice_small",
                              threads,
                            },
                          }));
                        }}
                        onUpdateQwenDevice={(device) => {
                          updateOverride((current) => ({
                            ...current,
                            managed_qwen: { ...current.managed_qwen, device },
                          }));
                        }}
                      />
                    </div>
                  </>
                ) : (
                  <CloudAsrModelFields
                    asr={override}
                    apiProfiles={apiProfiles}
                    providerDefinitions={providerDefinitions}
                    disabled={disabled || saving}
                    onSelectService={(serviceId) => {
                      updateOverride((current) => {
                        const profile = apiProfiles.find((item) => item.id === current.active_profile_id);
                        const service = recognitionServicesForProfile(profile, providerDefinitions)
                          .find((item) => item.id === serviceId);
                        return service ? selectRecognitionService(current, service) : current;
                      });
                    }}
                    onUpdateServiceSettings={(serviceId, patch) => {
                      updateOverride((current) =>
                        updateRecognitionServiceSettings(current, serviceId, patch),
                      );
                    }}
                  />
                )}
              </div>
            )}
          </div>
        )}

        {saveFailed && (
          <InlineAlert tone="error" compact>
            {t("modConversations.settings.saveFailed")}
          </InlineAlert>
        )}
        {applyError && (
          <InlineAlert tone="error" compact>
            {applyError}
          </InlineAlert>
        )}
      </div>
    </div>
  );
}

export const MicrophoneIndependentSettings = MicrophoneAsrOverrideRow;
