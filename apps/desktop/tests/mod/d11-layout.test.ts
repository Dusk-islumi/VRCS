import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { ConversationSummary } from "../../src/conversations/conversations.ts";
import { createChatboxDraft, previewChatboxLocally } from "../../src/chatbox/chatbox.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

function installTestBrowserEnv(
  t: test.TestContext,
  options: {
    fetchImpl?: (url: string, init?: RequestInit) => Promise<Response>;
    initialStorage?: Record<string, string>;
  } = {},
) {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevDocument = (globalThis as Record<string, unknown>).document;
  const prevLocalStorage = (globalThis as Record<string, unknown>).localStorage;
  const prevFetch = globalThis.fetch;

  const storageMap = new Map<string, string>(Object.entries(options.initialStorage ?? {}));
  const scheduledTimers = new Map<number, { fn: () => void; delay: number }>();
  let nextTimerId = 1;

  const fakeStorage = {
    getItem(key: string) {
      return storageMap.has(key) ? storageMap.get(key)! : null;
    },
    setItem(key: string, value: string) {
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

  const styleMap = new Map<string, string>();
  const fakeWindow = {
    innerWidth: 1280,
    innerHeight: 800,
    setTimeout(fn: () => void, delay = 0) {
      const id = nextTimerId++;
      scheduledTimers.set(id, { fn, delay });
      return id;
    },
    clearTimeout(id: number) {
      scheduledTimers.delete(id);
    },
    setInterval(fn: () => void, delay = 0) {
      const id = nextTimerId++;
      scheduledTimers.set(id, { fn, delay });
      return id;
    },
    clearInterval(id: number) {
      scheduledTimers.delete(id);
    },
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
  };

  Object.assign(globalThis, {
    window: fakeWindow,
    localStorage: fakeStorage,
    document: {
      body: {},
      documentElement: {
        style: {
          setProperty(name: string, val: string) {
            styleMap.set(name, val);
          },
          removeProperty(name: string) {
            styleMap.delete(name);
          },
        },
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

  return {
    storageMap,
    styleMap,
    flushTimers() {
      const entries = [...scheduledTimers.entries()];
      scheduledTimers.clear();
      for (const [, entry] of entries) entry.fn();
    },
  };
}

function makeConversations(): ConversationSummary[] {
  const now = Date.now();
  return [
    {
      id: "conv-1",
      title: "Heart and Mind - 好友+",
      icon: "message",
      customized: false,
      hasCustomTitle: false,
      summaryTitle: null,
      titleStatus: "idle",
      titleError: null,
      startedAt: new Date(now - 60_000).toISOString(),
      endedAt: null,
      updatedAt: new Date(now - 10_000).toISOString(),
      subtitleCount: 12,
      active: true,
    },
    {
      id: "conv-2",
      title: "JP Tutorial - 公开",
      icon: "globe",
      customized: false,
      hasCustomTitle: false,
      summaryTitle: null,
      titleStatus: "idle",
      titleError: null,
      startedAt: new Date(now - 3 * 86_400_000).toISOString(),
      endedAt: new Date(now - 3 * 86_400_000 + 600_000).toISOString(),
      updatedAt: new Date(now - 3 * 86_400_000 + 600_000).toISOString(),
      subtitleCount: 6,
      active: false,
    },
  ];
}

const SIDEBAR_PATH = fileURLToPath(
  new URL("../../src/mod/shell/ModConversationSidebar.tsx", import.meta.url),
);
const WINDOW_CHROME_PATH = fileURLToPath(
  new URL("../../src/shell/WindowChrome.tsx", import.meta.url),
);
const TOP_CAPTURE_PATH = fileURLToPath(
  new URL("../../src/mod/shell/ModTopCaptureControls.tsx", import.meta.url),
);
const TOP_STATUS_PATH = fileURLToPath(
  new URL("../../src/subtitles/components/TopStatus.tsx", import.meta.url),
);
const SETTINGS_CARD_PATH = fileURLToPath(
  new URL("../../src/mod/shell/ModToolbarSettingsCard.tsx", import.meta.url),
);
const CHATBOX_BAR_PATH = fileURLToPath(
  new URL("../../src/mod/chatbox/ModBottomChatboxBar.tsx", import.meta.url),
);
const WORKSPACE_FRAME_PATH = fileURLToPath(
  new URL("../../src/app/components/WorkspaceFrame.tsx", import.meta.url),
);
const DESKTOP_SHELL_PATH = fileURLToPath(
  new URL("../../src/app/DesktopShell.tsx", import.meta.url),
);

test("D08 updated placement: '+' is strictly left of Search when auto_new_conversation=true, and big New button sits immediately above Learning Workspace when false", async (t) => {
  let autoNew = true;
  installTestBrowserEnv(t, {
    fetchImpl: async (url) => {
      if (url.endsWith("/api/speakers/settings")) {
        return new Response(JSON.stringify({
          enabled: true,
          match_threshold: 0.42,
          save_audio_recordings: true,
          auto_new_conversation: autoNew,
          microphone_asr_engine: "auto_chinese",
          auto_generate_summary: true,
        }), { status: 200, headers: { "Content-Type": "application/json" } });
      }
      return new Response(JSON.stringify({
        items: {},
        summary_configured: true,
        auto_generate_summary: true,
        auto_new_conversation: autoNew,
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    },
  });

  // auto_new_conversation = true: [+][Search][Collapse] order, no big button
  const runOn = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  runOn.renderer.mount(React.createElement(runOn.mod.ModConversationSidebar, {
    open: true,
    page: "live",
    learningAvailable: true,
    conversations: makeConversations(),
    activeId: "conv-1",
    selectedId: "conv-1",
    width: 268,
    onWidthChange: () => {},
    onResizeStateChange: () => {},
    onToggle: () => {},
    onNew: () => {},
    onSelect: () => {},
    onPageChange: () => {},
    onRename: () => {},
    onIconChange: () => {},
    onResetCustomization: () => {},
    onDelete: async () => {},
    onGenerateTitle: async () => {},
    titleConfigured: true,
    onOpenTitleSettings: () => {},
    onOpenGlobalSearch: () => {},
  }));
  await new Promise((r) => setImmediate(r));
  const onResult = runOn.renderer.rerender();

  const plusPos = onResult.html.indexOf("sidebar-new-compact");
  const searchPos = onResult.html.indexOf("sidebar-search-trigger");
  const collapsePos = onResult.html.indexOf("sidebar-collapse-trigger");
  assert.ok(plusPos > 0 && searchPos > 0 && collapsePos > 0);
  assert.ok(plusPos < searchPos, "Compact '+' button must be to the LEFT of Search");
  assert.ok(searchPos < collapsePos, "Search button must be to the LEFT of Collapse");
  assert.ok(!onResult.html.includes('class="new-conversation-button"'));

  // auto_new_conversation = false: no header '+', big button sits directly above Learning Workspace
  autoNew = false;
  const runOff = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  runOff.renderer.mount(React.createElement(runOff.mod.ModConversationSidebar, {
    open: true,
    page: "live",
    learningAvailable: true,
    conversations: makeConversations(),
    activeId: "conv-1",
    selectedId: "conv-1",
    width: 268,
    onWidthChange: () => {},
    onResizeStateChange: () => {},
    onToggle: () => {},
    onNew: () => {},
    onSelect: () => {},
    onPageChange: () => {},
    onRename: () => {},
    onIconChange: () => {},
    onResetCustomization: () => {},
    onDelete: async () => {},
    onGenerateTitle: async () => {},
    titleConfigured: true,
    onOpenTitleSettings: () => {},
    onOpenGlobalSearch: () => {},
  }));
  await new Promise((r) => setImmediate(r));
  const offResult = runOff.renderer.rerender();

  assert.ok(!offResult.html.includes("sidebar-new-compact"));
  const bigBtnPos = offResult.html.indexOf('class="new-conversation-button"');
  const learningPos = offResult.html.indexOf("学习工作台");
  assert.ok(bigBtnPos > 0 && learningPos > 0);
  assert.ok(bigBtnPos < learningPos, "Big New Conversation button must appear right above Learning Workspace");
  runOn.renderer.unmount();
  runOff.renderer.unmount();
});

test("D11 sidebar navigation: Learning, Voiceprints, collapsible History (default expanded), bottom Settings, no Live nav item, clicking selected conversation from non-live returns to live, and collapsed rail keeps all entries", async (t) => {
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
      return new Response(JSON.stringify({
        items: {},
        summary_configured: true,
        auto_generate_summary: true,
        auto_new_conversation: true,
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    },
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const pageChanges: string[] = [];
  const pageIntents: string[] = [];
  const selectedConvs: string[] = [];

  const props = (overrides: Record<string, unknown> = {}) => ({
    open: true,
    page: "settings",
    learningAvailable: true,
    updateAvailable: true,
    conversations: makeConversations(),
    activeId: "conv-1",
    selectedId: "conv-1",
    width: 268,
    onWidthChange: () => {},
    onResizeStateChange: () => {},
    onToggle: () => {},
    onNew: () => {},
    onSelect: (id: string) => selectedConvs.push(id),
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
    ...overrides,
  });

  renderer.mount(React.createElement(mod.ModConversationSidebar, props()));
  await new Promise((r) => setImmediate(r));
  const expanded = renderer.rerender();

  // Required D11 entries exist; "实时字幕" nav item and redundant "历史对话 v" row MUST NOT exist
  assert.ok(expanded.html.includes("学习工作台"));
  assert.ok(expanded.html.includes("声纹库"));
  assert.ok(expanded.html.includes("mod-sidebar-section-divider"));
  assert.ok(!expanded.html.includes("mod-sidebar-history-toggle"), "Expanded sidebar removes redundant History toggle row");
  assert.ok(expanded.html.includes("设置"));
  assert.ok(expanded.html.includes("mod-sidebar-update-dot"));
  assert.ok(!expanded.html.includes("实时字幕"), "Sidebar must NOT have a dedicated Live Subtitles nav item");
  assert.ok(expanded.html.includes("Heart and Mind - 好友+"));

  // Multi-select trigger sits on top group header and opens 2-row bulk action bar
  const multiSelectBtn = expanded.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-sidebar-multiselect-trigger"),
  );
  assert.ok(multiSelectBtn);
  (multiSelectBtn.props.onClick as () => void)();
  const selectingState = renderer.rerender();
  assert.ok(selectingState.html.includes("mod-sidebar-bulk-bar"));
  assert.ok(selectingState.html.includes("AI 生成标题"));
  assert.ok(selectingState.html.includes("置顶对话"));
  const exitSelectBtn = selectingState.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-sidebar-bulk-exit"),
  );
  assert.ok(exitSelectBtn);
  (exitSelectBtn.props.onClick as () => void)();
  const normalExpanded = renderer.rerender();
  assert.ok(!normalExpanded.html.includes("mod-sidebar-bulk-bar"));

  // While on "settings", conversation rows are not highlighted as active page,
  // and clicking even the ALREADY selected conversation ("conv-1") switches back to "live"!
  const convButtons = normalExpanded.elements.filter(
    (el) => el.type === "button" && el.props.className === "conversation-button",
  );
  assert.equal(convButtons.length, 2);
  assert.equal(convButtons[0].props["aria-current"], undefined);
  (convButtons[0].props.onClick as () => void)();
  assert.deepEqual(selectedConvs, ["conv-1"]);
  assert.deepEqual(pageChanges, ["live"]);

  // Hovering/clicking nav items triggers intent & page change
  const navButtons = normalExpanded.elements.filter(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-sidebar-nav-item"),
  );
  const speakersBtn = navButtons.find((el) => JSON.stringify(el.props.children).includes("声纹库"));
  assert.ok(speakersBtn);
  (speakersBtn.props.onPointerEnter as () => void)();
  (speakersBtn.props.onClick as () => void)();
  assert.ok(pageIntents.includes("speakers"));
  assert.ok(pageChanges.includes("speakers"));

  // Collapsed sidebar preserves all navigation entries and uses click-to-open History popover
  const collapsed = renderer.rerender(
    React.createElement(mod.ModConversationSidebar, props({ open: false, page: "speakers" })),
  );
  assert.ok(collapsed.html.includes("展开对话侧栏"));
  assert.ok(collapsed.html.includes('aria-label="学习工作台"'));
  assert.ok(collapsed.html.includes('aria-label="声纹库"'));
  assert.ok(collapsed.html.includes('aria-label="历史对话"'));
  assert.ok(collapsed.html.includes('aria-label="设置"'));
  assert.ok(collapsed.html.includes("mod-sidebar-update-dot"));
  assert.ok(!collapsed.html.includes("实时字幕"));

  // Clicking History trigger opens grouped conversation popover; clicking an item selects it and returns to "live"
  const historyTrigger = collapsed.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-collapsed-history-trigger"),
  );
  assert.ok(historyTrigger);
  assert.equal(historyTrigger.props["aria-expanded"], false);
  (historyTrigger.props.onClick as () => void)();
  const historyOpened = renderer.rerender(
    React.createElement(mod.ModConversationSidebar, props({ open: false, page: "speakers" })),
  );
  assert.ok(historyOpened.portalsHtml.join("\n").includes("mod-collapsed-history-popover"));
  const popoverConvBtn = renderer.getPortalElements().find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-collapsed-history-item"),
  );
  assert.ok(popoverConvBtn);
  (popoverConvBtn.props.onClick as () => void)();
  assert.equal(pageChanges[pageChanges.length - 1], "live");
  renderer.unmount();
});

test("D11 WindowChrome + TopStatus: compact button sits left of minimize, capture mic button sits left of status capsule as sole primary CTA, and DesktopShell drops BottomDock and ModLiveToolbar", async (t) => {
  installTestBrowserEnv(t);

  // 1. WindowChrome leadingActions renders compact button immediately left of minimize
  const chrome = await bundleWithReactHarness<{
    WindowChrome: React.ComponentType<{ leadingActions?: React.ReactNode }>;
  }>(WINDOW_CHROME_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });
  const topControls = await bundleWithReactHarness<{
    ModWindowCompactButton: React.ComponentType<{ onCompact: () => void }>;
    ModTopCaptureControls: React.ComponentType<Record<string, unknown>>;
  }>(TOP_CAPTURE_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let compactClicks = 0;
  const chromeOut = chrome.renderer.mount(
    React.createElement(chrome.mod.WindowChrome, {
      leadingActions: React.createElement(topControls.mod.ModWindowCompactButton, {
        onCompact: () => { compactClicks += 1; },
      }),
    }),
  );
  const compactIdx = chromeOut.html.indexOf("window-compact-button");
  const minIdx = chromeOut.html.indexOf('aria-label="最小化窗口"');
  assert.ok(compactIdx > 0 && minIdx > 0);
  assert.ok(compactIdx < minIdx, "Compact button must sit to the left of minimize button");
  assert.ok(chromeOut.html.includes('data-tauri-drag-region="false"'));
  const compactBtn = chromeOut.elements.find(
    (el) => el.type === "button" && el.props.className === "window-compact-button",
  );
  assert.ok(compactBtn);
  (compactBtn.props.onClick as () => void)();
  assert.equal(compactClicks, 1);

  // 2. TopStatus with ModTopCaptureControls renders capture button immediately left of status capsule
  const topStatus = await bundleWithReactHarness<{
    TopStatus: React.ComponentType<Record<string, unknown>>;
  }>(TOP_STATUS_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let captureClicks = 0;
  const statusOut = topStatus.renderer.mount(
    React.createElement(topStatus.mod.TopStatus, {
      connection: "connected",
      health: null,
      settings: null,
      controls: React.createElement(topControls.mod.ModTopCaptureControls, {
        running: false,
        captureDisabled: false,
        onCapture: () => { captureClicks += 1; },
      }),
    }),
  );
  const micIdx = statusOut.html.indexOf("mod-top-capture-btn");
  const pillIdx = statusOut.html.indexOf("status-toggle");
  assert.ok(micIdx > 0 && pillIdx > 0);
  assert.ok(micIdx < pillIdx, "Capture button must sit left of TopStatus capsule");
  assert.ok(!statusOut.html.includes("mod-top-secondary-btn"), "Optional secondary buttons stay hidden when disabled");
  const captureBtn = statusOut.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-top-capture-btn"),
  );
  assert.ok(captureBtn);
  (captureBtn.props.onClick as () => void)();
  assert.equal(captureClicks, 1);

  // 3. DesktopShell no longer renders BottomDock, floating ChatboxComposer, or ModLiveToolbar, and mounts sidebar across all pages
  const desktopShellSource = readFileSync(DESKTOP_SHELL_PATH, "utf8");
  assert.ok(!desktopShellSource.includes("<BottomDock"));
  assert.ok(!desktopShellSource.includes("<ChatboxComposer"));
  assert.ok(!desktopShellSource.includes("<ModLiveToolbar"));
  assert.ok(!desktopShellSource.includes('page === "live" && (\n          <ModConversationSidebar'));
  assert.ok(desktopShellSource.includes("<ModConversationSidebar"));
  assert.ok(desktopShellSource.includes("<ModBottomChatboxBar"));
  assert.ok(desktopShellSource.includes("<ModTopCaptureControls"));

  chrome.renderer.unmount();
  topStatus.renderer.unmount();
});

test("D11 ModToolbarSettingsCard contains all 5 moved controls (auto-translate, display pacing, voice/audio export, OSC relay, Game OCR)", async (t) => {
  installTestBrowserEnv(t);

  const { mod, renderer } = await bundleWithReactHarness<{
    ModToolbarSettingsCard: React.ComponentType<Record<string, unknown>>;
  }>(SETTINGS_CARD_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let currentMode: "automatic" | "manual" = "automatic";
  const applySettings = (updater: (cur: { translation: { mode: string } }) => { translation: { mode: string } }) => {
    const next = updater({ translation: { mode: currentMode } });
    currentMode = next.translation.mode as "automatic" | "manual";
  };

  const out = renderer.mount(
    React.createElement(mod.ModToolbarSettingsCard, {
      draft: { translation: { mode: currentMode } },
      applySettings,
      conversationId: "conv-1",
      onConversationSpeakersUpdated: () => {},
    }),
  );

  // All 5 former top-bar controls are present in Settings card
  assert.ok(out.html.includes("自动翻译"));
  assert.ok(out.html.includes("平滑防抖"));
  assert.ok(out.html.includes("稳态成句"));
  assert.ok(out.html.includes("极速逐字"));
  assert.ok(out.html.includes("声纹 · 导出音频"));
  assert.ok(out.html.includes("OSC 同传"));
  assert.ok(out.html.includes("游戏字幕 OCR"));

  // Toggling automatic translation calls applySettings and flips mode to "manual"
  const toggleSwitch = out.elements.find((el) => el.type === "button" && el.props.role === "switch");
  assert.ok(toggleSwitch);
  (toggleSwitch.props.onClick as () => void)();
  assert.equal(currentMode, "manual");

  // Switching display pacing updates localStorage
  const settledBtn = out.elements.find(
    (el) => el.type === "button" && el.props.children === "稳态成句",
  );
  assert.ok(settledBtn);
  (settledBtn.props.onClick as () => void)();
  assert.equal(globalThis.localStorage.getItem("vrcs.live-display-mode.v1"), "settled");
  renderer.unmount();
});

test("D11 ModBottomChatboxBar: first-use OSC default, manual collapse persistence, disabled grayed state with on-demand red error only on Send, and non-floating WorkspaceFrame footer", async (t) => {
  const env = installTestBrowserEnv(t);

  const { mod, renderer } = await bundleWithReactHarness<{
    CHATBOX_BAR_COLLAPSED_STORAGE_KEY: string;
    ModBottomChatboxBar: React.ComponentType<Record<string, unknown>>;
  }>(CHATBOX_BAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const makeProps = (overrides: Record<string, unknown> = {}) => {
    const draft = createChatboxDraft();
    return {
      draft,
      preferredTarget: "en",
      preview: previewChatboxLocally(
        { ...draft, target_language: "en", message_format: "original_newline_translation", custom_format: null },
        { enforceOscLimit: true },
      ),
      busy: null,
      feedback: null,
      translationStale: false,
      settingsReady: true,
      oscEnabled: false,
      unitextEnabled: false,
      languageCodes: ["en", "ja", "zh-CN"],
      allowCustomLanguage: false,
      onDraftChange: () => {},
      onTranslate: async () => {},
      onSend: async () => true,
      ...overrides,
    };
  };

  // 1. First use with OSC & UniText both OFF -> defaults to collapsed, does NOT write localStorage
  const firstOff = renderer.mount(React.createElement(mod.ModBottomChatboxBar, makeProps()));
  assert.ok(firstOff.html.includes('data-chatbox-collapsed="true"'));
  assert.equal(env.storageMap.has(mod.CHATBOX_BAR_COLLAPSED_STORAGE_KEY), false);

  // 2. First use with OSC ON -> defaults to expanded, still does NOT write localStorage
  const firstOn = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: true })),
  );
  assert.ok(firstOn.html.includes('data-chatbox-collapsed="false"'));
  assert.equal(env.storageMap.has(mod.CHATBOX_BAR_COLLAPSED_STORAGE_KEY), false);

  // 3. Switch back to OSC OFF and manually expand -> writes "false" to localStorage
  renderer.rerender(React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false })));
  const expandPill = renderer.getElements().find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-chatbox-bar-expand-pill"),
  );
  assert.ok(expandPill);
  (expandPill.props.onClick as () => void)();
  const manuallyExpanded = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false })),
  );
  assert.equal(env.storageMap.get(mod.CHATBOX_BAR_COLLAPSED_STORAGE_KEY), "false");
  assert.ok(manuallyExpanded.html.includes('data-chatbox-collapsed="false"'));

  // 4. Disabled state (OSC & UniText both OFF): grayed input, placeholder is exact D11 message, NO permanent red error!
  assert.ok(manuallyExpanded.html.includes("is-output-disabled"));
  assert.ok(manuallyExpanded.html.includes('placeholder="请先在设置中启用 OSC 或 UniText"'));
  assert.ok(!manuallyExpanded.html.includes("mod-chatbox-disabled-error"), "Red error must NOT appear before clicking Send");
  assert.ok(!manuallyExpanded.html.includes("chatbox-inline-message error"), "No permanent red text allowed");

  // 5. Clicking Send when disabled triggers red error without calling onSend
  let sendCalls = 0;
  const withSendSpy = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({
      oscEnabled: false,
      onSend: async () => { sendCalls += 1; return true; },
    })),
  );
  const sendBtn = withSendSpy.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("chatbox-send-button"),
  );
  assert.ok(sendBtn);
  assert.equal(sendBtn.props.disabled, false, "Send button stays clickable when output is disabled to trigger hint");
  (sendBtn.props.onClick as () => void)();
  const afterSendClick = renderer.rerender();
  assert.equal(sendCalls, 0);
  assert.ok(afterSendClick.html.includes("mod-chatbox-disabled-error"));
  assert.ok(afterSendClick.html.includes("请先在设置中启用 OSC 或 UniText"));

  // 6. Enabling OSC clears the red error and switches placeholder to normal prompt
  const afterEnableOsc = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: true })),
  );
  const settledAfterOsc = renderer.rerender();
  assert.ok(!settledAfterOsc.html.includes("mod-chatbox-disabled-error"));
  assert.ok(afterEnableOsc.html.includes('placeholder="输入要发送到 VRChat 的消息"'));

  // 7. Remount restores stored manual preference unconditionally (even when OSC is off, stored "false" keeps it expanded;
  //    then collapsing stores "true" and remount keeps it collapsed even when OSC is on!)
  renderer.unmount();
  const remountedExpanded = renderer.mount(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false, unitextEnabled: false })),
  );
  assert.ok(remountedExpanded.html.includes('data-chatbox-collapsed="false"'));

  const collapseTab = remountedExpanded.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-chatbox-bar-collapse-tab"),
  );
  assert.ok(collapseTab);
  (collapseTab.props.onClick as () => void)();
  assert.equal(env.storageMap.get(mod.CHATBOX_BAR_COLLAPSED_STORAGE_KEY), "true");
  renderer.unmount();

  const remountedCollapsed = renderer.mount(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: true, unitextEnabled: true })),
  );
  assert.ok(remountedCollapsed.html.includes('data-chatbox-collapsed="true"'));
  renderer.unmount();

  // 8. WorkspaceFrame renders footer outside app-scroll-region (dedicated non-floating slot) only on live page
  const wf = await bundleWithReactHarness<{
    WorkspaceFrame: React.ComponentType<Record<string, unknown>>;
  }>(WORKSPACE_FRAME_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const liveFrame = wf.renderer.mount(
    React.createElement(
      wf.mod.WorkspaceFrame,
      {
        page: "live",
        scrollRef: { current: null },
        onScroll: () => {},
        footer: React.createElement("div", { className: "test-footer" }, "footer-slot"),
      },
      React.createElement("div", null, "subtitles-body"),
    ),
  );
  const scrollRegionEnd = liveFrame.html.indexOf("</div><div class=\"workspace-footer\">");
  assert.ok(scrollRegionEnd > 0, "workspace-footer must be rendered directly after app-scroll-region");

  const settingsFrame = wf.renderer.rerender(
    React.createElement(
      wf.mod.WorkspaceFrame,
      {
        page: "settings",
        scrollRef: { current: null },
        onScroll: () => {},
        footer: React.createElement("div", { className: "test-footer" }, "footer-slot"),
      },
      React.createElement("div", null, "settings-body"),
    ),
  );
  assert.ok(!settingsFrame.html.includes("workspace-footer"));
  wf.renderer.unmount();
});

test("D11 P1-1 & P3-1 regression: expanded ModBottomChatboxBar never calls chatbox.show() (compact mode stays clean), and editing translation clears disabledSendError", async (t) => {
  installTestBrowserEnv(t);

  // 1. DesktopShell must never call chatbox.show() or chatbox.close() from ModBottomChatboxBar
  const desktopShellSource = readFileSync(DESKTOP_SHELL_PATH, "utf8");
  assert.ok(!desktopShellSource.includes("chatbox.show("), "DesktopShell must not mutate chatbox.open via chatbox.show()");
  assert.ok(!desktopShellSource.includes("chatbox.close("), "DesktopShell must not mutate chatbox.open via chatbox.close()");
  assert.ok(!desktopShellSource.includes("onBarExpandedChange"), "ModBottomChatboxBar must not sync expanded state into chatbox.open");

  // 2. Mounting ModBottomChatboxBar expanded and toggling collapse/expand keeps external chatbox.open untouched
  const { mod, renderer } = await bundleWithReactHarness<{
    ModBottomChatboxBar: React.ComponentType<Record<string, unknown>>;
  }>(CHATBOX_BAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let showCalls = 0;
  const chatboxSpy = {
    open: false,
    show: () => { showCalls += 1; chatboxSpy.open = true; },
  };
  let draft = createChatboxDraft();
  const makeProps = (overrides: Record<string, unknown> = {}) => ({
    draft,
    preferredTarget: "en",
    preview: previewChatboxLocally(
      { ...draft, target_language: "en", message_format: "original_newline_translation", custom_format: null },
      { enforceOscLimit: true },
    ),
    busy: null,
    feedback: null,
    translationStale: false,
    settingsReady: true,
    oscEnabled: true,
    unitextEnabled: false,
    languageCodes: ["en", "ja", "zh-CN"],
    allowCustomLanguage: false,
    onDraftChange: (next: typeof draft) => { draft = next; },
    onTranslate: async () => {},
    onSend: async () => true,
    ...overrides,
  });

  // Starts expanded when OSC is enabled -> chatbox.open must remain false
  const initial = renderer.mount(React.createElement(mod.ModBottomChatboxBar, makeProps()));
  assert.ok(initial.html.includes('data-chatbox-collapsed="false"'));
  assert.equal(showCalls, 0);
  assert.equal(chatboxSpy.open, false);

  // Toggle collapse -> expand -> still never calls chatbox.show()
  const collapseBtn = initial.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-chatbox-bar-collapse-tab"),
  );
  assert.ok(collapseBtn);
  (collapseBtn.props.onClick as () => void)();
  const collapsed = renderer.rerender();
  assert.ok(collapsed.html.includes('data-chatbox-collapsed="true"'));
  const expandBtn = collapsed.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("mod-chatbox-bar-expand-pill"),
  );
  assert.ok(expandBtn);
  (expandBtn.props.onClick as () => void)();
  const reExpanded = renderer.rerender();
  assert.ok(reExpanded.html.includes('data-chatbox-collapsed="false"'));
  assert.equal(showCalls, 0);
  assert.equal(chatboxSpy.open, false);

  // 3. P3-1: When OSC & UniText are off, clicking Send shows disabledSendError; editing translation clears it
  const disabledView = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false, unitextEnabled: false })),
  );
  const detailsBtn = disabledView.elements.find(
    (el) => el.type === "button" && el.props.className === "chatbox-expand-button",
  );
  assert.ok(detailsBtn);
  (detailsBtn.props.onClick as () => void)();
  const withDetails = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false, unitextEnabled: false })),
  );
  const sendBtn = withDetails.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("chatbox-send-button"),
  );
  assert.ok(sendBtn);
  (sendBtn.props.onClick as () => void)();
  const withError = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false, unitextEnabled: false })),
  );
  assert.ok(withError.html.includes("mod-chatbox-disabled-error"));

  // Translation textarea is the first textarea in details (id !== "mod-chatbox-original-input")
  const translationArea = withError.elements.find(
    (el) => el.type === "textarea" && el.props.id !== "mod-chatbox-original-input",
  );
  assert.ok(translationArea, "Expected translation textarea in expanded details panel");
  (translationArea.props.onChange as (e: { target: { value: string } }) => void)({
    target: { value: "edited translation" },
  });
  const afterTranslationEdit = renderer.rerender(
    React.createElement(mod.ModBottomChatboxBar, makeProps({ oscEnabled: false, unitextEnabled: false })),
  );
  assert.ok(!afterTranslationEdit.html.includes("mod-chatbox-disabled-error"), "Editing translation must clear disabledSendError");
  renderer.unmount();
});

test("D11 Round 3 P2 regression: smart_truncate local preview mirrors core truncation for original & bilingual while leaving block mode untouched", async (t) => {
  installTestBrowserEnv(t);

  const truncateHelperPath = fileURLToPath(
    new URL("../../src/mod/chatbox/preview-truncate.ts", import.meta.url),
  );
  const { mod: helper } = await bundleWithReactHarness<{
    applyLocalSmartTruncatePreview: (
      preview: ReturnType<typeof previewChatboxLocally>,
      draft: ReturnType<typeof createChatboxDraft>,
      options?: { messageFormat?: string; customFormat?: string | null },
    ) => ReturnType<typeof previewChatboxLocally>;
  }>(truncateHelperPath, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  // 1. Original mode: 200 chars (including surrogate-pair emoji) + smart_truncate -> 144 chars ending with "…"
  const longOriginal = "😀".repeat(200);
  const origDraft = {
    ...createChatboxDraft(),
    send_mode: "original" as const,
    overflow_policy: "smart_truncate" as const,
    original: longOriginal,
  };
  const rawOrigPreview = previewChatboxLocally(origDraft, { enforceOscLimit: true });
  assert.equal(rawOrigPreview.char_count, 200);
  assert.equal(rawOrigPreview.truncated, true);
  const truncOrigPreview = helper.applyLocalSmartTruncatePreview(rawOrigPreview, origDraft);
  assert.equal(truncOrigPreview.char_count, 144);
  assert.equal([...truncOrigPreview.text].length, 144);
  assert.ok(truncOrigPreview.text.endsWith("…"));
  assert.equal(truncOrigPreview.text, `${"😀".repeat(143)}…`);
  assert.equal(truncOrigPreview.over_limit, true);
  assert.equal(truncOrigPreview.truncated, true);
  assert.equal(truncOrigPreview.sendable, true);

  // 2. Bilingual mode (symmetric overflow): "{original}\n{translation}" -> fixed=1, available=143, orig=71, trans=72
  const biDraft = {
    ...createChatboxDraft(),
    send_mode: "bilingual" as const,
    overflow_policy: "smart_truncate" as const,
    original: "A".repeat(120),
    translation: "訳".repeat(120),
  };
  const rawBiPreview = previewChatboxLocally(biDraft, { enforceOscLimit: true });
  assert.equal(rawBiPreview.char_count, 241);
  const truncBiPreview = helper.applyLocalSmartTruncatePreview(rawBiPreview, biDraft);
  assert.equal(truncBiPreview.char_count, 144);
  assert.equal([...truncBiPreview.text].length, 144);
  assert.equal(truncBiPreview.text, `${"A".repeat(70)}…\n${"訳".repeat(71)}…`);

  // 3. Bilingual mode (asymmetric overflow with slash_separated): short original donates remaining budget to translation
  const asymDraft = {
    ...createChatboxDraft(),
    send_mode: "bilingual" as const,
    overflow_policy: "smart_truncate" as const,
    message_format: "slash_separated" as const,
    original: "Hello",
    translation: "B".repeat(200),
  };
  const rawAsymPreview = previewChatboxLocally(asymDraft, { enforceOscLimit: true });
  const truncAsymPreview = helper.applyLocalSmartTruncatePreview(rawAsymPreview, asymDraft, {
    messageFormat: "slash_separated",
  });
  // fixed = " / " (3 chars), available = 141, original = 5 (< 70) -> translation budget = 136 (135 B's + "…")
  assert.equal(truncAsymPreview.char_count, 144);
  assert.equal(truncAsymPreview.text, `Hello / ${"B".repeat(135)}…`);

  // 4. Block mode: passes through untouched (200 / 144, truncated=false, sendable=false)
  const blockDraft = {
    ...createChatboxDraft(),
    send_mode: "original" as const,
    overflow_policy: "block" as const,
    original: "X".repeat(200),
  };
  const rawBlockPreview = previewChatboxLocally(blockDraft, { enforceOscLimit: true });
  const resultBlockPreview = helper.applyLocalSmartTruncatePreview(rawBlockPreview, blockDraft);
  assert.equal(resultBlockPreview, rawBlockPreview);
  assert.equal(resultBlockPreview.char_count, 200);
  assert.equal(resultBlockPreview.truncated, false);
  assert.equal(resultBlockPreview.sendable, false);

  // 5. End-to-end render inside ModBottomChatboxBar shows "已截断 · 144 / 144" and exact 144-char truncated preview
  const { mod: barMod, renderer } = await bundleWithReactHarness<{
    ModBottomChatboxBar: React.ComponentType<Record<string, unknown>>;
  }>(CHATBOX_BAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const initial = renderer.mount(React.createElement(barMod.ModBottomChatboxBar, {
    draft: origDraft,
    preferredTarget: "en",
    preview: rawOrigPreview,
    busy: null,
    feedback: null,
    translationStale: false,
    settingsReady: true,
    oscEnabled: true,
    unitextEnabled: false,
    languageCodes: ["en", "ja", "zh-CN"],
    allowCustomLanguage: false,
    onDraftChange: () => {},
    onTranslate: async () => {},
    onSend: async () => true,
  }));
  const detailsBtn = initial.elements.find(
    (el) => el.type === "button" && el.props.className === "chatbox-expand-button",
  );
  assert.ok(detailsBtn);
  (detailsBtn.props.onClick as () => void)();
  const expanded = renderer.rerender();
  assert.ok(expanded.html.includes("已截断 · 144 / 144"), "Preview badge must show truncated 144 / 144");
  assert.ok(expanded.html.includes(`${"😀".repeat(143)}…`), "Preview text must show truncated content ending with ellipsis");
  assert.ok(!expanded.html.includes("200 / 144"), "Preview must not show un-truncated 200 / 144");
  renderer.unmount();
});

test("collapsed history popover maxHeight grows monotonically with viewportHeight and never clips titlebar or bottom", async (t) => {
  const collapsedSidebarPath = fileURLToPath(
    new URL("../../src/mod/shell/ModCollapsedSidebar.tsx", import.meta.url),
  );
  const { mod } = await bundleWithReactHarness<{
    computeCollapsedHistoryGeometry: (
      anchorRect: { top: number; right: number; bottom: number },
      viewportWidth: number,
      viewportHeight: number,
      naturalContentHeight?: number,
    ) => { top: number; left: number; maxHeight: number };
  }>(collapsedSidebarPath, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const anchor = { top: 340, right: 56, bottom: 376 };
  const heights = [420, 560, 620, 700, 900, 1080, 1440];
  let prevMaxHeight = 0;
  for (const vh of heights) {
    const geom = mod.computeCollapsedHistoryGeometry(anchor, 1280, vh, 2000);
    assert.ok(
      geom.maxHeight > prevMaxHeight,
      `Expected maxHeight at vh=${vh} (${geom.maxHeight}) > previous (${prevMaxHeight})`,
    );
    assert.ok(geom.top >= 52, `Expected top (${geom.top}) to clear titlebar at vh=${vh}`);
    assert.ok(
      geom.top + geom.maxHeight <= vh - 16,
      `Expected popover bottom (${geom.top + geom.maxHeight}) <= ${vh - 16} at vh=${vh}`,
    );
    prevMaxHeight = geom.maxHeight;
  }

  // Short list anchors smoothly beside the History icon instead of floating far above it
  const shortGeom = mod.computeCollapsedHistoryGeometry(anchor, 1280, 800, 160);
  assert.equal(shortGeom.top, 328);
});
