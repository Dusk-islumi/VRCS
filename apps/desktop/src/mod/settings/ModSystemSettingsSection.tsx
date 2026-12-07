import { invoke } from "@tauri-apps/api/core";
import {
  Blocks,
  ChevronDown,
  ChevronUp,
  HardDrive,
  Info,
  MessageSquareText,
  RefreshCw,
  Settings2,
  SlidersHorizontal,
  Sparkles,
} from "lucide-react";
import { useEffect, useId, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import {
  currentReducedMotionPreference,
  subscribeReducedMotionPreference,
  updateReducedMotionPreference,
} from "../../app/app-motion";
import {
  INTERFACE_SCALE_MAX,
  INTERFACE_SCALE_MIN,
  INTERFACE_SCALE_STEP,
  normalizeInterfaceScale,
} from "../../app/interface-scale";
import type { UiLanguagePreference } from "../../app/ui-language";
import { CapabilityNotice, usePlatformCapabilities } from "../../core-client/capabilities";
import { localeCatalog } from "../../i18n/catalog";
import type { ApiProfileView } from "../../providers/types";
import { PreferenceToggle, Select } from "../../settings/SettingsControls";
import { AboutSettingsSection } from "../../settings/sections/AboutSettingsSection";
import { ConversationTitleSettingsSection } from "../../settings/sections/ConversationTitleSettingsSection";
import { DebugSettingsSection } from "../../settings/sections/DebugSettingsSection";
import { StorageSettingsSection } from "../../settings/sections/StorageSettingsSection";
import type { ApplySettings, DebugRow } from "../../settings/settings-types";
import { DownloadSourceSettings } from "../../settings/system/DownloadSourceSettings";
import { FeatureSettingsCard } from "../../settings/system/FeatureSettingsCard";
import { ThemeSettings } from "../../settings/system/ThemeSettings";
import { TimeFormatSettings } from "../../settings/system/TimeFormatSettings";
import type { Settings } from "../../settings/types";
import type { DesktopPreferences } from "../../shell/desktop-preferences";
import { SoftwareUpdateSettings } from "../../updates/SoftwareUpdateSettings";
import type { AppUpdaterState } from "../../updates/useAppUpdater";
import { ModToolbarSettingsCard } from "../shell/ModToolbarSettingsCard";

type SystemGroupId =
  | "general"
  | "toolbar"
  | "conversations"
  | "features"
  | "storage"
  | "updates"
  | "about";

function ModCollapsibleGroup({
  id,
  title,
  icon,
  badge,
  open,
  onToggle,
  sectionRef,
  children,
}: {
  id: SystemGroupId;
  title: string;
  icon: ReactNode;
  badge?: string;
  open: boolean;
  onToggle: () => void;
  sectionRef?: React.RefObject<HTMLElement | null>;
  children: ReactNode;
}) {
  const contentId = useId();
  return (
    <section
      ref={sectionRef}
      className="system-settings-group mod-collapsible-group"
      data-system-group={id}
      data-expanded={open ? "true" : "false"}
    >
      <button
        type="button"
        className="mod-collapsible-trigger"
        aria-expanded={open}
        aria-controls={contentId}
        onClick={onToggle}
      >
        <span className="mod-collapsible-title">
          {icon}
          <h3>{title}</h3>
          {badge && <span className="mod-collapsible-badge">{badge}</span>}
        </span>
        <ChevronDown
          size={16}
          className={`mod-collapsible-chevron${open ? " expanded" : ""}`}
          aria-hidden="true"
        />
      </button>
      {open && (
        <div id={contentId} className="mod-collapsible-body">
          {children}
        </div>
      )}
    </section>
  );
}

export function ModSystemSettingsSection({
  desktopPreferences,
  desktopPreferencesReady,
  uiLanguageSaving,
  desktopMessage,
  uiLanguagePreference,
  interfaceScale,
  onUpdateDesktop,
  onInterfaceScaleChange,
  onUpdateUiLanguage,
  onboardingDisabled,
  onStartOnboarding,
  locale,
  draft,
  applySettings,
  updater,
  transcriptionRunning = false,
  profiles,
  debugRows,
  activeConversationId,
  onConversationSpeakersUpdated,
  initialExpandAbout = false,
  expandAboutToken = 0,
}: {
  desktopPreferences: DesktopPreferences;
  desktopPreferencesReady: boolean;
  uiLanguageSaving: boolean;
  desktopMessage: string;
  uiLanguagePreference: UiLanguagePreference;
  interfaceScale: number;
  onUpdateDesktop: (key: keyof DesktopPreferences, enabled: boolean) => Promise<void>;
  onInterfaceScaleChange: (value: number) => void;
  onUpdateUiLanguage: (preference: UiLanguagePreference) => Promise<void>;
  onboardingDisabled: boolean;
  onStartOnboarding: () => void;
  locale: string;
  draft: Settings;
  applySettings: ApplySettings;
  updater: AppUpdaterState;
  transcriptionRunning?: boolean;
  profiles: ApiProfileView[];
  debugRows: DebugRow[];
  activeConversationId?: string | null;
  onConversationSpeakersUpdated?: () => void;
  initialExpandAbout?: boolean;
  expandAboutToken?: number;
}) {
  const { t } = useTranslation();
  const { core, desktop } = usePlatformCapabilities();
  const reducedMotion = useSyncExternalStore(
    subscribeReducedMotionPreference,
    currentReducedMotionPreference,
  );
  const [interfaceScaleText, setInterfaceScaleText] = useState(() => String(interfaceScale));
  const [playerIdText, setPlayerIdText] = useState(() => draft.vrchat_player_id ?? "");
  const playerIdInputId = useId();
  const [shortcutsBusy, setShortcutsBusy] = useState(false);
  const [shortcutResult, setShortcutResult] = useState<{
    key: string;
    shortcuts?: string;
    error?: boolean;
  } | null>(null);
  const effectiveAboutToken = expandAboutToken > 0
    ? expandAboutToken
    : (initialExpandAbout ? 1 : 0);
  const [expandedGroups, setExpandedGroups] = useState<Record<SystemGroupId, boolean>>(() => ({
    general: true,
    toolbar: false,
    conversations: false,
    features: false,
    storage: false,
    updates: false,
    about: effectiveAboutToken > 0,
  }));
  const aboutGroupRef = useRef<HTMLElement>(null);
  const lastHandledAboutTokenRef = useRef(0);

  useEffect(() => {
    setInterfaceScaleText(String(interfaceScale));
  }, [interfaceScale]);
  useEffect(() => {
    setPlayerIdText(draft.vrchat_player_id ?? "");
  }, [draft.vrchat_player_id]);
  useEffect(() => {
    if (effectiveAboutToken <= 0 || effectiveAboutToken === lastHandledAboutTokenRef.current) return;
    lastHandledAboutTokenRef.current = effectiveAboutToken;
    setExpandedGroups((current) => (current.about ? current : { ...current, about: true }));
    aboutGroupRef.current?.scrollIntoView?.({ behavior: "smooth", block: "start" });
  }, [effectiveAboutToken]);

  const toggleGroup = (id: SystemGroupId) => {
    setExpandedGroups((current) => ({ ...current, [id]: !current[id] }));
  };

  const commitPlayerId = () => {
    const next = playerIdText.trim();
    setPlayerIdText(next);
    if (next !== (draft.vrchat_player_id ?? "")) {
      applySettings((current) => ({ ...current, vrchat_player_id: next }));
    }
  };

  const commitInterfaceScale = () => {
    if (!interfaceScaleText.trim() || !Number.isFinite(Number(interfaceScaleText))) {
      setInterfaceScaleText(String(interfaceScale));
      return;
    }
    const next = normalizeInterfaceScale(interfaceScaleText);
    setInterfaceScaleText(String(next));
    if (next !== interfaceScale) onInterfaceScaleChange(next);
  };

  const stepInterfaceScale = (direction: -1 | 1) => {
    const next = normalizeInterfaceScale(interfaceScale + direction * INTERFACE_SCALE_STEP);
    setInterfaceScaleText(String(next));
    if (next !== interfaceScale) onInterfaceScaleChange(next);
  };

  const authorizeShortcuts = async () => {
    if (
      shortcutsBusy
      || desktop?.os !== "linux"
      || desktop.session_type !== "wayland"
      || !desktop.global_shortcuts.available
    ) {
      return;
    }
    setShortcutsBusy(true);
    setShortcutResult(null);
    try {
      await invoke("desktop_capture_register_shortcuts");
    } catch (error) {
      const code = String(error);
      setShortcutResult({
        key: code === "capture.shortcuts_unavailable"
          ? "unavailable"
          : code === "capture.shortcuts_disabled"
            ? "disabled"
            : code === "desktop_vision.shortcut_conflict"
              ? "conflict"
              : "notCompleted",
        error: true,
      });
    } finally {
      setShortcutsBusy(false);
    }
  };

  const shortcutMessage = shortcutResult ?? (
    desktop?.global_shortcuts.available && desktop.shortcut_bindings?.length
      ? {
          key: "granted",
          shortcuts: desktop.shortcut_bindings.join(" · "),
          error: false,
        }
      : null
  );

  const version = updater.buildInfo?.version;
  const versionBadge = version ? t("modSettings.system.versionBadge", { version }) : undefined;
  const updateBadge = updater.hasUnreadUpdate || updater.update
    ? t("modSettings.system.updateAvailableBadge")
    : versionBadge;

  return (
    <div
      className="settings-section settings-section-active system-section mod-system-section"
      id="settings-panel-system"
      role="tabpanel"
      aria-labelledby="settings-tab-system"
    >
      <div className="section-heading system-page-heading">
        <div>
          <SlidersHorizontal size={18} aria-hidden="true" />
          <h2>{t("settings.system.title")}</h2>
        </div>
      </div>

      <div className="system-settings-list mod-system-settings-list">
        <ModCollapsibleGroup
          id="general"
          title={t("settings.system.general")}
          icon={<Settings2 size={18} aria-hidden="true" />}
          open={expandedGroups.general}
          onToggle={() => toggleGroup("general")}
        >
          {desktopMessage && (
            <p className="settings-validation-error" role="alert">{desktopMessage}</p>
          )}
          <div className="system-text-setting">
            <div>
              <label htmlFor={playerIdInputId}>
                <strong>{t("settings.system.vrchatPlayerId")}</strong>
              </label>
            </div>
            <input
              id={playerIdInputId}
              type="text"
              maxLength={128}
              value={playerIdText}
              placeholder={t("settings.system.vrchatPlayerIdPlaceholder")}
              onChange={(event) => setPlayerIdText(event.target.value)}
              onBlur={commitPlayerId}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  event.currentTarget.blur();
                }
              }}
            />
          </div>
          <div className="system-select-setting">
            <div>
              <strong>{t("settings.system.language")}</strong>
            </div>
            <Select
              label={t("settings.system.language")}
              value={uiLanguagePreference}
              options={[
                { value: "system", label: t("settings.system.followSystem") },
                ...localeCatalog.map(({ _meta }) => ({
                  value: _meta.locale,
                  label: _meta.name,
                })),
              ]}
              disabled={uiLanguageSaving}
              hideLabel
              onChange={(value) => void onUpdateUiLanguage(value as UiLanguagePreference)}
            />
          </div>
          <DownloadSourceSettings
            source={draft.storage.model_download_source}
            onChange={(source) => applySettings((current) => ({
              ...current,
              storage: { ...current.storage, model_download_source: source },
            }))}
          />
          <ThemeSettings />
          <TimeFormatSettings />
          <div className="system-scale-setting">
            <div>
              <strong>{t("settings.system.interfaceScale")}</strong>
            </div>
            <div className="system-scale-input" role="group" aria-label={t("settings.system.interfaceScale")}>
              <span className="system-scale-value">
                <input
                  type="number"
                  inputMode="numeric"
                  min={INTERFACE_SCALE_MIN}
                  max={INTERFACE_SCALE_MAX}
                  step={INTERFACE_SCALE_STEP}
                  value={interfaceScaleText}
                  aria-label={t("settings.system.interfaceScale")}
                  onChange={(event) => {
                    const text = event.currentTarget.value;
                    const value = event.currentTarget.valueAsNumber;
                    setInterfaceScaleText(text);
                    if (
                      Number.isFinite(value)
                      && value >= INTERFACE_SCALE_MIN
                      && value <= INTERFACE_SCALE_MAX
                      && value % INTERFACE_SCALE_STEP === 0
                    ) {
                      onInterfaceScaleChange(value);
                    }
                  }}
                  onBlur={commitInterfaceScale}
                  onKeyDown={(event) => {
                    if (event.key === "ArrowUp" || event.key === "ArrowDown") {
                      event.preventDefault();
                      stepInterfaceScale(event.key === "ArrowUp" ? 1 : -1);
                    }
                    if (event.key === "Enter") event.currentTarget.blur();
                  }}
                />
                <em aria-hidden="true">%</em>
              </span>
              <span className="system-scale-stepper">
                <button
                  type="button"
                  disabled={interfaceScale >= INTERFACE_SCALE_MAX}
                  aria-label={`${t("settings.system.interfaceScale")} +${INTERFACE_SCALE_STEP}%`}
                  data-tooltip={`+${INTERFACE_SCALE_STEP}%`}
                  onClick={() => stepInterfaceScale(1)}
                >
                  <ChevronUp size={13} strokeWidth={2} />
                </button>
                <button
                  type="button"
                  disabled={interfaceScale <= INTERFACE_SCALE_MIN}
                  aria-label={`${t("settings.system.interfaceScale")} -${INTERFACE_SCALE_STEP}%`}
                  data-tooltip={`-${INTERFACE_SCALE_STEP}%`}
                  onClick={() => stepInterfaceScale(-1)}
                >
                  <ChevronDown size={13} strokeWidth={2} />
                </button>
              </span>
            </div>
          </div>
          <div className="settings-toggle-list">
            <PreferenceToggle
              title={t("settings.system.reduceMotion")}
              checked={reducedMotion}
              disabled={false}
              onChange={updateReducedMotionPreference}
            />
            <PreferenceToggle
              title={t("settings.system.launchAtStartup")}
              checked={desktopPreferences.launchAtStartup}
              disabled={!desktopPreferencesReady}
              onChange={(enabled) => void onUpdateDesktop("launchAtStartup", enabled)}
            />
            <PreferenceToggle
              title={t("settings.system.runAsAdministrator")}
              checked={desktopPreferences.runAsAdministrator}
              disabled={!desktopPreferencesReady || core?.os !== "windows"}
              description={core?.os !== "windows" ? t("platform.windows_only") : undefined}
              onChange={(enabled) => void onUpdateDesktop("runAsAdministrator", enabled)}
            />
            <PreferenceToggle
              title={t("settings.system.minimizeToTray")}
              checked={desktopPreferences.minimizeToTray}
              disabled={!desktopPreferencesReady}
              onChange={(enabled) => void onUpdateDesktop("minimizeToTray", enabled)}
            />
          </div>
          {desktop?.os === "linux" && desktop.session_type === "wayland" && desktop.global_shortcuts.supported && (
            <div className="system-onboarding-setting">
              <div>
                <strong>{t("settings.system.shortcutAuthorization.title")}</strong>
                {!desktop.global_shortcuts.available && (
                  <CapabilityNotice capability={desktop.global_shortcuts} />
                )}
                {shortcutMessage && (
                  <p
                    className={shortcutMessage.error ? "settings-validation-error" : "settings-inline-message"}
                    role={shortcutMessage.error ? "alert" : "status"}
                  >
                    {t(`settings.system.shortcutAuthorization.${shortcutMessage.key}`, {
                      shortcuts: shortcutMessage.shortcuts,
                    })}
                  </p>
                )}
              </div>
              <button
                className="secondary-button"
                type="button"
                disabled={shortcutsBusy || !desktop.global_shortcuts.available}
                onClick={() => void authorizeShortcuts()}
              >
                {t(shortcutsBusy
                  ? "settings.system.shortcutAuthorization.busy"
                  : "settings.system.shortcutAuthorization.authorize")}
              </button>
            </div>
          )}
          <div className="system-onboarding-setting">
            <div>
              <strong>{t("settings.system.runOnboarding")}</strong>
            </div>
            <button
              className="secondary-button"
              type="button"
              disabled={onboardingDisabled}
              onClick={onStartOnboarding}
            >
              {t(onboardingDisabled
                ? "settings.system.runOnboardingStopFirst"
                : "settings.system.runOnboardingAction")}
            </button>
          </div>
        </ModCollapsibleGroup>

        <ModCollapsibleGroup
          id="toolbar"
          title={t("modToolbarSettings.title")}
          icon={<Sparkles size={18} aria-hidden="true" />}
          open={expandedGroups.toolbar}
          onToggle={() => toggleGroup("toolbar")}
        >
          <ModToolbarSettingsCard
            draft={draft}
            applySettings={applySettings}
            conversationId={activeConversationId}
            onConversationSpeakersUpdated={onConversationSpeakersUpdated}
          />
        </ModCollapsibleGroup>

        <ModCollapsibleGroup
          id="conversations"
          title={t("settings.conversationTitles.title")}
          icon={<MessageSquareText size={18} aria-hidden="true" />}
          open={expandedGroups.conversations}
          onToggle={() => toggleGroup("conversations")}
        >
          <ConversationTitleSettingsSection
            config={draft.conversation_titles}
            profiles={profiles}
            onChange={(patch) => applySettings((current) => ({
              ...current,
              conversation_titles: { ...current.conversation_titles, ...patch },
            }))}
          />
        </ModCollapsibleGroup>

        <ModCollapsibleGroup
          id="features"
          title={t("settings.features.title")}
          icon={<Blocks size={18} aria-hidden="true" />}
          open={expandedGroups.features}
          onToggle={() => toggleGroup("features")}
        >
          <FeatureSettingsCard
            features={draft.features}
            disabled={false}
            onUpdate={(update, afterError) => applySettings(
              (current) => ({ ...current, features: update(current.features) }),
              undefined,
              afterError,
            )}
          />
        </ModCollapsibleGroup>

        <ModCollapsibleGroup
          id="storage"
          title={t("settings.storage.title")}
          icon={<HardDrive size={18} aria-hidden="true" />}
          open={expandedGroups.storage}
          onToggle={() => toggleGroup("storage")}
        >
          <StorageSettingsSection
            locale={locale}
            draft={draft}
            applySettings={applySettings}
          />
        </ModCollapsibleGroup>

        <ModCollapsibleGroup
          id="updates"
          title={t("updates.title")}
          icon={<RefreshCw size={18} aria-hidden="true" />}
          badge={updateBadge}
          open={expandedGroups.updates}
          onToggle={() => toggleGroup("updates")}
        >
          <SoftwareUpdateSettings
            updater={updater}
            transcriptionRunning={transcriptionRunning}
          />
        </ModCollapsibleGroup>

        <DebugSettingsSection rows={debugRows} />

        <ModCollapsibleGroup
          id="about"
          title={t("settings.categories.about")}
          icon={<Info size={18} aria-hidden="true" />}
          badge={versionBadge}
          open={expandedGroups.about}
          onToggle={() => toggleGroup("about")}
          sectionRef={aboutGroupRef}
        >
          <AboutSettingsSection version={version} />
        </ModCollapsibleGroup>
      </div>
    </div>
  );
}
