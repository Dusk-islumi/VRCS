import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { PreferenceToggle } from "../../settings/SettingsControls";
import type { SpeakerSettings } from "../speakers/api";
import {
  DEFAULT_SPEAKER_SETTINGS,
  getCachedModSettings,
  loadModSettings,
  subscribeModSettings,
  updateModSettings,
} from "./mod-settings-store";

export function ModConversationSettingsSlot() {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<SpeakerSettings>(
    () => getCachedModSettings() ?? DEFAULT_SPEAKER_SETTINGS,
  );
  const [savingKey, setSavingKey] = useState<keyof SpeakerSettings | null>(null);

  useEffect(() => {
    const unsubscribe = subscribeModSettings((next) => {
      setSettings(next);
    });
    void loadModSettings()
      .then((loaded) => setSettings(loaded))
      .catch(() => undefined);
    return unsubscribe;
  }, []);

  const toggleSetting = async (
    key: "auto_new_conversation" | "auto_generate_summary" | "save_audio_recordings",
    checked: boolean,
  ) => {
    if (savingKey !== null) return;
    const previous = settings;
    setSettings({ ...settings, [key]: checked });
    setSavingKey(key);
    try {
      const saved = await updateModSettings({ [key]: checked });
      setSettings(saved);
    } catch {
      setSettings(previous);
    } finally {
      setSavingKey(null);
    }
  };

  return (
    <div className="mod-conversation-settings-slot">
      <PreferenceToggle
        title={t("modConversations.settings.autoNewConversationTitle")}
        description={t("modConversations.settings.autoNewConversationDesc")}
        checked={settings.auto_new_conversation}
        disabled={savingKey !== null}
        onChange={(checked) => void toggleSetting("auto_new_conversation", checked)}
      />
      <PreferenceToggle
        title={t("modConversations.settings.autoSummaryTitle")}
        description={t("modConversations.settings.autoSummaryDesc")}
        checked={settings.auto_generate_summary}
        disabled={savingKey !== null}
        onChange={(checked) => void toggleSetting("auto_generate_summary", checked)}
      />
      <PreferenceToggle
        title={t("modConversations.settings.saveAudioTitle")}
        description={t("modConversations.settings.saveAudioDesc")}
        checked={settings.save_audio_recordings}
        disabled={savingKey !== null}
        onChange={(checked) => void toggleSetting("save_audio_recordings", checked)}
      />
    </div>
  );
}
