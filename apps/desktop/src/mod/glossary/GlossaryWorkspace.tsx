import { BookOpenText, LoaderCircle } from "lucide-react";
import { useTranslation } from "react-i18next";

import { GlossaryEditor } from "../../settings/glossary/GlossaryEditor";
import { useSettingsDraft, type SettingsSaveHandler } from "../../settings/hooks/useSettingsDraft";
import { applyModelDefaults } from "../../settings/model-selection";
import { PreferenceToggle } from "../../settings/SettingsControls";
import type { ApplySettings } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";

function GlossaryWorkspaceContent({
  settings,
  onSave,
  onClearSettingsError,
}: {
  settings: Settings;
  onSave: SettingsSaveHandler;
  onClearSettingsError?: () => void;
}) {
  const { t } = useTranslation();
  const draftController = useSettingsDraft(settings, onSave);
  const { draft } = draftController;
  const applySettings: ApplySettings = (update, afterSave, afterError) => draftController.applySettings(
    (current) => applyModelDefaults(update(current)),
    afterSave,
    afterError,
  );
  const updateGlossary = (patch: Partial<Settings["glossary"]>) => applySettings((current) => ({
    ...current,
    glossary: { ...current.glossary, ...patch },
  }));

  return (
    <section
      className="settings-surface mod-glossary-workspace"
      aria-label={t("settings.glossary.title")}
    >
      <div className="settings-section settings-section-active glossary-section">
        <div className="section-heading">
          <div>
            <BookOpenText size={18} aria-hidden="true" />
            <h2>{t("settings.glossary.title")}</h2>
          </div>
        </div>

        <div className="settings-toggle-list glossary-usage-toggles">
          <PreferenceToggle
            title={t("settings.glossary.llmEnabled")}
            checked={draft.glossary.llm_enabled}
            disabled={false}
            onChange={(llm_enabled) => updateGlossary({ llm_enabled })}
          />
          <PreferenceToggle
            title={t("settings.glossary.asrEnabled")}
            checked={draft.glossary.asr_enabled}
            disabled={false}
            onChange={(asr_enabled) => updateGlossary({ asr_enabled })}
          />
        </div>

        <GlossaryEditor
          sources={draft.glossary.sources}
          disabled={false}
          onClearSettingsError={onClearSettingsError}
          onChange={(sources, afterSave, afterError) => applySettings((current) => ({
            ...current,
            glossary: { ...current.glossary, sources },
          }), afterSave, afterError)}
        />
      </div>
    </section>
  );
}

export function GlossaryWorkspace({
  settings,
  onSave,
  onClearSettingsError,
}: {
  settings: Settings | null;
  onSave: SettingsSaveHandler;
  onClearSettingsError?: () => void;
}) {
  const { t } = useTranslation();
  if (!settings) {
    return (
      <div className="empty-state" role="status">
        <LoaderCircle className="spinning" size={22} />
        <p>{t("common.loading")}</p>
      </div>
    );
  }

  return (
    <GlossaryWorkspaceContent
      settings={settings}
      onSave={onSave}
      onClearSettingsError={onClearSettingsError}
    />
  );
}
