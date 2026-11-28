import { useCallback, useEffect, useState } from "react";
import { Download, Languages, Workflow, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";

import { liveTranslationServiceName } from "../../providers/recognition-services";
import { supportsContext, supportsLlmModels, supportsTranslation } from "../../providers/api-profile-purpose";
import type { ApiProfileView } from "../../providers/types";
import type {
  Settings,
  TranslationSettings,
} from "../types";
import type { ApplySettings } from "../settings-types";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import { PreferenceToggle } from "../SettingsControls";
import { LanguagePresetSettings } from "../translation/LanguagePresetSettings";
import { TranslationEnhancementSettings } from "../translation/TranslationEnhancementSettings";
import { TranslationRouteList } from "../translation/TranslationRouteList";
import { translationModelSelection, translationPromptBackend } from "../model-selection";

export function TranslationSettingsSection({ draft, apiProfiles, applySettings }: {
  draft: Settings;
  apiProfiles: ApiProfileView[];
  applySettings: ApplySettings;
}) {
  const { t } = useTranslation();
  const [opusModel, setOpusModel] = useState<LocalEngineModel | null>(null);
  const [nllbModel, setNllbModel] = useState<LocalEngineModel | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);

  const loadDraftModelsStatus = useCallback(async () => {
    try {
      const resp = await localEngineApi.models();
      setOpusModel(resp.models.find((m) => m.id === "opus_mt_en_zh") ?? null);
      setNllbModel(resp.models.find((m) => m.id === "nllb_200_600m_zh") ?? null);
    } catch {
      setOpusModel(null);
      setNllbModel(null);
    }
  }, []);

  const anyDraftBusy = Boolean(
    downloadingId
    || opusModel?.status === "downloading"
    || opusModel?.status === "verifying"
    || nllbModel?.status === "downloading"
    || nllbModel?.status === "verifying",
  );

  useEffect(() => {
    let cancelled = false;
    void loadDraftModelsStatus();
    const timer = window.setInterval(() => {
      if (!cancelled && anyDraftBusy) {
        void loadDraftModelsStatus();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [loadDraftModelsStatus, anyDraftBusy]);

  const liveService = liveTranslationServiceName(draft.asr.backend);
  const liveTranslate = Boolean(liveService);
  const translationProfiles = apiProfiles.filter(supportsTranslation);
  const configuredTargets = [...draft.translation.speaker_targets, ...draft.translation.microphone_targets];
  const isLocalBackend = (backend?: string) => backend === "plamo_local" || backend === "opus_mt_local" || backend === "hy_mt_local";
  const localConfigured = isLocalBackend(translationModelSelection(draft).backend)
    || configuredTargets.some((target) => isLocalBackend(target.backend));
  const translationUnavailable = !liveTranslate && !translationProfiles.length && !localConfigured;
  const nativeFirstRoute = liveTranslate && draft.translation.mode === "automatic";
  const enhancementRoutes = [draft.translation.speaker_targets, draft.translation.microphone_targets]
    .flatMap((targets) => nativeFirstRoute ? targets.slice(1) : targets)
    .filter((target) => target.backend === "plamo_local"
      || target.backend === "hy_mt_local"
      || (target.backend !== "opus_mt_local"
        && translationProfiles.some((profile) => profile.id === target.profile_id && supportsLlmModels(profile) && supportsContext(profile))));
  const localContextOnly = enhancementRoutes.every((target) => {
    if (target.backend === "plamo_local" || target.backend === "hy_mt_local") return true;
    const profile = translationProfiles.find((item) => item.id === target.profile_id);
    return profile?.is_local ?? profile?.capabilities.is_local ?? false;
  });
  const updateTranslation = (translation: TranslationSettings) => applySettings((current) => ({
    ...current,
    translation,
  }));
  const updateSettings = (settings: Settings) => applySettings(() => settings);

  const downloadDraftModel = async (id: string) => {
    setDownloadingId(id);
    try {
      await localEngineApi.download(id);
      await loadDraftModelsStatus();
    } finally {
      setDownloadingId(null);
    }
  };

  return (
    <div className="settings-section settings-section-active translation-section" id="settings-panel-translation" role="tabpanel" aria-labelledby="settings-tab-translation">
      <div className="section-heading">
        <div>
          <Languages size={18} />
          <h2>{t("settings.translation.title")}</h2>
        </div>
      </div>

      <div className="translation-config">
        <div className="translation-config-row translation-mode-row">
          <div className="translation-config-title">
            <Workflow size={17} />
            <span><strong>{t("settings.translation.mode")}</strong></span>
          </div>
          <div className="field">
            <div className="theme-toggle-group translation-mode-options" role="group" aria-label={t("settings.translation.mode")}>
              {(["disabled", "manual", "automatic"] as const).map((mode) => (
                <button
                  key={mode}
                  type="button"
                  aria-pressed={draft.translation.mode === mode}
                  className={draft.translation.mode === mode ? "active" : ""}
                  disabled={translationUnavailable}
                  onClick={() => updateTranslation({ ...draft.translation, mode })}
                >
                  {t(`settings.translation.modes.${mode}`)}
                </button>
              ))}
            </div>
            {translationUnavailable && <small>{t("settings.translation.noProfiles")}</small>}
          </div>
        </div>

        <div className="translation-config-row">
          <div className="translation-config-title">
            <Zap size={17} />
            <span><strong>{t("settings.translation.opusHybridDraft")}</strong></span>
          </div>
          <div className="field">
            <PreferenceToggle
              title={t("settings.translation.opusHybridDraft")}
              checked={Boolean(draft.translation.opus_hybrid_draft)}
              disabled={false}
              onChange={(opus_hybrid_draft) => updateTranslation({ ...draft.translation, opus_hybrid_draft })}
            />
            <small>{t("settings.translation.opusHybridDraftHint")}</small>
            {((opusModel && opusModel.status !== "installed") || (nllbModel && nllbModel.status !== "installed")) && (
              <div style={{ marginTop: "8px", display: "flex", flexWrap: "wrap", alignItems: "center", gap: "8px" }}>
                {opusModel && opusModel.status !== "installed" && (
                  <button
                    className="secondary-button"
                    type="button"
                    disabled={downloadingId === "opus_mt_en_zh" || opusModel.status === "downloading" || opusModel.status === "verifying"}
                    onClick={() => void downloadDraftModel("opus_mt_en_zh")}
                  >
                    <Download size={14} />
                    {opusModel.status === "downloading" || downloadingId === "opus_mt_en_zh"
                      ? `${t("common.downloading")} OPUS-MT (${Math.round((opusModel.progress ?? 0) * 100)}%)`
                      : `${t("common.download")} OPUS-MT (en→zh)`}
                  </button>
                )}
                {nllbModel && nllbModel.status !== "installed" && (
                  <button
                    className="secondary-button"
                    type="button"
                    disabled={downloadingId === "nllb_200_600m_zh" || nllbModel.status === "downloading" || nllbModel.status === "verifying"}
                    onClick={() => void downloadDraftModel("nllb_200_600m_zh")}
                  >
                    <Download size={14} />
                    {nllbModel.status === "downloading" || downloadingId === "nllb_200_600m_zh"
                      ? `${t("common.downloading")} NLLB-200 (${Math.round((nllbModel.progress ?? 0) * 100)}%)`
                      : `${t("common.download")} NLLB-200 (日/多语↔中 · 0 VRAM)`}
                  </button>
                )}
              </div>
            )}
          </div>
        </div>

        <div className="translation-config-row translation-routes-row">
          <div className="translation-config-title">
            <Languages size={17} />
            <span>
              <strong>{t("settings.translation.targetLanguageSettings")}</strong>
            </span>
          </div>
          <div className="translation-route-groups">
            {nativeFirstRoute && liveService && (
              <div className="translation-live-route-hint" role="note">
                <strong>{liveService}</strong>
                <small>{t("settings.translation.liveTranslateFirstTargetHint")}</small>
              </div>
            )}
            {translationModelSelection(draft).backend === "opus_mt_local" && (
              <div className="translation-live-route-hint" role="note">
                <strong>OPUS-MT (en→zh)</strong>
                <small>{t("settings.translation.opusMtMicRouteHint")}</small>
              </div>
            )}
            <TranslationRouteList
              modelSelection={translationModelSelection(draft)}
              title={t("settings.translation.targetLanguageForSelf")}
              targets={draft.translation.microphone_targets}
              liveService={liveTranslate && draft.translation.mode === "automatic" ? draft.asr.backend : undefined}
              profiles={translationProfiles}
              disabled={false}
              onChange={(microphone_targets) => updateTranslation({
                ...draft.translation,
                microphone_targets,
              })}
            />
            <TranslationRouteList
              modelSelection={translationModelSelection(draft)}
              title={t("settings.translation.targetLanguageForOtherParty")}
              targets={draft.translation.speaker_targets}
              liveService={liveTranslate && draft.translation.mode === "automatic" ? draft.asr.backend : undefined}
              profiles={translationProfiles}
              disabled={false}
              onChange={(speaker_targets) => updateTranslation({
                ...draft.translation,
                speaker_targets,
              })}
            />
            <LanguagePresetSettings
              settings={draft}
              disabled={false}
              onChange={updateSettings}
            />
          </div>
        </div>

        {enhancementRoutes.length > 0 && (
          <TranslationEnhancementSettings
            translation={draft.translation}
            preferredTarget={enhancementRoutes[0].target_language}
            backend={translationPromptBackend(enhancementRoutes)}
            localContextOnly={localContextOnly}
            disabled={false}
            onChange={(patch) => updateTranslation({
              ...draft.translation,
              prompt: { ...draft.translation.prompt, ...patch },
            })}
          />
        )}
      </div>
    </div>
  );
}
