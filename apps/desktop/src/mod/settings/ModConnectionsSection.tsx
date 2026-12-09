import { Link } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { AnkiStatus } from "../../anki/types";
import type { Health } from "../../core-client/types";
import { AnkiSettingsSection } from "../../settings/sections/AnkiSettingsSection";
import type { ApplySettings, SaveState, SettingOption } from "../../settings/settings-types";
import { ExternalApiSettingsCard } from "../../settings/system/ExternalApiSettingsCard";
import { VrcxIntegrationSettingsCard } from "../../settings/system/VrcxIntegrationSettingsCard";
import type { Settings } from "../../settings/types";
import { ModVrchatOutputHub } from "../osc/ModVrchatOutputHub";

export function ModConnectionsSection({
  draft,
  features,
  health,
  saveState,
  applySettings,
  onTest,
  anki,
}: {
  draft: Settings;
  features: Settings["features"];
  health: Health | null;
  saveState: SaveState;
  applySettings: ApplySettings;
  onTest: () => Promise<void>;
  anki: {
    status: AnkiStatus | null;
    busy: boolean;
    message: string;
    portText: string;
    portError: string;
    deckNames: string[];
    modelOptions: SettingOption[];
    frontFieldOptions: SettingOption[];
    backFieldOptions: SettingOption[];
    onLoadStatus: () => Promise<void>;
    onSetPortText: (value: string) => void;
    onCommitPort: () => void;
    onUpdate: <K extends keyof Settings["anki"]>(key: K, value: Settings["anki"][K]) => void;
  };
}) {
  const { t } = useTranslation();

  const updateExternalApi = (patch: Partial<Settings["external_api"]>) => {
    applySettings((current) => ({
      ...current,
      external_api: { ...current.external_api, ...patch },
    }));
  };

  const updateVrcx = (patch: Partial<Settings["vrcx"]>) => {
    applySettings((current) => ({
      ...current,
      vrcx: { ...current.vrcx, ...patch },
    }));
  };

  return (
    <div
      className="settings-section settings-section-active connections-section"
      id="settings-panel-connections"
      role="tabpanel"
      aria-labelledby="settings-tab-connections"
    >
      <div className="section-heading connections-page-heading">
        <div>
          <Link size={18} />
          <h2>{t("settings.connections.title")}</h2>
        </div>
      </div>
      <div className="connections-settings-list">
        <ModVrchatOutputHub
          draft={draft}
          health={health}
          saveState={saveState}
          applySettings={applySettings}
          onTestOsc={onTest}
        />
        {features.anki && (
          <AnkiSettingsSection
            draft={draft}
            status={anki.status}
            busy={anki.busy}
            message={anki.message}
            portText={anki.portText}
            portError={anki.portError}
            deckNames={anki.deckNames}
            modelOptions={anki.modelOptions}
            frontFieldOptions={anki.frontFieldOptions}
            backFieldOptions={anki.backFieldOptions}
            onLoadStatus={anki.onLoadStatus}
            onSetPortText={anki.onSetPortText}
            onCommitPort={anki.onCommitPort}
            onUpdate={anki.onUpdate}
          />
        )}
        {features.vrcx && (
          <VrcxIntegrationSettingsCard
            config={draft.vrcx}
            saveState={saveState}
            onChange={updateVrcx}
          />
        )}
        {features.external_api && (
          <ExternalApiSettingsCard
            config={draft.external_api}
            saveState={saveState}
            onChange={updateExternalApi}
          />
        )}
      </div>
    </div>
  );
}
