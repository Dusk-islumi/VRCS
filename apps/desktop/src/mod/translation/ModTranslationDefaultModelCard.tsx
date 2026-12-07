import { useCallback, useEffect, useRef, useState } from "react";
import { Cloud, Cpu, Download, Languages, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";

import { usePlatformCapabilities } from "../../core-client/capabilities";
import { profileSupportsCapability } from "../../providers/provider-catalog";
import type { ApiProfileView } from "../../providers/types";
import { ModelBindingEditor, type ModelChoice } from "../../settings/api/ModelSelectionField";
import { defaultBindingNeedsModel, MANAGED_LLAMA_PROFILE_ID } from "../../settings/model-selection";
import { Select } from "../../settings/SettingsControls";
import type { ModelBinding, Settings } from "../../settings/types";
import { PLAMO_LOCAL_MODEL_ID } from "../../translation/translation-languages";
import type { LocalDraftEngine } from "../conversations/api";
import {
  DEFAULT_MOD_CONVERSATION_SETTINGS,
  getCachedConversationSettings,
  loadConversationSettings,
  subscribeConversationSettings,
  updateConversationSettings,
} from "../conversations/mod-settings-store";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import {
  isLocalTranslationBackend,
  NLLB_LOCAL_MODEL_ID,
  OPUS_MT_LOCAL_MODEL_ID,
} from "./local-backends";

type DraftSelectionValue = "off" | LocalDraftEngine;

export function ModTranslationDefaultModelCard({
  settings,
  profiles,
  onChangeDefault,
  onChangeHybridDraft,
}: {
  settings: Settings;
  profiles: ApiProfileView[];
  onChangeDefault: (value: ModelBinding) => void;
  onChangeHybridDraft: (enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
  const value = settings.model_defaults.translation;
  const [pending, setPending] = useState<{ binding: ModelBinding; autoSelect: boolean } | null>(null);
  const displayed = pending?.binding ?? value;
  const isLocal = isLocalTranslationBackend(displayed.backend)
    || ((displayed.backend ?? "api") === "api" && displayed.profile_id === MANAGED_LLAMA_PROFILE_ID);
  const apiBindingRef = useRef<ModelBinding | null>(
    !isLocal
      ? { backend: "api", profile_id: displayed.profile_id, model: displayed.model }
      : null,
  );
  const lastLocalBindingRef = useRef<ModelBinding>({
    backend: "opus_mt_local",
    profile_id: null,
    model: NLLB_LOCAL_MODEL_ID,
  });

  if (isLocal) {
    lastLocalBindingRef.current = displayed.profile_id === MANAGED_LLAMA_PROFILE_ID
      ? {
          backend: "api",
          profile_id: MANAGED_LLAMA_PROFILE_ID,
          model: displayed.model,
        }
      : {
          backend: displayed.backend,
          profile_id: null,
          model: displayed.model || OPUS_MT_LOCAL_MODEL_ID,
        };
  } else if (displayed.profile_id || displayed.model) {
    apiBindingRef.current = {
      backend: "api",
      profile_id: displayed.profile_id,
      model: displayed.model,
    };
  }

  const compatible = profiles.filter(
    (profile) => profileSupportsCapability(profile, "text_translation") && profile.id !== MANAGED_LLAMA_PROFILE_ID,
  );
  const [draftEngine, setDraftEngine] = useState<LocalDraftEngine>(
    () => getCachedConversationSettings()?.local_draft_engine ?? DEFAULT_MOD_CONVERSATION_SETTINGS.local_draft_engine,
  );
  const [draftSaving, setDraftSaving] = useState(false);
  const [opusModel, setOpusModel] = useState<LocalEngineModel | null>(null);
  const [nllbModel, setNllbModel] = useState<LocalEngineModel | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);

  useEffect(() => {
    const unsubscribe = subscribeConversationSettings((next) => {
      setDraftEngine(next.local_draft_engine);
    });
    void loadConversationSettings()
      .then((loaded) => setDraftEngine(loaded.local_draft_engine))
      .catch(() => undefined);
    return unsubscribe;
  }, []);

  const loadDraftModels = useCallback(async () => {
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
    void loadDraftModels();
    const timer = window.setInterval(() => {
      if (!cancelled && anyDraftBusy) {
        void loadDraftModels();
      }
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [anyDraftBusy, loadDraftModels]);

  const apply = (next: ModelChoice) => {
    const binding: ModelBinding = {
      backend: next.backend ?? "api",
      profile_id: next.profile_id,
      model: next.model.trim(),
    };
    if (defaultBindingNeedsModel("text_translation", binding, profiles)) {
      const autoSelect = binding.profile_id !== displayed.profile_id
        || binding.backend !== (displayed.backend ?? "api");
      setPending({ binding, autoSelect });
      return;
    }
    setPending(null);
    onChangeDefault(binding);
  };

  const switchMode = (target: "api" | "local") => {
    if (target === "local" && !isLocal) {
      const fallbackLocal = lastLocalBindingRef.current;
      if (fallbackLocal.backend === "plamo_local" && !core?.inference.local_translation.supported) {
        apply({ backend: "opus_mt_local", profile_id: null, model: NLLB_LOCAL_MODEL_ID });
      } else {
        apply(fallbackLocal);
      }
    } else if (target === "api" && isLocal) {
      apply(
        apiBindingRef.current ?? {
          backend: "api",
          profile_id: compatible[0]?.id ?? null,
          model: "",
        },
      );
    }
  };

  const currentDraftValue: DraftSelectionValue = settings.translation.opus_hybrid_draft
    ? draftEngine
    : "off";

  const handleDraftSelection = async (next: DraftSelectionValue) => {
    if (draftSaving) return;
    if (next === "off") {
      onChangeHybridDraft(false);
      return;
    }
    onChangeHybridDraft(true);
    setDraftEngine(next);
    setDraftSaving(true);
    try {
      const saved = await updateConversationSettings({ local_draft_engine: next });
      setDraftEngine(saved.local_draft_engine);
    } catch {
      // Keep local selection and let next load sync.
    } finally {
      setDraftSaving(false);
    }
  };

  const downloadDraftModel = async (id: string) => {
    setDownloadingId(id);
    try {
      await localEngineApi.download(id);
      await loadDraftModels();
    } finally {
      setDownloadingId(null);
    }
  };

  const needsOpusDownload = (currentDraftValue === "auto" || currentDraftValue === "opus_mt")
    && opusModel
    && opusModel.status !== "installed";
  const needsNllbDownload = (currentDraftValue === "auto" || currentDraftValue === "nllb")
    && nllbModel
    && nllbModel.status !== "installed";

  return (
    <section className="system-settings-group model-default-card mod-translation-default-card">
      <div className="section-heading model-default-heading">
        <div>
          <Languages size={17} />
          <h3>{t("settings.modelAssignments.translationDefault")}</h3>
          <div
            className="theme-toggle-group translation-backend-toggle"
            role="group"
            aria-label={t("settings.translation.backend")}
          >
            <button
              type="button"
              aria-pressed={!isLocal}
              className={!isLocal ? "active" : ""}
              onClick={() => switchMode("api")}
            >
              <Cloud size={13} aria-hidden="true" />
              <span>{t("modTranslation.modeApi")}</span>
            </button>
            <button
              type="button"
              aria-pressed={isLocal}
              className={isLocal ? "active" : ""}
              onClick={() => switchMode("local")}
            >
              <Cpu size={13} aria-hidden="true" />
              <span>{t("modTranslation.modeLocal")}</span>
            </button>
          </div>
        </div>
      </div>

      <ModelBindingEditor
        value={displayed}
        profiles={profiles}
        capability="text_translation"
        autoSelectModel={Boolean(pending?.autoSelect)}
        hideBackend
        onChange={apply}
      />

      <div className="mod-draft-engine-row">
        <div className="mod-draft-engine-head">
          <Zap size={14} aria-hidden="true" />
          <strong>{t("modTranslation.fastDraftLabel")}</strong>
        </div>
        <Select
          label={t("modTranslation.fastDraftLabel")}
          hideLabel
          value={currentDraftValue}
          disabled={draftSaving}
          options={[
            { value: "off", label: t("modTranslation.draftModes.off") },
            { value: "auto", label: t("modTranslation.draftModes.auto") },
            { value: "opus_mt", label: t("modTranslation.draftModes.opus_mt") },
            { value: "nllb", label: t("modTranslation.draftModes.nllb") },
          ]}
          onChange={(val) => void handleDraftSelection(val as DraftSelectionValue)}
        />
        <small className="settings-field-note">{t("modTranslation.fastDraftHint")}</small>
        {(needsOpusDownload || needsNllbDownload) && (
          <div className="mod-draft-download-actions">
            {needsOpusDownload && opusModel && (
              <button
                className="secondary-button"
                type="button"
                disabled={downloadingId === "opus_mt_en_zh" || opusModel.status === "downloading" || opusModel.status === "verifying"}
                onClick={() => void downloadDraftModel("opus_mt_en_zh")}
              >
                <Download size={13} />
                {opusModel.status === "downloading" || downloadingId === "opus_mt_en_zh"
                  ? `${t("common.downloading")} OPUS-MT (${Math.round((opusModel.progress ?? 0) * 100)}%)`
                  : `${t("common.download")} OPUS-MT`}
              </button>
            )}
            {needsNllbDownload && nllbModel && (
              <button
                className="secondary-button"
                type="button"
                disabled={downloadingId === "nllb_200_600m_zh" || nllbModel.status === "downloading" || nllbModel.status === "verifying"}
                onClick={() => void downloadDraftModel("nllb_200_600m_zh")}
              >
                <Download size={13} />
                {nllbModel.status === "downloading" || downloadingId === "nllb_200_600m_zh"
                  ? `${t("common.downloading")} NLLB-200 (${Math.round((nllbModel.progress ?? 0) * 100)}%)`
                  : `${t("common.download")} NLLB-200`}
              </button>
            )}
          </div>
        )}
      </div>
    </section>
  );
}

export const LOCAL_TRANSLATION_MODEL_CHOICES = [
  {
    value: `plamo_local::${PLAMO_LOCAL_MODEL_ID}`,
    backend: "plamo_local" as const,
    model: PLAMO_LOCAL_MODEL_ID,
  },
  {
    value: `opus_mt_local::${OPUS_MT_LOCAL_MODEL_ID}`,
    backend: "opus_mt_local" as const,
    model: OPUS_MT_LOCAL_MODEL_ID,
  },
  {
    value: `opus_mt_local::${NLLB_LOCAL_MODEL_ID}`,
    backend: "opus_mt_local" as const,
    model: NLLB_LOCAL_MODEL_ID,
  },
];
