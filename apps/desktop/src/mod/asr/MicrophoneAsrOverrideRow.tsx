import { useCallback, useEffect, useState } from "react";
import { Mic, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { SpeakerSettings } from "../speakers/api";
import {
  getCachedModSettings,
  loadModSettings,
  subscribeModSettings,
  updateModSettings,
} from "../conversations/mod-settings-store";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import { Select } from "../../settings/SettingsControls";
import type { Settings } from "../../settings/types";
import { isNonChineseMicrophoneAsr } from "./recognition-services";

export function MicrophoneAsrOverrideRow({
  draft,
  disabled,
}: {
  draft: Settings;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const [speakerSettings, setSpeakerSettings] = useState<SpeakerSettings | null>(
    () => getCachedModSettings(),
  );
  const [models, setModels] = useState<LocalEngineModel[]>([]);
  const [loading, setLoading] = useState(speakerSettings === null);
  const [loadFailed, setLoadFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setLoadFailed(false);
    try {
      const [settings, le] = await Promise.all([
        loadModSettings(true),
        localEngineApi.models().catch(() => ({ models: [] as LocalEngineModel[] })),
      ]);
      setSpeakerSettings(settings);
      setModels(le.models.filter((m) => m.kind === "asr"));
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

  const currentValue = speakerSettings?.microphone_asr_engine ?? "auto_chinese";
  const installed = (id: string) => models.find((m) => m.id === id)?.status === "installed";
  const speakerNonZh = isNonChineseMicrophoneAsr(draft.asr);
  const autoResolvedName = installed("funasr_nano")
    ? "Fun-ASR-Nano-2512"
    : installed("sensevoice_small")
      ? "SenseVoice-Small"
      : null;

  const statusTag = (id: string) => {
    const rec = models.find((m) => m.id === id);
    if (!rec) return "";
    return rec.status === "installed"
      ? ` · ${t("settings.recognition.qwenStatus.installed")}`
      : ` · ${t("settings.recognition.qwenStatus.not_downloaded")}`;
  };

  const options = [
    { value: "auto_chinese", label: t("settings.recognition.micAsrOptions.auto_chinese") },
    { value: "funasr_nano", label: `${t("settings.recognition.micAsrOptions.funasr_nano")}${statusTag("funasr_nano")}` },
    { value: "sensevoice_small", label: `${t("settings.recognition.micAsrOptions.sensevoice_small")}${statusTag("sensevoice_small")}` },
    { value: "moonshine_v2_medium", label: `${t("settings.recognition.micAsrOptions.moonshine_v2_medium")}${statusTag("moonshine_v2_medium")}` },
    { value: "follow", label: t("settings.recognition.micAsrOptions.follow") },
  ];

  const handleChange = async (next: string) => {
    if (!speakerSettings || saving) return;
    const previous = speakerSettings;
    setSpeakerSettings({ ...previous, microphone_asr_engine: next });
    setSaving(true);
    setSaveFailed(false);
    try {
      const saved = await updateModSettings({ microphone_asr_engine: next });
      setSpeakerSettings(saved);
    } catch {
      setSpeakerSettings(previous);
      setSaveFailed(true);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="recognition-config-row">
      <div className="recognition-config-title">
        <Mic size={17} />
        <span><strong>{t("settings.recognition.micAsrTitle")}</strong></span>
      </div>
      <div className="recognition-config-fields">
        <Select
          label={t("settings.recognition.micAsrTitle")}
          hideLabel
          value={currentValue}
          options={options}
          disabled={disabled || saving || loading || !speakerSettings}
          onChange={(value) => void handleChange(value)}
        />
        {loadFailed && !speakerSettings ? (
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
        ) : (
          <p className="settings-field-note">
            {saveFailed
              ? t("modConversations.settings.saveFailed")
              : currentValue === "auto_chinese" && speakerNonZh && autoResolvedName
                ? t("settings.recognition.micAsrAutoActiveHint", { model: autoResolvedName })
                : t("settings.recognition.micAsrHint")}
          </p>
        )}
      </div>
    </div>
  );
}
