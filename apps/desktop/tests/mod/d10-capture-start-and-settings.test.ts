import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { ConversationCatalog } from "../../src/conversations/conversations.ts";
import type * as CapturePolicyModule from "../../src/mod/conversations/capture-start-policy.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

const POLICY_PATH = fileURLToPath(
  new URL("../../src/mod/conversations/capture-start-policy.ts", import.meta.url),
);

const SAMPLE_CATALOG: ConversationCatalog = {
  conversations: [
    {
      id: "conv-room",
      started_at: "2026-12-03T10:00:00Z",
      ended_at: null,
      automatic_title: "Heart and Mind - 好友+",
      custom_title: null,
      icon: null,
      subtitle_count: 0,
      updated_at: "2026-12-03T10:00:00Z",
      active: true,
    },
  ],
};

test("D10: resolveCaptureStartConversation delegates to upstream when backend returns delegate_upstream or fails", async (t) => {
  const { mod } = await bundleWithReactHarness<typeof CapturePolicyModule>(POLICY_PATH, {
    onCleanup: (fn) => t.after(fn),
  });

  const newFallback = await mod.resolveCaptureStartConversation({
    fallbackBehavior: "new_conversation",
    prepare: async () => ({ action: "delegate_upstream" }),
  });
  assert.deepEqual(newFallback, {
    action: "delegate_upstream",
    shouldCreateUpstreamConversation: true,
  });

  const continueFallback = await mod.resolveCaptureStartConversation({
    fallbackBehavior: "continue_current",
    prepare: async () => ({ action: "delegate_upstream" }),
  });
  assert.deepEqual(continueFallback, {
    action: "delegate_upstream",
    shouldCreateUpstreamConversation: false,
  });

  const errorFallback = await mod.resolveCaptureStartConversation({
    fallbackBehavior: "new_conversation",
    prepare: async () => { throw new Error("network down"); },
  });
  assert.deepEqual(errorFallback, {
    action: "delegate_upstream",
    shouldCreateUpstreamConversation: true,
  });
});

test("D10: continue/stamped/rotated skip upstream second create; rotated activates catalog and clears lookup", async (t) => {
  const { mod } = await bundleWithReactHarness<typeof CapturePolicyModule>(POLICY_PATH, {
    onCleanup: (fn) => t.after(fn),
  });

  for (const action of ["continue", "stamped", "rotated"] as const) {
    let lookupCleared = 0;
    const applied: Array<{ catalog: ConversationCatalog; mode: string }> = [];
    const decision = await mod.resolveCaptureStartConversation({
      fallbackBehavior: "new_conversation",
      clearLookup: () => { lookupCleared += 1; },
      onCatalogUpdated: (catalog, mode) => { applied.push({ catalog, mode }); },
      prepare: async () => ({ action, catalog: SAMPLE_CATALOG }),
    });

    assert.equal(decision.action, action);
    assert.equal(decision.shouldCreateUpstreamConversation, false);
    assert.equal(applied.length, 1);
    assert.equal(applied[0].mode, action === "rotated" ? "active" : "preserve");
    assert.equal(lookupCleared, action === "rotated" ? 1 : 0);
  }
});

test("D10: createCaptureStartPolicy consumes decision once and never leaks across subsequent starts", async (t) => {
  const { mod } = await bundleWithReactHarness<typeof CapturePolicyModule>(POLICY_PATH, {
    onCleanup: (fn) => t.after(fn),
  });

  const policy = mod.createCaptureStartPolicy();
  await policy.prepare({
    fallbackBehavior: "new_conversation",
    prepare: async () => ({ action: "continue", catalog: SAMPLE_CATALOG }),
  });

  // First consume uses the prepared decision (skip upstream create)
  assert.equal(policy.consumeShouldCreateUpstream("new_conversation"), false);
  // Second consume without prepare falls back cleanly to upstream preference
  assert.equal(policy.consumeShouldCreateUpstream("new_conversation"), true);
  assert.equal(policy.consumeShouldCreateUpstream("continue_current"), false);
});

test("D10 P2-6 regression: cancelling preparePlayerAudioStart prevents calling POST /api/mod/conversations/prepare-capture-start", async (t) => {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevFetch = globalThis.fetch;
  const callOrder: string[] = [];
  let prepareApiCalls = 0;

  Object.assign(globalThis, {
    window: { setTimeout: () => 1, clearTimeout: () => {} },
    fetch: async (input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.endsWith("/api/mod/conversations/prepare-capture-start")) {
        prepareApiCalls += 1;
        callOrder.push("prepare-capture-start");
        return new Response(JSON.stringify({ action: "continue", catalog: SAMPLE_CATALOG }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    },
  });
  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    globalThis.fetch = prevFetch;
  });

  const { mod } = await bundleWithReactHarness<typeof CapturePolicyModule>(POLICY_PATH, {
    onCleanup: (fn) => t.after(fn),
  });

  const policy = mod.createCaptureStartPolicy();

  // Case 1: user cancels player audio preparation -> returns false, 0 calls to prepare-capture-start
  const cancelledResult = await policy.runBeforeStart({
    needsPlayerAudioStart: true,
    preparePlayerAudioStart: async () => {
      callOrder.push("player-audio-cancel");
      return false;
    },
    fallbackBehavior: "new_conversation",
  });
  assert.equal(cancelledResult, false);
  assert.equal(prepareApiCalls, 0);

  // Case 2: player audio preparation succeeds -> calls prepare-capture-start strictly AFTER it
  const okResult = await policy.runBeforeStart({
    needsPlayerAudioStart: true,
    preparePlayerAudioStart: async () => {
      callOrder.push("player-audio-ok");
      return true;
    },
    fallbackBehavior: "new_conversation",
  });
  assert.equal(okResult, true);
  assert.equal(prepareApiCalls, 1);
  assert.deepEqual(callOrder, ["player-audio-cancel", "player-audio-ok", "prepare-capture-start"]);
  assert.equal(policy.consumeShouldCreateUpstream("new_conversation"), false);
});

test("D10 & D09 settings section keeps upstream select, renders exact D10 note underneath, and exposes 3 mod toggles", async (t) => {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevStorage = (globalThis as Record<string, unknown>).localStorage;
  const prevFetch = globalThis.fetch;

  const storage = new Map<string, string>();
  const putPayloads: Array<Record<string, unknown>> = [];
  let serverSettings = {
    enabled: true,
    match_threshold: 0.42,
    save_audio_recordings: true,
    auto_new_conversation: true,
    microphone_asr_engine: "auto_chinese",
    auto_generate_summary: true,
  };

  let convSettings = {
    title_display_mode: "world",
    world_title_parts: ["world", "room_type"],
    summary_prompt: "",
    summary_max_chars: 400,
    retain_pinned_audio: true,
    timeline_mode: "world",
    timeline_fallback_ai: true,
    auto_generate_segments: false,
    segments_prompt: "",
    segments_model_use_default: true,
    segments_model_profile_id: null,
    segments_model_name: "",
    local_draft_engine: "auto",
  };

  Object.assign(globalThis, {
    window: { setTimeout: () => 1, clearTimeout: () => {}, addEventListener() {}, removeEventListener() {} },
    localStorage: {
      getItem: (k: string) => storage.get(k) ?? null,
      setItem: (k: string, v: string) => { storage.set(k, v); },
      removeItem: (k: string) => { storage.delete(k); },
    },
    fetch: async (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      if (url.endsWith("/api/mod/conversations/settings")) {
        if (method === "PUT") {
          const body = JSON.parse(String(init?.body ?? "{}")) as typeof convSettings;
          convSettings = { ...convSettings, ...body };
        }
        return new Response(JSON.stringify(convSettings), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith("/api/speakers/settings") && method === "PUT") {
        const body = JSON.parse(String(init?.body ?? "{}")) as typeof serverSettings;
        putPayloads.push(body);
        serverSettings = { ...serverSettings, ...body };
        return new Response(JSON.stringify(serverSettings), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    },
  });

  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    if (prevStorage === undefined) Reflect.deleteProperty(globalThis, "localStorage");
    else Object.assign(globalThis, { localStorage: prevStorage });
    globalThis.fetch = prevFetch;
  });

  const SECTION_PATH = fileURLToPath(
    new URL("../../src/settings/sections/ConversationTitleSettingsSection.tsx", import.meta.url),
  );

  const { mod, renderer } = await bundleWithReactHarness<{
    ConversationTitleSettingsSection: React.ComponentType<Record<string, unknown>>;
  }>(SECTION_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  renderer.mount(
    React.createElement(mod.ConversationTitleSettingsSection, {
      config: {
        auto_generate: false,
        profile_id: "",
        model: "",
        output_language: "auto",
      },
      profiles: [],
      onChange: () => {},
    }),
  );
  await new Promise((r) => setImmediate(r));
  const { html, elements } = renderer.rerender();

  // Upstream start behavior select is preserved
  const selectIdx = html.indexOf("system-select-setting");
  const noteText = "开启自动分会话时，仅在未检测到 VRChat 时生效";
  const noteIdx = html.indexOf(noteText);
  assert.ok(selectIdx >= 0, "Expected upstream start behavior select");
  assert.ok(noteIdx > selectIdx, "Expected exact D10 note directly after upstream start behavior select");

  // ModConversationSettingsSlot renders unified title mode + world format + core mod toggles
  assert.ok(html.includes("对话标题显示"));
  assert.ok(html.includes("世界名称显示格式"));
  assert.ok(html.includes("切世界自动开会话"));
  assert.ok(html.includes("会话结束自动生成概览总结"));
  assert.ok(html.includes("保留原声录音（7 天留存）"));
  assert.ok(html.includes("置顶对话自动保留原始录音"));
  assert.ok(html.includes("右侧导航时间轴"));

  // Toggling "切世界自动开会话" calls PUT /api/speakers/settings with auto_new_conversation: false
  const autoSplitSwitch = elements.find(
    (el) => el.type === "button" && el.props.role === "switch" && el.props["aria-label"] === "切世界自动开会话",
  );
  assert.ok(autoSplitSwitch);
  assert.equal(autoSplitSwitch.props["aria-checked"], true);
  (autoSplitSwitch.props.onClick as () => void)();
  await new Promise((r) => setImmediate(r));

  assert.equal(putPayloads.length, 1);
  assert.equal(putPayloads[0].auto_new_conversation, false);
  renderer.unmount();
});
