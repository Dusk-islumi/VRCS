import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { ConversationSummary } from "../../src/conversations/conversations.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

function installDomEnv(
  t: test.TestContext,
  fetchImpl: (url: string, init?: RequestInit) => Promise<Response>,
) {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevDocument = (globalThis as Record<string, unknown>).document;
  const prevFetch = globalThis.fetch;

  const scheduledTimers = new Map<number, { fn: () => void; delay: number }>();
  let nextTimerId = 1;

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
    requestAnimationFrame(fn: () => void) {
      fn();
      return 1;
    },
    addEventListener() {},
    removeEventListener() {},
  };

  Object.assign(globalThis, {
    window: fakeWindow,
    document: {
      body: {},
      addEventListener() {},
      removeEventListener() {},
    },
    fetch: (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      return fetchImpl(url, init);
    },
  });

  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    if (prevDocument === undefined) Reflect.deleteProperty(globalThis, "document");
    else Object.assign(globalThis, { document: prevDocument });
    globalThis.fetch = prevFetch;
  });

  return {
    flushTimers() {
      const entries = [...scheduledTimers.entries()];
      scheduledTimers.clear();
      for (const [, entry] of entries) entry.fn();
    },
    pendingTimerCount() {
      return scheduledTimers.size;
    },
  };
}

function makeConversations(): ConversationSummary[] {
  const now = Date.now();
  const day = 24 * 60 * 60 * 1000;
  return [
    {
      id: "conv-today",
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
      id: "conv-7d",
      title: "JP Tutorial - 公开",
      icon: "globe",
      customized: false,
      hasCustomTitle: false,
      summaryTitle: null,
      titleStatus: "idle",
      titleError: null,
      startedAt: new Date(now - 3 * day).toISOString(),
      endedAt: new Date(now - 3 * day + 600_000).toISOString(),
      updatedAt: new Date(now - 3 * day + 600_000).toISOString(),
      subtitleCount: 8,
      active: false,
    },
    {
      id: "conv-30d",
      title: "Cozy Cabin - 邀请+",
      icon: "coffee",
      customized: false,
      hasCustomTitle: false,
      summaryTitle: null,
      titleStatus: "idle",
      titleError: null,
      startedAt: new Date(now - 15 * day).toISOString(),
      endedAt: new Date(now - 15 * day + 600_000).toISOString(),
      updatedAt: new Date(now - 15 * day + 600_000).toISOString(),
      subtitleCount: 5,
      active: false,
    },
    {
      id: "conv-older",
      title: "Legacy Hangout",
      icon: "star",
      customized: false,
      hasCustomTitle: false,
      summaryTitle: null,
      titleStatus: "idle",
      titleError: null,
      startedAt: new Date(now - 45 * day).toISOString(),
      endedAt: new Date(now - 45 * day + 600_000).toISOString(),
      updatedAt: new Date(now - 45 * day + 600_000).toISOString(),
      subtitleCount: 3,
      active: false,
    },
  ];
}

function makeSidebarProps(overrides: Record<string, unknown> = {}) {
  return {
    open: true,
    conversations: makeConversations(),
    activeId: "conv-today",
    selectedId: "conv-today",
    width: 268,
    onWidthChange: () => {},
    onResizeStateChange: () => {},
    onToggle: () => {},
    onNew: () => {},
    onSelect: () => {},
    onRename: () => {},
    onIconChange: () => {},
    onResetCustomization: () => {},
    onDelete: async () => {},
    onGenerateTitle: async () => {},
    titleConfigured: true,
    onOpenTitleSettings: () => {},
    onOpenGlobalSearch: () => {},
    ...overrides,
  };
}

const SIDEBAR_PATH = fileURLToPath(
  new URL("../../src/mod/shell/ModConversationSidebar.tsx", import.meta.url),
);

test("D07: 4 time groups default to expanded, toggle collapse/expand, keep titles clean, and never show inline speakers/summary or audio-keep", async (t) => {
  installDomEnv(t, async (url) => {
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
      items: {
        "conv-today": {
          vrchat_world_name: "Heart and Mind",
          vrchat_room_type: "好友+",
          summary_text: "聊了周末计划和音乐推荐",
          summary_status: "ready",
          summary_error: null,
          summary_updated_at: "2026-12-03T10:00:00Z",
          speakers: ["Alice", "Bob"],
        },
      },
      summary_configured: true,
      auto_generate_summary: true,
      auto_new_conversation: true,
    }), { status: 200, headers: { "Content-Type": "application/json" } });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  renderer.mount(React.createElement(mod.ModConversationSidebar, makeSidebarProps()));
  await new Promise((r) => setImmediate(r));
  const { html, elements } = renderer.rerender();

  // All 4 time groups exist and are expanded by default
  const groupToggles = elements.filter(
    (el) => el.type === "button" && el.props.className === "mod-conversation-group-toggle",
  );
  assert.equal(groupToggles.length, 4);
  for (const toggle of groupToggles) {
    assert.equal(toggle.props["aria-expanded"], true);
  }

  // Row shows exact backend title without double-appending room suffix
  assert.ok(html.includes("<strong>Heart and Mind - 好友+</strong>"));
  assert.ok(!html.includes("好友+ - 好友+"));
  // Row never renders inline speakers or summary text
  assert.ok(!html.includes("聊了周末计划和音乐推荐"));
  assert.ok(!html.includes("Alice"));
  // D05: Sidebar must NEVER contain any audio keep button
  assert.ok(!html.includes("mod-audio-keep-btn"));

  // Click first group toggle ("今天") to collapse
  (groupToggles[0].props.onClick as () => void)();
  const afterCollapse = renderer.rerender();
  const collapsedToggles = afterCollapse.elements.filter(
    (el) => el.type === "button" && el.props.className === "mod-conversation-group-toggle",
  );
  assert.equal(collapsedToggles[0].props["aria-expanded"], false);
  assert.ok(!afterCollapse.html.includes("Heart and Mind - 好友+"));
  assert.ok(afterCollapse.html.includes("JP Tutorial - 公开"));

  // Click again to re-expand
  (collapsedToggles[0].props.onClick as () => void)();
  const afterReExpand = renderer.rerender();
  assert.ok(afterReExpand.html.includes("Heart and Mind - 好友+"));
  renderer.unmount();
});

test("D08: auto_new_conversation switches between compact header '+' button and full pill button while calling onNew", async (t) => {
  let currentAutoNew = true;
  installDomEnv(t, async (url) => {
    if (url.endsWith("/api/speakers/settings")) {
      return new Response(JSON.stringify({
        enabled: true,
        match_threshold: 0.42,
        save_audio_recordings: true,
        auto_new_conversation: currentAutoNew,
        microphone_asr_engine: "auto_chinese",
        auto_generate_summary: true,
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    }
    return new Response(JSON.stringify({
      items: {},
      summary_configured: true,
      auto_generate_summary: true,
      auto_new_conversation: currentAutoNew,
    }), { status: 200, headers: { "Content-Type": "application/json" } });
  });

  // Case 1: auto_new_conversation = true -> compact '+' only, no pill button
  let newClicks = 0;
  const runOn = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  runOn.renderer.mount(
    React.createElement(runOn.mod.ModConversationSidebar, makeSidebarProps({ onNew: () => { newClicks += 1; } })),
  );
  await new Promise((r) => setImmediate(r));
  const stateOn = runOn.renderer.rerender();

  assert.ok(!stateOn.html.includes('class="new-conversation-button"'));
  const compactPlus = stateOn.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("sidebar-new-compact"),
  );
  assert.ok(compactPlus, "Expected compact '+' icon button when auto_new_conversation is true");
  (compactPlus.props.onClick as () => void)();
  assert.equal(newClicks, 1);

  // Case 2: auto_new_conversation = false -> full pill button restored, compact '+' hidden
  currentAutoNew = false;
  const runOff = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  runOff.renderer.mount(
    React.createElement(runOff.mod.ModConversationSidebar, makeSidebarProps({ onNew: () => { newClicks += 1; } })),
  );
  await new Promise((r) => setImmediate(r));
  const stateOff = runOff.renderer.rerender();

  assert.ok(!stateOff.html.includes("sidebar-new-compact"));
  const pillBtn = stateOff.elements.find(
    (el) => el.type === "button" && el.props.className === "new-conversation-button",
  );
  assert.ok(pillBtn, "Expected full pill button when auto_new_conversation is false");
  (pillBtn.props.onClick as () => void)();
  assert.equal(newClicks, 2);
  runOn.renderer.unmount();
  runOff.renderer.unmount();
});

test("D09: hover preview card displays summary + voiceprint speakers without avatars, and hides on context menu or rename", async (t) => {
  const timers = installDomEnv(t, async (url) => {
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
      items: {
        "conv-today": {
          vrchat_world_name: "Heart and Mind",
          vrchat_room_type: "好友+",
          summary_text: "大家讨论了新世界探索和日语学习。",
          summary_status: "ready",
          summary_error: null,
          summary_updated_at: "2026-12-03T10:00:00Z",
          speakers: ["Alice", "Kuro"],
        },
      },
      summary_configured: true,
      auto_generate_summary: true,
      auto_new_conversation: true,
    }), { status: 200, headers: { "Content-Type": "application/json" } });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  renderer.mount(React.createElement(mod.ModConversationSidebar, makeSidebarProps()));
  await new Promise((r) => setImmediate(r));
  const initial = renderer.rerender();
  assert.equal(initial.portalsHtml.length, 0);

  // Trigger pointer enter on the first row wrapper
  const rowWrap = initial.elements.find(
    (el) => el.type === "div" && el.props.className === "mod-conversation-row-wrap",
  );
  assert.ok(rowWrap, "Expected mod-conversation-row-wrap");
  (rowWrap.props.onPointerEnter as (e: unknown) => void)({
    currentTarget: {
      getBoundingClientRect: () => ({ top: 120, right: 280, bottom: 176, left: 16 }),
    },
  });

  // Before delay elapses, hover card is not shown yet
  assert.equal(renderer.rerender().portalsHtml.length, 0);

  // After 220ms delay, portaled hover card appears
  timers.flushTimers();
  const hovered = renderer.rerender();
  assert.equal(hovered.portalsHtml.length, 1);
  const hoverHtml = hovered.portalsHtml[0];
  assert.ok(hoverHtml.includes("大家讨论了新世界探索和日语学习。"));
  assert.ok(hoverHtml.includes("Alice"));
  assert.ok(hoverHtml.includes("Kuro"));
  // D09 hard redline: zero avatar elements or references
  assert.ok(!hoverHtml.includes("<img"));
  assert.ok(!/avatar/i.test(hoverHtml));

  // Opening context menu hides the hover card
  const convBtn = hovered.elements.find(
    (el) => el.type === "button" && el.props.className === "conversation-button",
  );
  assert.ok(convBtn);
  (convBtn.props.onContextMenu as (e: unknown) => void)({
    preventDefault() {},
    clientX: 120,
    clientY: 140,
    currentTarget: {
      getBoundingClientRect: () => ({ top: 120, right: 280, bottom: 176, left: 16 }),
      focus() {},
    },
  });
  const afterContextMenu = renderer.rerender();
  assert.ok(!afterContextMenu.portalsHtml.some((html) => html.includes("mod-conversation-hover-card")));

  // Entering rename mode also suppresses the hover card even after pointer enter + delay
  const renameAction = afterContextMenu.elements.find(
    (el) => el.type === "button" && typeof el.props.onClick === "function" && String(el.props.children ?? "").includes("重命名"),
  );
  if (renameAction) {
    (renameAction.props.onClick as () => void)();
    const renaming = renderer.rerender();
    const rowWrapAgain = renaming.elements.find(
      (el) => el.type === "div" && el.props.className === "mod-conversation-row-wrap",
    );
    if (rowWrapAgain) {
      (rowWrapAgain.props.onPointerEnter as (e: unknown) => void)({
        currentTarget: {
          getBoundingClientRect: () => ({ top: 120, right: 280, bottom: 176, left: 16 }),
        },
      });
      timers.flushTimers();
      assert.ok(!renderer.rerender().portalsHtml.some((html) => html.includes("mod-conversation-hover-card")));
    }
  }
  renderer.unmount();
});

test("D09: computeHoverCardPosition clamps inside viewport bounds", async (t) => {
  const hoverCardPath = fileURLToPath(
    new URL("../../src/mod/conversations/ModConversationHoverCard.tsx", import.meta.url),
  );
  const { mod } = await bundleWithReactHarness<{
    computeHoverCardPosition: (
      rect: { top: number; right: number; bottom: number; left: number },
      vw: number,
      vh: number,
      cardHeight?: number,
    ) => { top: number; left: number };
  }>(hoverCardPath, { onCleanup: (fn) => t.after(fn) });

  const normal = mod.computeHoverCardPosition({ top: 140, right: 280, bottom: 196, left: 16 }, 1280, 800);
  assert.equal(normal.left, 290);
  assert.equal(normal.top, 136);

  const clampedBottom = mod.computeHoverCardPosition({ top: 760, right: 280, bottom: 790, left: 16 }, 1280, 800);
  assert.ok(clampedBottom.top <= 800 - 188 - 12);

  const clampedRight = mod.computeHoverCardPosition({ top: 120, right: 1200, bottom: 170, left: 950 }, 1280, 800);
  assert.ok(clampedRight.left + 300 + 12 <= 1280);

  // P2-3: measured tall card height clamps cleanly above bottom margin
  const clampedTall = mod.computeHoverCardPosition({ top: 600, right: 280, bottom: 650, left: 16 }, 1280, 800, 310);
  assert.ok(clampedTall.top + 310 + 12 <= 800);
});

test("P2-2 & P2-4 regression: sidebar avoids button flash before settings load and skips meta refetch on live subtitleCount/updatedAt ticks", async (t) => {
  let metaCalls = 0;
  let resolveSettings!: (resp: Response) => void;
  installDomEnv(t, (url) => {
    if (url.endsWith("/api/speakers/settings")) {
      return new Promise<Response>((resolve) => {
        resolveSettings = resolve;
      });
    }
    metaCalls += 1;
    return Promise.resolve(new Response(JSON.stringify({
      items: {},
      summary_configured: true,
      auto_generate_summary: false,
      auto_new_conversation: false,
    }), { status: 200, headers: { "Content-Type": "application/json" } }));
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConversationSidebar: React.ComponentType<Record<string, unknown>>;
  }>(SIDEBAR_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  // Before settings/meta resolve, autoNewConversation is null -> neither button flashes!
  const beforeLoad = renderer.mount(React.createElement(mod.ModConversationSidebar, makeSidebarProps()));
  assert.ok(!beforeLoad.html.includes("sidebar-new-compact"));
  assert.ok(!beforeLoad.html.includes('class="new-conversation-button"'));

  resolveSettings(new Response(JSON.stringify({
    enabled: true,
    match_threshold: 0.42,
    save_audio_recordings: true,
    auto_new_conversation: false,
    microphone_asr_engine: "auto_chinese",
    auto_generate_summary: false,
  }), { status: 200, headers: { "Content-Type": "application/json" } }));
  await new Promise((r) => setImmediate(r));
  const afterLoad = renderer.rerender();
  assert.ok(afterLoad.html.includes('class="new-conversation-button"'));
  assert.equal(metaCalls, 1);

  // Live subtitle tick (only subtitleCount & updatedAt change) -> must NOT re-fetch meta
  const updatedConvs = makeConversations().map((c, idx) => (
    idx === 0 ? { ...c, subtitleCount: c.subtitleCount + 1, updatedAt: new Date(Date.now() + 1000).toISOString() } : c
  ));
  renderer.rerender(React.createElement(mod.ModConversationSidebar, makeSidebarProps({ conversations: updatedConvs })));
  await new Promise((r) => setImmediate(r));
  assert.equal(metaCalls, 1);
  renderer.unmount();
});
