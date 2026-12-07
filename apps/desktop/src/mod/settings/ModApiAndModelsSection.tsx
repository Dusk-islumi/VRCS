import { useEffect, useId, useRef, useState } from "react";
import { ChevronDown, Cloud, HardDrive, KeyRound } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { ApiProfileView } from "../../providers/types";
import type { ApiSettingsTab } from "../../settings/sections/ApiSettingsSection";
import { ApiManagementSettingsSection } from "../../settings/sections/ApiManagementSettingsSection";
import { LocalModelsSection } from "../../settings/sections/LocalModelsSection";
import { ModelAssignmentsSection } from "../../settings/sections/ModelAssignmentsSection";
import type {
  ApplySettings,
  RecognitionActions,
  RecognitionModels,
  SaveState,
} from "../../settings/settings-types";
import type { Settings } from "../../settings/types";

export type ModApiSettingsTab = "models" | "providers";
export type ModProvidersFocus = "profiles" | "local";

export function resolveModApiTab(tab?: ApiSettingsTab | ModApiSettingsTab): {
  apiTab: ModApiSettingsTab;
  providersFocus?: ModProvidersFocus;
} {
  if (tab === "local") return { apiTab: "providers", providersFocus: "local" };
  if (tab === "profiles") return { apiTab: "providers", providersFocus: "profiles" };
  if (tab === "providers") return { apiTab: "providers" };
  return { apiTab: "models" };
}

export function ModApiAndModelsSection({
  settings,
  profiles,
  applySettings,
  onRefreshSettings,
  onOpenRecognition,
  activeTab,
  onTabChange,
  providersFocus = null,
  providersFocusToken = 0,
  onConsumeProvidersFocus,
  asrModels,
  asrActions,
  saveState,
  disabled,
}: {
  settings: Settings;
  profiles: ApiProfileView[];
  applySettings: ApplySettings;
  onRefreshSettings: () => Promise<void>;
  onOpenRecognition: () => void;
  activeTab: ModApiSettingsTab;
  onTabChange: (tab: ModApiSettingsTab) => void;
  providersFocus?: ModProvidersFocus | null;
  providersFocusToken?: number;
  onConsumeProvidersFocus?: () => void;
  asrModels: RecognitionModels;
  asrActions: RecognitionActions;
  saveState: SaveState;
  disabled: boolean;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? "en-US";
  const [profilesExpanded, setProfilesExpanded] = useState(true);
  const [localExpanded, setLocalExpanded] = useState(true);
  const [highlightedFocus, setHighlightedFocus] = useState<ModProvidersFocus | null>(() => (
    activeTab === "providers" && providersFocusToken > 0 ? providersFocus : null
  ));
  const lastHandledFocusTokenRef = useRef(0);
  const profilesSectionRef = useRef<HTMLElement>(null);
  const localSectionRef = useRef<HTMLElement>(null);
  const profilesBodyId = useId();
  const localBodyId = useId();

  useEffect(() => {
    if (activeTab !== "providers") {
      setHighlightedFocus(null);
      return;
    }
    if (!providersFocus || providersFocusToken <= 0 || providersFocusToken === lastHandledFocusTokenRef.current) {
      return;
    }
    lastHandledFocusTokenRef.current = providersFocusToken;
    setHighlightedFocus(providersFocus);
    if (providersFocus === "local") {
      setLocalExpanded(true);
      localSectionRef.current?.scrollIntoView?.({ behavior: "smooth", block: "start" });
    } else if (providersFocus === "profiles") {
      setProfilesExpanded(true);
      profilesSectionRef.current?.scrollIntoView?.({ behavior: "smooth", block: "start" });
    }
    onConsumeProvidersFocus?.();
  }, [activeTab, onConsumeProvidersFocus, providersFocus, providersFocusToken]);

  const effectiveFocus = activeTab === "providers"
    && providersFocus
    && providersFocusToken > 0
    && providersFocusToken !== lastHandledFocusTokenRef.current
    ? providersFocus
    : highlightedFocus;

  return (
    <div
      className="settings-section settings-section-active api-settings-view mod-api-settings-view"
      id="settings-panel-api"
      role="tabpanel"
      aria-labelledby="settings-tab-api"
    >
      <div className="section-heading">
        <div>
          <KeyRound size={18} aria-hidden="true" />
          <h2>{t("settings.categories.api")}</h2>
        </div>
        <div
          className="theme-toggle-group api-settings-tabs"
          role="group"
          aria-label={t("settings.categories.api")}
        >
          {(["models", "providers"] as const).map((value) => (
            <button
              key={value}
              type="button"
              data-api-subtab={value}
              aria-pressed={activeTab === value}
              className={activeTab === value ? "active" : ""}
              onClick={() => onTabChange(value)}
            >
              {value === "models"
                ? t("settings.modelAssignments.models")
                : t("modSettings.api.providersTab")}
            </button>
          ))}
        </div>
      </div>

      {activeTab === "models" && (
        <ModelAssignmentsSection
          settings={settings}
          profiles={profiles}
          applySettings={applySettings}
        />
      )}

      {activeTab === "providers" && (
        <div
          className="mod-providers-stack"
          data-focused-provider-section={effectiveFocus ?? undefined}
        >
          <section
            ref={profilesSectionRef}
            id="mod-providers-profiles"
            data-provider-section="profiles"
            data-focused={effectiveFocus === "profiles" ? "true" : undefined}
            className="system-settings-group mod-collapsible-group mod-provider-group"
          >
            <button
              type="button"
              className="mod-collapsible-trigger"
              aria-expanded={profilesExpanded}
              aria-controls={profilesBodyId}
              onClick={() => {
                setHighlightedFocus(null);
                setProfilesExpanded((current) => !current);
              }}
            >
              <span className="mod-collapsible-title">
                <Cloud size={18} aria-hidden="true" />
                <h3>{t("settings.modelAssignments.profiles")}</h3>
                <span className="mod-collapsible-badge">
                  {t("modSettings.api.profileCount", { count: profiles.length })}
                </span>
              </span>
              <ChevronDown
                size={16}
                className={`mod-collapsible-chevron${profilesExpanded ? " expanded" : ""}`}
                aria-hidden="true"
              />
            </button>
            {profilesExpanded && (
              <div id={profilesBodyId} className="mod-collapsible-body mod-provider-group-body">
                <ApiManagementSettingsSection
                  settings={settings}
                  onRefreshSettings={onRefreshSettings}
                  onOpenRecognition={onOpenRecognition}
                  embedded
                />
              </div>
            )}
          </section>

          <section
            ref={localSectionRef}
            id="mod-providers-local"
            data-provider-section="local"
            data-focused={effectiveFocus === "local" ? "true" : undefined}
            className="system-settings-group mod-collapsible-group mod-provider-group"
          >
            <button
              type="button"
              className="mod-collapsible-trigger"
              aria-expanded={localExpanded}
              aria-controls={localBodyId}
              onClick={() => {
                setHighlightedFocus(null);
                setLocalExpanded((current) => !current);
              }}
            >
              <span className="mod-collapsible-title">
                <HardDrive size={18} aria-hidden="true" />
                <h3>{t("settings.recognition.localModels")}</h3>
              </span>
              <ChevronDown
                size={16}
                className={`mod-collapsible-chevron${localExpanded ? " expanded" : ""}`}
                aria-hidden="true"
              />
            </button>
            {localExpanded && (
              <div id={localBodyId} className="mod-collapsible-body mod-provider-group-body">
                <LocalModelsSection
                  settings={settings}
                  locale={locale}
                  disabled={disabled}
                  saveState={saveState}
                  models={asrModels}
                  actions={asrActions}
                  applySettings={applySettings}
                />
              </div>
            )}
          </section>
        </div>
      )}
    </div>
  );
}
