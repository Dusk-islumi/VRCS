import { Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";

import { PreferenceToggle } from "../../settings/SettingsControls";
import type { ApplySettings } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";
import { GameOcrRaceControl } from "../ocr/GameOcrRaceControl";
import { LiveOscRelayControl } from "../osc/LiveOscRelayControl";
import { LiveConversationAudioControl } from "../speakers/LiveConversationAudioControl";
import { useLiveDisplayMode, type LiveDisplayMode } from "../subtitles/live-display-mode";

const DISPLAY_MODES: readonly LiveDisplayMode[] = ["smooth", "settled", "instant"];

export function ModToolbarSettingsCard({
  draft,
  applySettings,
  conversationId = null,
  onConversationSpeakersUpdated,
}: {
  draft: Settings;
  applySettings: ApplySettings;
  conversationId?: string | null;
  onConversationSpeakersUpdated?: () => void;
}) {
  const { t } = useTranslation();
  const [displayMode, setDisplayMode] = useLiveDisplayMode();
  const autoTranslateOn = draft.translation.mode === "automatic";

  return (
    <section
      className="system-settings-group mod-toolbar-settings-card"
      aria-labelledby="mod-toolbar-settings-title"
    >
      <div className="section-heading">
        <div>
          <Sparkles size={18} />
          <h3 id="mod-toolbar-settings-title">{t("modToolbarSettings.title")}</h3>
        </div>
      </div>
      <p className="mod-toolbar-settings-desc">{t("modToolbarSettings.desc")}</p>

      <div className="settings-toggle-list">
        <PreferenceToggle
          title={t("modToolbarSettings.autoTranslateTitle")}
          description={t("modToolbarSettings.autoTranslateDesc")}
          checked={autoTranslateOn}
          disabled={false}
          onChange={(enabled) =>
            applySettings((current) => ({
              ...current,
              translation: {
                ...current.translation,
                mode: enabled ? "automatic" : "manual",
              },
            }))
          }
        />
      </div>

      <div className="mod-toolbar-settings-row">
        <div className="mod-toolbar-settings-copy">
          <strong>{t("modToolbarSettings.displayModeTitle")}</strong>
          <small>{t("modToolbarSettings.displayModeDesc")}</small>
        </div>
        <div
          className="theme-toggle-group chatbox-segmented"
          role="group"
          aria-label={t("modToolbarSettings.displayModeTitle")}
        >
          {DISPLAY_MODES.map((mode) => (
            <button
              key={mode}
              type="button"
              className={displayMode === mode ? "active" : ""}
              aria-pressed={displayMode === mode}
              data-tooltip={t(`live.displayMode.${mode}Tip`)}
              onClick={() => setDisplayMode(mode)}
            >
              {t(`live.displayMode.${mode}`)}
            </button>
          ))}
        </div>
      </div>

      <div className="mod-toolbar-settings-row">
        <div className="mod-toolbar-settings-copy">
          <strong>{t("modToolbarSettings.toolsTitle")}</strong>
          <small>{t("modToolbarSettings.toolsDesc")}</small>
        </div>
        <div className="mod-toolbar-settings-pills">
          <LiveConversationAudioControl
            conversationId={conversationId}
            onConversationUpdated={onConversationSpeakersUpdated}
          />
          <LiveOscRelayControl />
          <GameOcrRaceControl />
        </div>
      </div>
    </section>
  );
}
