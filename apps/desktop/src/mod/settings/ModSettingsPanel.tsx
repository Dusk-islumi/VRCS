import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import type { AudioDevice } from "../../capture/types";
import type { PlayerAudioStart } from "../../capture/usePlayerAudioStart";
import { usePlatformCapabilities } from "../../core-client/capabilities";
import type { Health } from "../../core-client/types";
import type { DictionarySource } from "../../dictionary/types";
import { useApiProfileCatalog } from "../../providers/useApiProfileCatalog";
import { useAnkiSettings } from "../../settings/hooks/useAnkiSettings";
import { useAsrModels } from "../../settings/hooks/useAsrModels";
import { useDesktopPreferences } from "../../settings/hooks/useDesktopPreferences";
import { useSettingsDraft, type SettingsSaveHandler } from "../../settings/hooks/useSettingsDraft";
import { applyModelDefaults } from "../../settings/model-selection";
import type { ApiSettingsTab } from "../../settings/sections/ApiSettingsSection";
import { CaptureSettingsSection } from "../../settings/sections/CaptureSettingsSection";
import { OcrSettingsSection } from "../../settings/sections/OcrSettingsSection";
import { RecognitionSettingsSection } from "../../settings/sections/RecognitionSettingsSection";
import { TranslationSettingsSection } from "../../settings/sections/TranslationSettingsSection";
import { VrOverlaySettingsSection } from "../../settings/sections/VrOverlaySettingsSection";
import { createDebugRows } from "../../settings/settings-derived";
import type { ApplySettings, SettingsCategory } from "../../settings/settings-types";
import { audioSelectionErrors } from "../../settings/settings-validation";
import type { Settings } from "../../settings/types";
import type { AppUpdaterState } from "../../updates/useAppUpdater";
import {
  ModApiAndModelsSection,
  resolveModApiTab,
  type ModApiSettingsTab,
  type ModProvidersFocus,
} from "./ModApiAndModelsSection";
import { ModConnectionsSection } from "./ModConnectionsSection";
import { ModSettingsTabBar } from "./ModSettingsTabBar";
import { ModSystemSettingsSection } from "./ModSystemSettingsSection";
import {
  resolveModSettingsTarget,
  visibleModSettingsCategories,
  type ModSettingsCategory,
} from "./mod-settings-tab-order";

export type ModSettingsPanelProps = {
  initialCategory?: SettingsCategory;
  navigationTarget?: {
    category: SettingsCategory;
    apiTab?: ApiSettingsTab;
    token: number;
  } | null;
  settings: Settings;
  health: Health | null;
  playerAudioStart?: PlayerAudioStart;
  interfaceScale: number;
  devices: AudioDevice[];
  devicesReady: boolean;
  devicesError?: boolean;
  onStartMicrophoneTest: () => Promise<void>;
  onStopMicrophoneTest: () => Promise<void>;
  dictionaries: DictionarySource[];
  disabled: boolean;
  modelStatus: string;
  onRefresh: () => Promise<void>;
  onRefreshSettings: () => Promise<void>;
  onModelsChanged: () => Promise<void>;
  onInterfaceScaleChange: (value: number) => void;
  onSave: SettingsSaveHandler;
  onTestOsc: () => Promise<void>;
  onStartOnboarding: () => void;
  updater: AppUpdaterState;
  activeConversationId?: string | null;
  onConversationSpeakersUpdated?: () => void;
  onOpenGlossary?: () => void;
  onOpenLearningSettings?: () => void;
  /** Optional upstream SettingsPanel props kept for drop-in DesktopShell contract parity. */
  onImportDictionary?: (
    file: File,
    onProgress?: (progress: number) => void,
  ) => Promise<DictionarySource>;
  onDeleteDictionary?: (id: number) => Promise<void>;
  onClearSettingsError?: () => void;
};

export function ModSettingsPanel({
  initialCategory = "system",
  navigationTarget = null,
  settings,
  health,
  playerAudioStart,
  interfaceScale,
  devices,
  devicesReady,
  devicesError = false,
  onStartMicrophoneTest,
  onStopMicrophoneTest,
  dictionaries,
  disabled,
  modelStatus,
  onRefresh,
  onRefreshSettings,
  onModelsChanged,
  onInterfaceScaleChange,
  onSave,
  onTestOsc,
  onStartOnboarding,
  updater,
  activeConversationId,
  onConversationSpeakersUpdated,
  onOpenGlossary,
  onOpenLearningSettings,
}: ModSettingsPanelProps) {
  const { t, i18n } = useTranslation();
  const capabilities = usePlatformCapabilities();
  const locale = i18n.resolvedLanguage ?? "en-US";

  const initialResolution = resolveModSettingsTarget(
    navigationTarget?.category ?? initialCategory,
    settings.features,
  );
  const initialApiResolution = resolveModApiTab(navigationTarget?.apiTab);

  const [requestedCategory, setRequestedCategory] = useState<ModSettingsCategory>(() => (
    initialResolution.kind === "category" ? initialResolution.category : initialResolution.fallback
  ));
  const [apiTab, setApiTab] = useState<ModApiSettingsTab>(() => initialApiResolution.apiTab);
  const [providersFocus, setProvidersFocus] = useState<ModProvidersFocus | null>(
    () => initialApiResolution.providersFocus ?? null,
  );
  const [providersFocusToken, setProvidersFocusToken] = useState<number>(
    () => (initialApiResolution.providersFocus ? 1 : 0),
  );
  const [expandAboutToken, setExpandAboutToken] = useState<number>(
    () => (initialResolution.kind === "category" && initialResolution.expandAbout ? 1 : 0),
  );

  const initialRedirectHandledRef = useRef(false);
  const lastNavigationTokenRef = useRef<number | null>(navigationTarget?.token ?? null);

  const visibleCategories = visibleModSettingsCategories(settings.features);
  const activeCategory: ModSettingsCategory = visibleCategories.includes(requestedCategory)
    ? requestedCategory
    : (visibleCategories.includes("system") ? "system" : (visibleCategories[0] ?? "system"));

  useEffect(() => {
    if (activeCategory !== requestedCategory) setRequestedCategory(activeCategory);
  }, [activeCategory, requestedCategory]);

  // Handle legacy initialCategory redirect (glossary / learning) on first mount.
  useEffect(() => {
    if (initialRedirectHandledRef.current) return;
    initialRedirectHandledRef.current = true;
    const resolution = resolveModSettingsTarget(
      navigationTarget?.category ?? initialCategory,
      settings.features,
    );
    if (resolution.kind === "redirect_glossary") {
      if (settings.features.glossary && onOpenGlossary) {
        onOpenGlossary();
      } else {
        setRequestedCategory(resolution.fallback);
      }
      return;
    }
    if (resolution.kind === "redirect_learning") {
      if (settings.features.learning && onOpenLearningSettings) {
        onOpenLearningSettings();
      } else {
        setRequestedCategory(resolution.fallback);
      }
    }
  }, [
    initialCategory,
    navigationTarget?.category,
    onOpenGlossary,
    onOpenLearningSettings,
    settings.features,
  ]);

  // Handle subsequent navigationTarget changes (including deep links & legacy redirects).
  useEffect(() => {
    if (!navigationTarget) return;
    if (lastNavigationTokenRef.current === navigationTarget.token) return;
    lastNavigationTokenRef.current = navigationTarget.token;

    const resolution = resolveModSettingsTarget(navigationTarget.category, settings.features);
    if (resolution.kind === "redirect_glossary") {
      if (settings.features.glossary && onOpenGlossary) {
        onOpenGlossary();
      } else {
        setRequestedCategory(resolution.fallback);
      }
      return;
    }
    if (resolution.kind === "redirect_learning") {
      if (settings.features.learning && onOpenLearningSettings) {
        onOpenLearningSettings();
      } else {
        setRequestedCategory(resolution.fallback);
      }
      return;
    }

    setRequestedCategory(resolution.category);
    if (resolution.expandAbout) {
      setExpandAboutToken((current) => current + 1);
    }
    if (navigationTarget.apiTab) {
      const nextApi = resolveModApiTab(navigationTarget.apiTab);
      setApiTab(nextApi.apiTab);
      if (nextApi.providersFocus) {
        setProvidersFocus(nextApi.providersFocus);
        setProvidersFocusToken((current) => current + 1);
      }
    }
  }, [navigationTarget, onOpenGlossary, onOpenLearningSettings, settings.features]);

  const apiProfileCatalog = useApiProfileCatalog();
  const draftController = useSettingsDraft(settings, onSave);
  const desktop = useDesktopPreferences();
  const asr = useAsrModels({
    active: activeCategory === "recognition" || (activeCategory === "api" && apiTab === "providers"),
    settings,
    onModelsChanged,
    draftController,
    apiProfiles: apiProfileCatalog.profiles,
    providerDefinitions: apiProfileCatalog.providerDefinitions,
  });

  const recognitionModels = {
    directoryText: asr.modelDirectoryText,
    qwen: asr.qwenModels,
    qwenReady: asr.qwenModelsReady,
    qwenRuntime: asr.qwenRuntime,
    qwenMessage: asr.qwenMessage,
  };
  const recognitionActions = {
    updateAsr: asr.updateAsr,
    updateRecognitionSource: asr.updateRecognitionSource,
    updateRecognitionService: asr.updateRecognitionService,
    updateManagedQwen: asr.updateManagedQwen,
    updateVad: asr.updateVad,
    setModelDirectoryText: asr.setModelDirectoryText,
    updateModelDirectory: asr.updateModelDirectory,
    chooseModelDirectory: asr.chooseModelDirectory,
    downloadQwenModel: asr.downloadQwenModel,
    downloadQwenRuntime: asr.downloadQwenRuntime,
    cancelQwenRuntimeDownload: asr.cancelQwenRuntimeDownload,
    cancelQwenDownload: asr.cancelQwenDownload,
    verifyQwenModel: asr.verifyQwenModel,
    removeQwenModel: asr.removeQwenModel,
  };

  const openProviders = () => {
    setApiTab("providers");
    setProvidersFocus(null);
    setRequestedCategory("api");
  };
  const openLocalModels = () => {
    setApiTab("providers");
    setProvidersFocus("local");
    setProvidersFocusToken((current) => current + 1);
    setRequestedCategory("api");
  };
  const openModelAssignments = () => {
    setApiTab("models");
    setProvidersFocus(null);
    setRequestedCategory("api");
  };
  const handleApiTabChange = useCallback((nextTab: ModApiSettingsTab) => {
    setApiTab(nextTab);
    if (nextTab !== "providers") setProvidersFocus(null);
  }, []);
  const handleConsumeProvidersFocus = useCallback(() => {
    setProvidersFocus(null);
  }, []);

  const anki = useAnkiSettings({
    active: activeCategory === "connections" && settings.features.anki,
    settings,
    draftController,
  });

  const { draft, saveState } = draftController;
  const applySettings: ApplySettings = (update, afterSave, afterError) => draftController.applySettings(
    (current) => applyModelDefaults(update(current)),
    afterSave,
    afterError,
  );
  const sessionTranslation = health?.language_session && health.language_session.kind !== "global"
    ? health.language_session.translation
    : draft.translation;

  const outputDevices = devices.filter((device) => device.is_loopback);
  const microphoneDevices = devices.filter((device) => !device.is_loopback);
  const deviceErrors = devicesReady
    ? audioSelectionErrors(draft, devices, (key) => t(key))
    : [];

  const debugRows = createDebugRows({
    draft,
    modelStatus,
    disabled,
    outputDeviceCount: outputDevices.length,
    microphoneDeviceCount: microphoneDevices.length,
    dictionaryCount: dictionaries.length,
    locale,
    t,
  });

  return (
    <section className="settings-surface">
      <ModSettingsTabBar
        activeCategory={activeCategory}
        visibleCategories={visibleCategories}
        onChange={setRequestedCategory}
      />

      {activeCategory === "audio" && (
        <CaptureSettingsSection
          draft={draft}
          playerAudioStatus={health?.network_capture ?? health?.player_audio}
          playerAudioStart={playerAudioStart}
          chatboxStatus={health?.vrchat_chatbox}
          translation={sessionTranslation}
          profiles={apiProfileCatalog.profiles}
          onOpenTranslation={() => setRequestedCategory("translation")}
          devices={devices}
          devicesReady={devicesReady}
          devicesError={devicesError}
          microphoneRunning={Boolean(health?.capture_running && health.microphone_device)}
          transcriptionRunning={health?.capture_requested ?? false}
          microphoneTestRunning={health?.microphone_test_running ?? false}
          deviceErrors={deviceErrors}
          outputDevices={outputDevices}
          microphoneDevices={microphoneDevices}
          saveState={saveState}
          onRefresh={onRefresh}
          applySettings={applySettings}
          onStartMicrophoneTest={onStartMicrophoneTest}
          onStopMicrophoneTest={onStopMicrophoneTest}
        />
      )}

      {activeCategory === "recognition" && (
        <RecognitionSettingsSection
          draft={draft}
          apiProfiles={apiProfileCatalog.profiles}
          providerDefinitions={apiProfileCatalog.providerDefinitions}
          modelStatus={modelStatus}
          models={recognitionModels}
          actions={recognitionActions}
          onManageLocalModels={openLocalModels}
          onConfigureModels={openProviders}
        />
      )}

      {activeCategory === "translation" && (
        <TranslationSettingsSection
          draft={draft}
          apiProfiles={apiProfileCatalog.profiles}
          applySettings={applySettings}
          onOpenModelAssignments={openModelAssignments}
          onConfigureModels={openModelAssignments}
        />
      )}

      {activeCategory === "vr_overlay" && (
        <VrOverlaySettingsSection
          draft={draft}
          os={capabilities.desktop?.os}
          saveState={saveState}
          applySettings={applySettings}
        />
      )}

      {activeCategory === "vision" && (
        <OcrSettingsSection
          vrAvailable={settings.features.vr_overlay && Boolean(capabilities.desktop?.vr.scene_capture.supported)}
          draft={draft}
          profiles={apiProfileCatalog.profiles}
          applySettings={applySettings}
          onManageLocalModels={openLocalModels}
        />
      )}

      {activeCategory === "connections" && (
        <ModConnectionsSection
          features={settings.features}
          draft={draft}
          health={health}
          saveState={saveState}
          applySettings={applySettings}
          onTest={onTestOsc}
          anki={{
            status: anki.status,
            busy: anki.busy,
            message: anki.message,
            portText: anki.portText,
            portError: anki.portError,
            deckNames: anki.decks,
            modelOptions: anki.models,
            frontFieldOptions: anki.frontFields,
            backFieldOptions: anki.backFields,
            onLoadStatus: anki.loadStatus,
            onSetPortText: anki.setPortText,
            onCommitPort: anki.commitPort,
            onUpdate: anki.update,
          }}
        />
      )}

      {activeCategory === "api" && (
        <ModApiAndModelsSection
          settings={draft}
          profiles={apiProfileCatalog.profiles}
          applySettings={applySettings}
          onRefreshSettings={onRefreshSettings}
          onOpenRecognition={() => setRequestedCategory("recognition")}
          activeTab={apiTab}
          onTabChange={handleApiTabChange}
          providersFocus={providersFocus}
          providersFocusToken={providersFocusToken}
          onConsumeProvidersFocus={handleConsumeProvidersFocus}
          asrModels={recognitionModels}
          asrActions={recognitionActions}
          saveState={saveState}
          disabled={disabled}
        />
      )}

      {activeCategory === "system" && (
        <ModSystemSettingsSection
          desktopPreferences={desktop.desktopPreferences}
          desktopPreferencesReady={desktop.ready}
          uiLanguageSaving={desktop.uiLanguageSaving}
          desktopMessage={desktop.message}
          uiLanguagePreference={desktop.uiLanguagePreference}
          interfaceScale={interfaceScale}
          onUpdateDesktop={desktop.updateDesktop}
          onInterfaceScaleChange={onInterfaceScaleChange}
          onUpdateUiLanguage={desktop.updateUiLanguage}
          onboardingDisabled={health?.capture_requested ?? false}
          onStartOnboarding={onStartOnboarding}
          locale={locale}
          draft={draft}
          applySettings={applySettings}
          updater={updater}
          transcriptionRunning={health?.capture_requested ?? false}
          profiles={apiProfileCatalog.profiles}
          debugRows={debugRows}
          activeConversationId={activeConversationId}
          onConversationSpeakersUpdated={onConversationSpeakersUpdated}
          expandAboutToken={expandAboutToken}
        />
      )}
    </section>
  );
}
