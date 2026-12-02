import { useCallback, useEffect, useState } from "react";
import { Mic } from "lucide-react";
import { useTranslation } from "react-i18next";

import { speakersApi, type SpeakerSettings } from "../speakers/api";
import { localEngineApi, type LocalEngineModel } from "../local-engine-api";
import { Select } from "../../settings/SettingsControls";
import type { Settings } from "../../settings/types";

const NON_CHINESE_LOCAL_ENGINES = new Set([
  "parakeet_tdt_en",
  "parakeet_tdt_v3_eu",
  "moonshine_v2_small_en",
  "moonshine_v2_small_ja",
]);

function isNonChineseSpeakerAsr(asr: Settings["asr"]): boolean {
  if (asr.backend === "local_streaming_asr") {
    const engine = asr.local_streaming?.engine ?? "sensevoice_small";
    return NON_CHINESE_LOCAL_ENGINES.has(engine)
      || (engine === "moonshine_v2_medium" && asr.language !== "zh");
  }
  const lang = (asr.language ?? "auto").toLowerCase();
  return lang !== "" && lang !== "auto" && !lang.startsWith("zh");
}

export function MicrophoneAsrOverrideRow({
  draft,
  disabled,
}: {
  draft: Settings;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const [speakerSettings, setSpeakerSettings] = useState<SpeakerSettings | null>(null);
  const [models, setModels] = useState<LocalEngineModel[]>([]);
  const [saving, setSaving] = useState(false);

  const load = useCallback(async () => {
    try {
      const [sp, le] = await Promise.all([
        speakersApi.list(),
        localEngineApi.models().catch(() => ({ models: [] as LocalEngineModel[] })),
      ]);
      setSpeakerSettings(sp.settings);
      setModels(le.models.filter((m) => m.kind === "asr"));
    } catch {
      // ignore if core isn't ready
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const currentValue = speakerSettings?.microphone_asr_engine ?? "auto_chinese";
  const installed = (id: string) => models.find((m) => m.id === id)?.status === "installed";
  const speakerNonZh = isNonChineseSpeakerAsr(draft.asr);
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
    const base: SpeakerSettings = speakerSettings ?? {
      enabled: true,
      match_threshold: 0.42,
      save_audio_recordings: true,
      auto_new_conversation: true,
      microphone_asr_engine: "auto_chinese",
    };
    const updated: SpeakerSettings = { ...base, microphone_asr_engine: next };
    setSpeakerSettings(updated);
    setSaving(true);
    try {
      const saved = await speakersApi.updateSettings(updated);
      setSpeakerSettings(saved);
    } catch {
      // revert on next refresh if needed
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
          disabled={disabled || saving}
          onChange={(value) => void handleChange(value)}
        />
        <p className="settings-field-note">
          {currentValue === "auto_chinese" && speakerNonZh && autoResolvedName
            ? t("settings.recognition.micAsrAutoActiveHint", { model: autoResolvedName })
            : t("settings.recognition.micAsrHint")}
        </p>
      </div>
    </div>
  );
}
