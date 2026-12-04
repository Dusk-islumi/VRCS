import { useEffect, useRef, useState, type ReactNode } from "react";
import { Settings as SettingsIcon } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { DictionarySource } from "../../dictionary/types";
import { SettingsDialog } from "../../settings/components/SettingsDialog";
import { useDictionaryActions } from "../../settings/hooks/useDictionaryActions";
import { useSettingsDraft, type SettingsSaveHandler } from "../../settings/hooks/useSettingsDraft";
import { applyModelDefaults } from "../../settings/model-selection";
import { LearningSettingsSection } from "../../settings/sections/LearningSettingsSection";
import type { ApplySettings } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";

function ModLearningSettingsDialogBody({
  settings,
  locale,
  dictionaries,
  onSave,
  onImportDictionary,
  onDeleteDictionary,
  onClose,
}: {
  settings: Settings;
  locale: string;
  dictionaries: DictionarySource[];
  onSave: SettingsSaveHandler;
  onImportDictionary: (
    file: File,
    onProgress?: (progress: number) => void,
  ) => Promise<DictionarySource>;
  onDeleteDictionary: (id: number) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const draftController = useSettingsDraft(settings, onSave);
  const { draft } = draftController;
  const applySettings: ApplySettings = (update, afterSave, afterError) => draftController.applySettings(
    (current) => applyModelDefaults(update(current)),
    afterSave,
    afterError,
  );
  const dictionary = useDictionaryActions({
    locale,
    onImport: onImportDictionary,
    onDelete: onDeleteDictionary,
  });

  return (
    <div className="api-profile-editor mod-learning-settings-editor">
      <div className="api-profile-editor-content mod-learning-settings-dialog-body">
        <LearningSettingsSection
          settings={draft}
          locale={locale}
          selectionLookupEnabled={draft.dictionary.selection_lookup_enabled}
          dictionaries={dictionaries}
          dictionaryBusy={dictionary.busy}
          dictionaryMessage={dictionary.message}
          dictionaryMessageError={dictionary.messageError}
          dictionaryProgress={dictionary.progress}
          dictionaryFileRef={dictionary.fileInputRef}
          onSelectionLookupChange={(enabled) => applySettings((current) => ({
            ...current,
            dictionary: {
              ...current.dictionary,
              selection_lookup_enabled: enabled,
            },
          }))}
          onChooseDictionary={dictionary.choose}
          onRemoveDictionary={dictionary.remove}
        />
      </div>
      <div className="api-profile-editor-actions">
        <button className="primary-button" type="button" onClick={onClose}>
          {t("common.close")}
        </button>
      </div>
    </div>
  );
}

export function ModLearningWorkspaceShell({
  settings,
  locale,
  dictionaries,
  onSave,
  onImportDictionary,
  onDeleteDictionary,
  openRequested = false,
  onConsumeOpenRequest,
  children,
}: {
  settings: Settings | null;
  locale: string;
  dictionaries: DictionarySource[];
  onSave: SettingsSaveHandler;
  onImportDictionary: (
    file: File,
    onProgress?: (progress: number) => void,
  ) => Promise<DictionarySource>;
  onDeleteDictionary: (id: number) => Promise<void>;
  openRequested?: boolean;
  onConsumeOpenRequest?: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const [settingsOpen, setSettingsOpen] = useState(() => Boolean(openRequested));
  const triggerRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!openRequested) return;
    setSettingsOpen(true);
    onConsumeOpenRequest?.();
  }, [openRequested, onConsumeOpenRequest]);

  return (
    <div className="mod-learning-workspace-shell">
      <div className="mod-learning-shell-toolbar">
        <button
          ref={triggerRef}
          type="button"
          className="secondary-button mod-learning-settings-trigger"
          disabled={!settings}
          onClick={() => setSettingsOpen(true)}
        >
          <SettingsIcon size={15} aria-hidden="true" />
          <span>{t("learning.settings.title")}</span>
        </button>
      </div>
      <div className="mod-learning-shell-content">{children}</div>
      <SettingsDialog
        open={settingsOpen && Boolean(settings)}
        label={t("learning.settings.title")}
        saving={false}
        returnFocusRef={triggerRef}
        className="mod-learning-settings-dialog"
        autoFocus
        onClose={() => setSettingsOpen(false)}
      >
        {settings && (
          <ModLearningSettingsDialogBody
            settings={settings}
            locale={locale}
            dictionaries={dictionaries}
            onSave={onSave}
            onImportDictionary={onImportDictionary}
            onDeleteDictionary={onDeleteDictionary}
            onClose={() => setSettingsOpen(false)}
          />
        )}
      </SettingsDialog>
    </div>
  );
}
