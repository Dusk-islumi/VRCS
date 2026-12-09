import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { ConversationSummary } from "../../src/conversations/conversations.ts";
import {
  DEFAULT_MOD_SETTINGS_TAB_ORDER,
  moveModSettingsTab,
  parseModSettingsTabOrder,
  readModSettingsTabOrder,
  resolveModSettingsTarget,
  saveModSettingsTabOrder,
  visibleModSettingsCategories,
} from "../../src/mod/settings/mod-settings-tab-order.ts";
import { DEFAULT_FEATURE_SETTINGS } from "../../src/settings/feature-availability.ts";
import type { Settings } from "../../src/settings/types.ts";
import { DEFAULT_VISION_SETTINGS } from "../../src/settings/vision-settings.ts";
import { DEFAULT_OCR_SETTINGS, DEFAULT_VR_OVERLAY_SETTINGS } from "../../src/settings/vr-overlay-settings.ts";
import type { AppUpdaterState } from "../../src/updates/useAppUpdater.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

function installTestBrowserEnv(
  t: test.TestContext,
  options: {
    fetchImpl?: (url: string, init?: RequestInit) => Promise<Response>;
    initialStorage?: Record<string, string>;
    throwStorage?: boolean;
  } = {},
) {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevDocument = (globalThis as Record<string, unknown>).document;
  const prevLocalStorage = (globalThis as Record<string, unknown>).localStorage;
  const prevFetch = globalThis.fetch;

  const storageMap = new Map<string, string>(Object.entries(options.initialStorage ?? {}));
  const fakeStorage = {
    getItem(key: string) {
      if (options.throwStorage) throw new Error("storage unavailable");
      return storageMap.has(key) ? storageMap.get(key)! : null;
    },
    setItem(key: string, value: string) {
      if (options.throwStorage) throw new Error("storage unavailable");
      storageMap.set(key, String(value));
    },
    removeItem(key: string) {
      storageMap.delete(key);
    },
    clear() {
      storageMap.clear();
    },
    get length() {
      return storageMap.size;
    },
    key(index: number) {
      return [...storageMap.keys()][index] ?? null;
    },
  };

  const fakeWindow = {
    innerWidth: 1280,
    innerHeight: 800,
    localStorage: fakeStorage,
    setTimeout: () => 1,
    clearTimeout: () => {},
    setInterval: () => 1,
    clearInterval: () => {},
    requestAnimationFrame(fn: () => void) {
      fn();
      return 1;
    },
    cancelAnimationFrame() {},
    addEventListener() {},
    removeEventListener() {},
    dispatchEvent() {
      return true;
    },
    matchMedia() {
      return { matches: false, addEventListener() {}, removeEventListener() {} };
    },
  };

  Object.assign(globalThis, {
    window: fakeWindow,
    localStorage: fakeStorage,
    document: {
      body: { style: { overflow: "" } },
      documentElement: {
        dataset: {} as Record<string, string>,
        attrs: new Map<string, string>(),
        getAttribute(name: string) {
          return (this.attrs as Map<string, string>).get(name) ?? null;
        },
        setAttribute(name: string, val: string) {
          (this.attrs as Map<string, string>).set(name, val);
        },
        removeAttribute(name: string) {
          (this.attrs as Map<string, string>).delete(name);
        },
        style: { setProperty() {}, removeProperty() {}, colorScheme: "" },
      },
      querySelector() {
        return null;
      },
      addEventListener() {},
      removeEventListener() {},
    },
    fetch: (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (options.fetchImpl) return options.fetchImpl(url, init);
      return Promise.resolve(new Response("{}", { status: 200, headers: { "Content-Type": "application/json" } }));
    },
  });

  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    if (prevDocument === undefined) Reflect.deleteProperty(globalThis, "document");
    else Object.assign(globalThis, { document: prevDocument });
    if (prevLocalStorage === undefined) Reflect.deleteProperty(globalThis, "localStorage");
    else Object.assign(globalThis, { localStorage: prevLocalStorage });
    globalThis.fetch = prevFetch;
  });

  return { storageMap };
}

function makeSettings(overrides: Partial<Settings> = {}): Settings {
  return {
    schema_version: 50,
    model_defaults: {
      text: { profile_id: null, model: "" },
      translation: { profile_id: null, model: "" },
      vision: { profile_id: null, model: "" },
    },
    learning_ai: { profile_id: null, model: "", use_default_model: true, thinking_enabled: false },
    vrchat_chatbox: { enabled: false },
    vrchat_context: {
      include_in_asr_context: false,
      include_in_translation_context: false,
      include_world_name: true,
    },
    vrchat_player_id: "",
    conversation_titles: { auto_generate: false, profile_id: null, model: "", output_language: "auto" },
    features: { ...DEFAULT_FEATURE_SETTINGS },
    server: { host: "127.0.0.1", port: 8766 },
    storage: {
      database_path: "data/vrcs.db",
      model_directory: "models/asr",
      subtitle_history_max_bytes: 100 * 1024 * 1024,
      model_download_source: "auto",
    },
    audio: {
      sample_rate: 16_000,
      output: { mode: "system", device_id: null, trigger_threshold_dbfs: -45 },
      microphone: { mode: "default", device_id: null, trigger_threshold_dbfs: -45 },
    },
    vad: { endpointing: "silence", silence_seconds: 0.4, max_speech_seconds: 6 },
    asr: {
      backend: "qwen_local_managed",
      speaker_languages: [],
      microphone_languages: [],
      managed_qwen: { package_id: "qwen3-asr-0.6b-q8_0", device: "auto" },
      active_profile_id: null,
      service_settings: {},
    },
    translation: {
      mode: "automatic",
      speaker_targets: [{ target_language: "zh-Hans", profile_id: null, model: "", thinking_enabled: false }],
      microphone_targets: [{ target_language: "en", profile_id: null, model: "", thinking_enabled: false }],
      prompt: {
        system_prompt: "",
        context_enabled: false,
        include_speaker: true,
        include_microphone: true,
        include_chatbox: true,
        max_messages: 5,
        max_chars: 4000,
      },
    },
    local_translation: { device: "cpu" },
    language_presets: [],
    glossary: { llm_enabled: true, asr_enabled: false, sources: [] },
    osc: {
      enabled: false,
      port: 9000,
      mute_sync_enabled: true,
      preserve_original_text: true,
      translation_strategy: "preferred_only",
    },
    unitext: {
      enabled: false,
      port: 9000,
      tier: "auto",
      interval_ms: 150,
      include_microphone: true,
      include_speaker: true,
      preserve_original_text: true,
      show_player_id: true,
      mute_sync_enabled: true,
      clear_after_seconds: 30,
    },
    dictionary: { selection_lookup_enabled: true },
    anki: {
      enabled: true,
      port: 8765,
      deck: "VRCS",
      model: "Basic",
      front_field: "Front",
      back_field: "Back",
    },
    external_api: { enabled: false, host: "127.0.0.1", port: 8767, require_token: false },
    vrcx: { enabled: false, port: 22500, include_in_llm_context: false, include_in_asr_context: false },
    vr_overlay: DEFAULT_VR_OVERLAY_SETTINGS,
    ocr: DEFAULT_OCR_SETTINGS,
    vision: DEFAULT_VISION_SETTINGS,
    ...overrides,
  };
}

function makeUpdater(version = "0.4.7"): AppUpdaterState {
  return {
    buildInfo: {
      version,
      os: "windows",
      variant: "standard",
      updaterAvailable: true,
      canInstall: true,
    },
    automaticChecks: true,
    receiveNightlyUpdates: false,
    preferenceReady: true,
    preferenceSaving: false,
    preferenceError: null,
    phase: "upToDate",
    update: null,
    liveNotes: null,
    liveNotesLoading: false,
    skippedVersion: null,
    hasUnreadUpdate: false,
    noticeVisible: false,
    detailsOpen: false,
    downloadedBytes: 0,
    totalBytes: null,
    downloadSpeedBytesPerSec: null,
    lastCheckedAt: null,
    errorCode: null,
    check: async () => {},
    install: async () => {},
    retry: async () => {},
    dismissNotice: () => {},
    openDetails: () => {},
    closeDetails: () => {},
    skipCurrentUpdate: async () => {},
    clearSkippedVersion: async () => {},
    setAutomaticChecks: async () => {},
    setReceiveNightlyUpdates: async () => {},
  };
}

function makeConversations(): ConversationSummary[] {
  const now = Date.now();
  return [{
    id: "conv-1",
    title: "Test World",
    icon: "message",
    customized: false,
    hasCustomTitle: false,
    summaryTitle: null,
    titleStatus: "idle",
    titleError: null,
    startedAt: new Date(now - 60_000).toISOString(),
    endedAt: null,
    updatedAt: new Date(now - 10_000).toISOString(),
    subtitleCount: 4,
    active: true,
  }];
}

const MOD_SETTINGS_PANEL_PATH = fileURLToPath(
  new URL("../../src/mod/settings/ModSettingsPanel.tsx", import.meta.url),
);
const MOD_SIDEBAR_PATH = fileURLToPath(
  new URL("../../src/mod/shell/ModConversationSidebar.tsx", import.meta.url),
);
const GLOSSARY_WORKSPACE_PATH = fileURLToPath(
  new URL("../../src/mod/glossary/GlossaryWorkspace.tsx", import.meta.url),
);
const LEARNING_SHELL_PATH = fileURLToPath(
  new URL("../../src/mod/learning/ModLearningWorkspaceShell.tsx", import.meta.url),
);
const MOD_SYSTEM_SECTION_PATH = fileURLToPath(
  new URL("../../src/mod/settings/ModSystemSettingsSection.tsx", import.meta.url),
);
const DESKTOP_SHELL_PATH = fileURLToPath(
  new URL("../../src/app/DesktopShell.tsx", import.meta.url),
);
const MOD_SHELL_STATE_PATH = fileURLToPath(
  new URL("../../src/mod/shell/useModShellState.ts", import.meta.url),
);

test("mod-settings-tab-order migrates legacy 11-tab localStorage, ignores removed/unknown IDs, handles broken JSON, and preserves valid custom order", (t) => {
  const env = installTestBrowserEnv(t, {
    initialStorage: {
      "vrcs.settingsTabOrder": JSON.stringify([
        "glossary",
        "system",
        "learning",
        "api",
        "about",
        "unknown_tab",
        42,
        null,
        "translation",
        "audio",
      ]),
    },
  });

  // Preserves user order for remaining valid tabs and appends missing ones in default 8-tab order
  const migrated = readModSettingsTabOrder();
  assert.deepEqual(migrated, [
    "system",
    "api",
    "translation",
    "audio",
    "recognition",
    "vr_overlay",
    "vision",
    "connections",
  ]);
  assert.equal(migrated.length, 8);
  assert.ok(!migrated.includes("glossary" as never));
  assert.ok(!migrated.includes("learning" as never));
  assert.ok(!migrated.includes("about" as never));

  // Corrupted JSON or non-array safely falls back to default 8-tab order without throwing
  assert.deepEqual(parseModSettingsTabOrder("{broken json"), [...DEFAULT_MOD_SETTINGS_TAB_ORDER]);
  assert.deepEqual(parseModSettingsTabOrder("12345"), [...DEFAULT_MOD_SETTINGS_TAB_ORDER]);
  assert.deepEqual(parseModSettingsTabOrder(null), [...DEFAULT_MOD_SETTINGS_TAB_ORDER]);

  // Drag reorder + save persists clean 8-tab order
  const moved = moveModSettingsTab(migrated, "connections", "system");
  assert.equal(moved[0], "connections");
  saveModSettingsTabOrder(moved);
  assert.deepEqual(JSON.parse(env.storageMap.get("vrcs.settingsTabOrder") ?? "[]"), moved);

  // Resolution covers legacy categories, ocr alias, and feature-gated/unknown fallbacks
  const allOn = { ...DEFAULT_FEATURE_SETTINGS };
  assert.deepEqual(resolveModSettingsTarget("ocr", allOn), { kind: "category", category: "vision" });
  assert.deepEqual(resolveModSettingsTarget("about", allOn), {
    kind: "category",
    category: "system",
    expandAbout: true,
  });
  assert.deepEqual(resolveModSettingsTarget("glossary", allOn), {
    kind: "redirect_glossary",
    fallback: "system",
  });
  assert.deepEqual(resolveModSettingsTarget("learning", allOn), {
    kind: "redirect_learning",
    fallback: "system",
  });
  assert.deepEqual(resolveModSettingsTarget("does_not_exist", allOn), {
    kind: "category",
    category: "system",
  });

  const visionAndVrOff = {
    ...DEFAULT_FEATURE_SETTINGS,
    vr_overlay: false,
    ocr: false,
    visual_question_answering: false,
  };
  assert.deepEqual(visibleModSettingsCategories(visionAndVrOff), [
    "audio",
    "recognition",
    "translation",
    "connections",
    "api",
    "system",
  ]);
  assert.deepEqual(resolveModSettingsTarget("vr_overlay", visionAndVrOff), {
    kind: "category",
    category: "system",
  });
  assert.deepEqual(resolveModSettingsTarget("ocr", visionAndVrOff), {
    kind: "category",
    category: "system",
  });
});

test("mod-settings-tab-order gracefully handles unavailable localStorage without throwing", (t) => {
  installTestBrowserEnv(t, { throwStorage: true });
  assert.deepEqual(readModSettingsTabOrder(), [...DEFAULT_MOD_SETTINGS_TAB_ORDER]);
  assert.doesNotThrow(() => saveModSettingsTabOrder([...DEFAULT_MOD_SETTINGS_TAB_ORDER]));
});

test("ModSettingsPanel renders exact 8 tabs, preserves Vision label, handles about/ocr/glossary/learning migrations, API 2 sub-tabs + deep links + useAsrModels activation, and collapsible System groups", async (t) => {
  const fetchedUrls: string[] = [];
  installTestBrowserEnv(t, {
    fetchImpl: async (url) => {
      fetchedUrls.push(url);
      if (url.includes("/api/profile")) {
        return new Response(JSON.stringify({ profiles: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.includes("/api/providers")) {
        return new Response(JSON.stringify({ providers: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.includes("/api/local-engine/models")) {
        return new Response(JSON.stringify({ models: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith("/api/asr/local-models/qwen")) {
        return new Response(JSON.stringify([]), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith("/api/asr/local-models/qwen/runtime")) {
        return new Response(JSON.stringify({
          installation: { status: "installed", update_available: false },
          runtime: { status: "ready" },
        }), { status: 200, headers: { "Content-Type": "application/json" } });
      }
      return new Response("{}", { status: 404, headers: { "Content-Type": "application/json" } });
    },
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModSettingsPanel: React.ComponentType<Record<string, unknown>>;
  }>(MOD_SETTINGS_PANEL_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const makePanelProps = (overrides: Record<string, unknown> = {}) => ({
    initialCategory: "system",
    navigationTarget: null,
    settings: makeSettings(),
    health: null,
    interfaceScale: 100,
    devices: [],
    devicesReady: true,
    onStartMicrophoneTest: async () => {},
    onStopMicrophoneTest: async () => {},
    dictionaries: [],
    disabled: false,
    modelStatus: "ready",
    onRefresh: async () => {},
    onRefreshSettings: async () => {},
    onModelsChanged: async () => {},
    onInterfaceScaleChange: () => {},
    onSave: async (next: Settings) => next,
    onTestOsc: async () => {},
    onStartOnboarding: () => {},
    updater: makeUpdater("0.4.7"),
    ...overrides,
  });

  // 1. Mount on default "system": exactly 8 tabs, Vision keeps "视觉", System groups collapsible (general open, about closed)
  const initial = renderer.mount(React.createElement(mod.ModSettingsPanel, makePanelProps()));
  const tabs = initial.elements.filter((el) => el.type === "button" && el.props.role === "tab");
  const tabIds = tabs.map((el) => el.props["data-settings-category"]);
  assert.deepEqual(tabIds, [
    "audio",
    "recognition",
    "translation",
    "vr_overlay",
    "vision",
    "connections",
    "api",
    "system",
  ]);
  assert.ok(!tabIds.includes("glossary"));
  assert.ok(!tabIds.includes("learning"));
  assert.ok(!tabIds.includes("about"));

  const visionTab = tabs.find((el) => el.props["data-settings-category"] === "vision");
  assert.equal(visionTab?.props["aria-label"], "视觉");

  // System groups: general expanded, about collapsed initially
  const groupSections = initial.elements.filter(
    (el) => el.type === "section" && typeof el.props["data-system-group"] === "string",
  );
  const generalGroup = groupSections.find((el) => el.props["data-system-group"] === "general");
  const aboutGroup = groupSections.find((el) => el.props["data-system-group"] === "about");
  assert.equal(generalGroup?.props["data-expanded"], "true");
  assert.equal(aboutGroup?.props["data-expanded"], "false");
  assert.ok(!initial.html.includes("about-contributors-title"), "Collapsed About group should not mount body yet");

  // Click About collapsible trigger to expand and reveal AboutSettingsSection
  const aboutTrigger = initial.elements.find(
    (el) =>
      el.type === "button"
      && el.props.className === "mod-collapsible-trigger"
      && JSON.stringify(el.props.children).includes("关于"),
  );
  assert.ok(aboutTrigger);
  (aboutTrigger.props.onClick as () => void)();
  const afterExpandAbout = renderer.rerender();
  assert.ok(afterExpandAbout.html.includes("about-contributors-title"));
  assert.ok(afterExpandAbout.html.includes("0.4.7"));

  // 2. Navigation target "about" auto-expands About group even on fresh mount
  renderer.unmount();
  const fromAbout = renderer.mount(
    React.createElement(mod.ModSettingsPanel, makePanelProps({ initialCategory: "about" })),
  );
  assert.ok(fromAbout.html.includes('id="settings-panel-system"'));
  assert.ok(fromAbout.html.includes("about-contributors-title"));

  // 3. Navigation target "ocr" migrates to "vision"
  renderer.rerender(
    React.createElement(
      mod.ModSettingsPanel,
      makePanelProps({ navigationTarget: { category: "ocr", token: 1 } }),
    ),
  );
  const afterOcr = renderer.rerender();
  assert.ok(afterOcr.html.includes('id="settings-panel-vision"'));

  // 4. API & Models: exact 2 sub-tabs ("models" + "providers"), deep links "local" & "profiles" focus corresponding blocks & trigger ASR model load
  fetchedUrls.length = 0;
  renderer.rerender(
    React.createElement(
      mod.ModSettingsPanel,
      makePanelProps({ navigationTarget: { category: "api", apiTab: "local", token: 2 } }),
    ),
  );
  const apiLocal = renderer.rerender();
  await new Promise((r) => setImmediate(r));
  const subTabs = apiLocal.elements.filter(
    (el) => el.type === "button" && typeof el.props["data-api-subtab"] === "string",
  );
  assert.deepEqual(
    subTabs.map((el) => el.props["data-api-subtab"]),
    ["models", "providers"],
  );
  assert.equal(subTabs[1].props["aria-pressed"], true);
  assert.ok(apiLocal.html.includes('data-provider-section="local" data-focused="true"'));
  assert.ok(apiLocal.html.includes("local-models-section"));
  assert.ok(apiLocal.html.includes("api-profile-list"));
  assert.ok(
    fetchedUrls.some((url) => url.includes("/api/asr/local-models/qwen")),
    "useAsrModels must activate and fetch /api/asr/local-models/qwen when apiTab === 'providers'",
  );

  // P3-1 regression: user collapses local section, switches to "models" and back to "providers" ->
  // collapse state must be preserved and stale data-focused="true" highlight must NOT return!
  const localCollapseBtn = apiLocal.elements.find(
    (el) =>
      el.type === "button"
      && el.props.className === "mod-collapsible-trigger"
      && JSON.stringify(el.props.children).includes("本地模型"),
  );
  assert.ok(localCollapseBtn);
  (localCollapseBtn.props.onClick as () => void)();
  const afterCollapseLocal = renderer.rerender();
  assert.ok(!afterCollapseLocal.html.includes("local-models-section"));
  assert.ok(!afterCollapseLocal.html.includes('data-focused="true"'));

  const modelsSubTab = afterCollapseLocal.elements.find(
    (el) => el.type === "button" && el.props["data-api-subtab"] === "models",
  );
  assert.ok(modelsSubTab);
  (modelsSubTab.props.onClick as () => void)();
  const onModelsSubTab = renderer.rerender();
  assert.ok(!onModelsSubTab.html.includes("mod-providers-stack"));

  const providersSubTab = onModelsSubTab.elements.find(
    (el) => el.type === "button" && el.props["data-api-subtab"] === "providers",
  );
  assert.ok(providersSubTab);
  (providersSubTab.props.onClick as () => void)();
  const returnedToProviders = renderer.rerender();
  assert.ok(!returnedToProviders.html.includes("local-models-section"), "Manual collapse must persist across sub-tab switches");
  assert.ok(!returnedToProviders.html.includes('data-focused="true"'), "Stale deep-link focus highlight must stay cleared");

  // New deep link to "profiles" focuses profiles cleanly
  renderer.rerender(
    React.createElement(
      mod.ModSettingsPanel,
      makePanelProps({ navigationTarget: { category: "api", apiTab: "profiles", token: 3 } }),
    ),
  );
  const apiProfiles = renderer.rerender();
  assert.ok(apiProfiles.html.includes('data-provider-section="profiles" data-focused="true"'));

  // 5. Legacy "glossary" and "learning" redirect callbacks (and safe fallback when omitted)
  let glossaryRedirects = 0;
  let learningRedirects = 0;
  renderer.rerender(
    React.createElement(
      mod.ModSettingsPanel,
      makePanelProps({
        navigationTarget: { category: "glossary", token: 4 },
        onOpenGlossary: () => { glossaryRedirects += 1; },
      }),
    ),
  );
  assert.equal(glossaryRedirects, 1);

  renderer.rerender(
    React.createElement(
      mod.ModSettingsPanel,
      makePanelProps({
        navigationTarget: { category: "learning", token: 5 },
        onOpenLearningSettings: () => { learningRedirects += 1; },
      }),
    ),
  );
  assert.equal(learningRedirects, 1);

  // Without redirect callbacks, "glossary" and "learning" safely fall back to "system"
  renderer.unmount();
  const fallbackGlossary = renderer.mount(
    React.createElement(mod.ModSettingsPanel, makePanelProps({ initialCategory: "glossary" })),
  );
  assert.ok(fallbackGlossary.html.includes('id="settings-panel-system"'));
  renderer.unmount();

  const fallbackLearning = renderer.mount(
    React.createElement(mod.ModSettingsPanel, makePanelProps({ initialCategory: "learning" })),
  );
  assert.ok(fallbackLearning.html.includes('id="settings-panel-system"'));
  renderer.unmount();

  // 6. Configure Models shortcut: Translation opens API -> Model Assignments ("models"), Recognition opens API -> Providers ("providers")
  const translationView = renderer.mount(
    React.createElement(mod.ModSettingsPanel, makePanelProps({ initialCategory: "translation" })),
  );
  const translationConfigureBtn = translationView.elements.find(
    (el) => el.type === "button" && JSON.stringify(el.props.children).includes("配置模型"),
  );
  assert.ok(translationConfigureBtn, "Translation section should render 配置模型 button");
  (translationConfigureBtn.props.onClick as () => void)();
  const afterTranslationConfigure = renderer.rerender();
  const translationSubTabs = afterTranslationConfigure.elements.filter(
    (el) => el.type === "button" && typeof el.props["data-api-subtab"] === "string",
  );
  assert.equal(
    translationSubTabs.find((el) => el.props["data-api-subtab"] === "models")?.props["aria-pressed"],
    true,
    "Translation 配置模型 must navigate to API -> 模型分配 (first tab)",
  );
  renderer.unmount();

  const recognitionView = renderer.mount(
    React.createElement(mod.ModSettingsPanel, makePanelProps({ initialCategory: "recognition" })),
  );
  const recognitionConfigureBtn = recognitionView.elements.find(
    (el) => el.type === "button" && JSON.stringify(el.props.children).includes("配置模型"),
  );
  assert.ok(recognitionConfigureBtn, "Recognition section should render 配置模型 button");
  (recognitionConfigureBtn.props.onClick as () => void)();
  const afterRecognitionConfigure = renderer.rerender();
  const recognitionSubTabs = afterRecognitionConfigure.elements.filter(
    (el) => el.type === "button" && typeof el.props["data-api-subtab"] === "string",
  );
  assert.equal(
    recognitionSubTabs.find((el) => el.props["data-api-subtab"] === "providers")?.props["aria-pressed"],
    true,
    "Recognition 配置模型 must navigate to API -> 提供商",
  );
  renderer.unmount();
});

test("Sidebar shows Glossary entry in both expanded and collapsed modes when enabled, and GlossaryWorkspace toggles switches through settings save", async (t) => {
  installTestBrowserEnv(t, {
    fetchImpl: async (url) => {
      if (url.endsWith("/api/speakers/settings")) {
        return new Response(JSON.stringify({
          enabled: true,
          match_threshold: 0.42,
          save_audio_recordings: true,
          auto_new_conversation: true,
          microphone_asr_engine: "auto_chinese",
          auto_generate_summary: true,
        }), { status: 200, headers: { "Content-Type": "application/json" } });
      }
      if (url.includes("/api/glossary/status")) {
        return new Response(JSON.stringify({ sources: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(JSON.stringify({
        items: {},
        summary_configured: true,
        auto_generate_summary: true,
        auto_new_conversation: true,
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    },
  });

  // 1. Expanded + Collapsed sidebar Glossary nav entry
  const sidebar = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(MOD_SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const pageChanges: string[] = [];
  const pageIntents: string[] = [];
  const baseSidebarProps = {
    open: true,
    page: "glossary",
    learningAvailable: true,
    glossaryAvailable: true,
    conversations: makeConversations(),
    activeId: "conv-1",
    selectedId: "conv-1",
    width: 268,
    onWidthChange: () => {},
    onResizeStateChange: () => {},
    onToggle: () => {},
    onNew: () => {},
    onSelect: () => {},
    onPageChange: (p: string) => pageChanges.push(p),
    onPageIntent: (p: string) => pageIntents.push(p),
    onRename: () => {},
    onIconChange: () => {},
    onResetCustomization: () => {},
    onDelete: async () => {},
    onGenerateTitle: async () => {},
    titleConfigured: true,
    onOpenTitleSettings: () => {},
    onOpenGlobalSearch: () => {},
  };

  sidebar.renderer.mount(React.createElement(sidebar.mod.ModConversationSidebar, baseSidebarProps));
  await new Promise((r) => setImmediate(r));
  const expanded = sidebar.renderer.rerender();
  assert.ok(expanded.html.includes("术语表"));
  const glossaryNavBtn = expanded.elements.find(
    (el) =>
      el.type === "button"
      && String(el.props.className ?? "").includes("mod-sidebar-nav-item")
      && JSON.stringify(el.props.children).includes("术语表"),
  );
  assert.ok(glossaryNavBtn);
  assert.equal(glossaryNavBtn.props["aria-current"], "page");
  (glossaryNavBtn.props.onPointerEnter as () => void)();
  (glossaryNavBtn.props.onClick as () => void)();
  assert.ok(pageIntents.includes("glossary"));
  assert.ok(pageChanges.includes("glossary"));

  // Collapsed rail also renders Glossary icon button with active state
  const collapsed = sidebar.renderer.rerender(
    React.createElement(sidebar.mod.ModConversationSidebar, { ...baseSidebarProps, open: false }),
  );
  assert.ok(collapsed.html.includes('aria-label="术语表"'));
  const collapsedGlossaryBtn = collapsed.elements.find(
    (el) => el.type === "button" && el.props["aria-label"] === "术语表",
  );
  assert.ok(collapsedGlossaryBtn);
  assert.equal(collapsedGlossaryBtn.props["aria-current"], "page");

  // Hidden when glossaryAvailable is false
  const hiddenGlossary = sidebar.renderer.rerender(
    React.createElement(sidebar.mod.ModConversationSidebar, {
      ...baseSidebarProps,
      open: true,
      glossaryAvailable: false,
    }),
  );
  assert.ok(!hiddenGlossary.html.includes("术语表"));
  sidebar.renderer.unmount();

  // 2. GlossaryWorkspace persists llm_enabled / asr_enabled switches via onSave
  const glossary = await bundleWithReactHarness<{
    GlossaryWorkspace: React.ComponentType<Record<string, unknown>>;
  }>(GLOSSARY_WORKSPACE_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const savedSnapshots: Settings[] = [];
  const initialSettings = makeSettings({
    glossary: { llm_enabled: true, asr_enabled: false, sources: [] },
  });
  const mounted = glossary.renderer.mount(
    React.createElement(glossary.mod.GlossaryWorkspace, {
      settings: initialSettings,
      onSave: async (next: Settings) => {
        savedSnapshots.push(next);
        return next;
      },
    }),
  );
  assert.ok(mounted.html.includes("glossary-usage-toggles"));
  assert.ok(mounted.html.includes("glossary-manager"));

  const switches = mounted.elements.filter((el) => el.type === "button" && el.props.role === "switch");
  assert.equal(switches.length, 2);
  (switches[1].props.onClick as () => void)();
  await new Promise((r) => setImmediate(r));
  assert.equal(savedSnapshots.length, 1);
  assert.equal(savedSnapshots[0].glossary.asr_enabled, true);
  assert.equal(savedSnapshots[0].glossary.llm_enabled, true);
  glossary.renderer.unmount();
});

test("ModLearningWorkspaceShell opens full LearningSettingsSection (AI + card templates + dictionary) and persists selection lookup toggle without touching Anki", async (t) => {
  installTestBrowserEnv(t);

  const shell = await bundleWithReactHarness<{
    ModLearningWorkspaceShell: React.ComponentType<Record<string, unknown>>;
  }>(LEARNING_SHELL_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const savedSnapshots: Settings[] = [];
  const settings = makeSettings({
    dictionary: { selection_lookup_enabled: true },
  });

  const closed = shell.renderer.mount(
    React.createElement(
      shell.mod.ModLearningWorkspaceShell,
      {
        settings,
        locale: "zh-CN",
        dictionaries: [],
        onSave: async (next: Settings) => {
          savedSnapshots.push(next);
          return next;
        },
        onImportDictionary: async () => {
          throw new Error("not used");
        },
        onDeleteDictionary: async () => {},
        openRequested: false,
      },
      React.createElement("div", { className: "fake-learning-workspace" }, "workspace-body"),
    ),
  );
  assert.ok(closed.html.includes("workspace-body"));
  assert.equal(closed.portalsHtml.length, 0);

  // Click the Learning Settings trigger button
  const triggerBtn = closed.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-learning-settings-trigger"),
  );
  assert.ok(triggerBtn);
  (triggerBtn.props.onClick as () => void)();
  const opened = shell.renderer.rerender();
  assert.equal(opened.portalsHtml.length, 1);
  const dialogHtml = opened.portalsHtml[0];
  assert.ok(dialogHtml.includes("learning-ai-settings-title"), "Dialog must include Learning AI settings");
  assert.ok(dialogHtml.includes("learning-card-templates-title"), "Dialog must include Card Templates");
  assert.ok(dialogHtml.includes("learning-dictionary-title"), "Dialog must include Dictionary management");
  assert.ok(!dialogHtml.includes("AnkiConnect"), "Learning settings must NOT move or include Anki config");

  // Toggle selection lookup switch inside dialog -> persists through onSave
  const lookupSwitch = shell.renderer.getPortalElements().find(
    (el) => el.type === "button" && el.props.role === "switch",
  );
  assert.ok(lookupSwitch);
  (lookupSwitch.props.onClick as () => void)();
  await new Promise((r) => setImmediate(r));
  assert.equal(savedSnapshots.length, 1);
  assert.equal(savedSnapshots[0].dictionary.selection_lookup_enabled, false);
  shell.renderer.unmount();

  // P2-1 regression: opening via deep link / AI settings consumes the pending flag so closing,
  // unmounting (leaving Learning page), and remounting (returning) NEVER re-opens the modal.
  let pendingOpen = true;
  let consumeCalls = 0;
  const renderShell = () => React.createElement(
    shell.mod.ModLearningWorkspaceShell,
    {
      settings,
      locale: "zh-CN",
      dictionaries: [],
      onSave: async (next: Settings) => next,
      onImportDictionary: async () => {
        throw new Error("not used");
      },
      onDeleteDictionary: async () => {},
      openRequested: pendingOpen,
      onConsumeOpenRequest: () => {
        consumeCalls += 1;
        pendingOpen = false;
      },
    },
    React.createElement("div", null, "workspace-body"),
  );

  const redirected = shell.renderer.mount(renderShell());
  assert.equal(redirected.portalsHtml.length, 1);
  assert.ok(redirected.portalsHtml[0].includes("learning-dictionary-title"));
  assert.equal(consumeCalls, 1, "openRequested must be consumed immediately on mount");
  assert.equal(pendingOpen, false);

  // Close the dialog via the close button
  const closeBtn = shell.renderer.getPortalElements().find(
    (el) => el.type === "button" && el.props.className === "api-profile-dialog-close",
  );
  assert.ok(closeBtn);
  (closeBtn.props.onClick as () => void)();
  const afterClose = shell.renderer.rerender(renderShell());
  assert.ok(afterClose.portalsHtml.length === 0 || afterClose.portalsHtml[0].includes("closing"));

  // Simulate leaving Learning page (unmount) and coming back (remount)
  shell.renderer.unmount();
  const remounted = shell.renderer.mount(renderShell());
  assert.equal(remounted.portalsHtml.length, 0, "Returning to Learning page must NOT auto-reopen settings dialog");

  // Triggering openRequested again while mounted opens the dialog cleanly and consumes again
  pendingOpen = true;
  shell.renderer.rerender(renderShell());
  const reopened = shell.renderer.rerender(renderShell());
  assert.equal(reopened.portalsHtml.length, 1);
  assert.equal(consumeCalls, 2);
  assert.equal(pendingOpen, false);
  shell.renderer.unmount();
});

test("DesktopShell and ModSystemSettingsSection enforce P2-1, P3-2, and P3-5 invariants", () => {
  const source = readFileSync(DESKTOP_SHELL_PATH, "utf8");
  assert.ok(source.includes("../mod/settings/ModSettingsPanel"));
  assert.ok(source.includes("ModLearningWorkspaceShell"));
  assert.ok(source.includes("glossaryAvailable={Boolean(features?.glossary)}"));
  assert.ok(source.includes("onOpenGlossary={mod.openGlossary}"));
  assert.ok(source.includes("onOpenLearningSettings={mod.openLearningSettings}"));
  // P2-1: consumable pending open state instead of sticky non-zero token
  assert.ok(source.includes("openRequested={mod.learningSettingsPendingOpen}"));
  assert.ok(source.includes("onConsumeOpenRequest={mod.consumeLearningSettingsOpen}"));
  // P3-5: defensive fallback from glossary to live when features.glossary turns false
  // 逻辑已收进 mod/shell/useModShellState，外壳只保留挂载
  const shellState = readFileSync(MOD_SHELL_STATE_PATH, "utf8");
  assert.ok(shellState.includes('!settings.value.features?.glossary && page === "glossary"'));

  // P3-2: ModSystemSettingsSection starts lastHandledAboutTokenRef at 0 so fresh mount from "about" also scrolls
  const systemSource = readFileSync(MOD_SYSTEM_SECTION_PATH, "utf8");
  assert.ok(systemSource.includes("const lastHandledAboutTokenRef = useRef(0);"));
});
