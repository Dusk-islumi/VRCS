import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { SpeakerSettings } from "../../src/mod/speakers/api.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

const STORE_PATH = fileURLToPath(
  new URL("../../src/mod/conversations/mod-settings-store.ts", import.meta.url),
);
const MIC_ROW_PATH = fileURLToPath(
  new URL("../../src/mod/asr/MicrophoneAsrOverrideRow.tsx", import.meta.url),
);
const LIVE_AUDIO_PATH = fileURLToPath(
  new URL("../../src/mod/speakers/LiveConversationAudioControl.tsx", import.meta.url),
);

function installFetchAndDom(
  t: test.TestContext,
  fetchHandler: (url: string, init?: RequestInit) => Promise<Response>,
) {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevDocument = (globalThis as Record<string, unknown>).document;
  const prevFetch = globalThis.fetch;

  Object.assign(globalThis, {
    window: {
      setTimeout: () => 1,
      clearTimeout: () => {},
      setInterval: () => 1,
      clearInterval: () => {},
      addEventListener() {},
      removeEventListener() {},
    },
    document: {
      addEventListener() {},
      removeEventListener() {},
    },
    fetch: (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      return fetchHandler(url, init);
    },
  });

  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    if (prevDocument === undefined) Reflect.deleteProperty(globalThis, "document");
    else Object.assign(globalThis, { document: prevDocument });
    globalThis.fetch = prevFetch;
  });
}

test("P1-2 regression: updateModSettings always re-fetches latest full settings before PUT and preserves unrelated fields", async (t) => {
  let serverSettings: SpeakerSettings = {
    enabled: false,
    match_threshold: 0.35,
    save_audio_recordings: false,
    auto_new_conversation: false,
    microphone_asr_engine: "sensevoice_small",
    auto_generate_summary: false,
  };
  const calls: Array<{ method: string; url: string; body?: SpeakerSettings }> = [];

  installFetchAndDom(t, async (url, init) => {
    const method = init?.method ?? "GET";
    if (url.endsWith("/api/speakers/settings") && method === "GET") {
      calls.push({ method, url });
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    if (url.endsWith("/api/speakers/settings") && method === "PUT") {
      const body = JSON.parse(String(init?.body ?? "{}")) as SpeakerSettings;
      calls.push({ method, url, body });
      serverSettings = body;
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    return new Response("{}", { status: 404 });
  });

  const { mod } = await bundleWithReactHarness<{
    getCachedModSettings: () => SpeakerSettings | null;
    publishModSettings: (s: SpeakerSettings) => SpeakerSettings;
    updateModSettings: (patch: Partial<SpeakerSettings>) => Promise<SpeakerSettings>;
  }>(STORE_PATH, { onCleanup: (fn) => t.after(fn) });

  // Even if cached settings had stale values, updateModSettings MUST GET first before PUT
  mod.publishModSettings({
    enabled: true,
    match_threshold: 0.5,
    save_audio_recordings: true,
    auto_new_conversation: true,
    microphone_asr_engine: "auto_chinese",
    auto_generate_summary: true,
  });

  const saved = await mod.updateModSettings({ microphone_asr_engine: "funasr_nano" });
  assert.equal(calls.length, 2);
  assert.equal(calls[0].method, "GET");
  assert.equal(calls[1].method, "PUT");
  assert.deepEqual(calls[1].body, {
    enabled: false,
    match_threshold: 0.35,
    save_audio_recordings: false,
    auto_new_conversation: false,
    microphone_asr_engine: "funasr_nano",
    auto_generate_summary: false,
  });
  assert.deepEqual(saved, calls[1].body);
  assert.deepEqual(mod.getCachedModSettings(), calls[1].body);
});

test("P1-2 regression: MicrophoneAsrOverrideRow disables control on load failure (never PUTs defaults) and preserves mod flags on change", async (t) => {
  let failGet = true;
  let serverSettings: SpeakerSettings = {
    enabled: true,
    match_threshold: 0.35,
    save_audio_recordings: true,
    auto_new_conversation: false,
    microphone_asr_engine: "auto_chinese",
    auto_generate_summary: false,
  };
  const putPayloads: SpeakerSettings[] = [];

  installFetchAndDom(t, async (url, init) => {
    const method = init?.method ?? "GET";
    if (url.endsWith("/api/speakers/settings") && method === "GET") {
      if (failGet) return new Response("server down", { status: 503 });
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    if (url.endsWith("/api/speakers/settings") && method === "PUT") {
      const body = JSON.parse(String(init?.body ?? "{}")) as SpeakerSettings;
      putPayloads.push(body);
      serverSettings = body;
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    return new Response(JSON.stringify({ models: [] }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    MicrophoneAsrOverrideRow: React.ComponentType<Record<string, unknown>>;
  }>(MIC_ROW_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const draft = {
    asr: {
      backend: "local_streaming_asr",
      local_streaming_model: "sensevoice_small",
      local_streaming_threads: 6,
      language: "auto",
      context: "",
      active_profile_id: null,
      cloud: {},
      qwen: { device: "auto", model: "qwen3-asr-0.6b" },
    },
  };
  renderer.mount(React.createElement(mod.MicrophoneAsrOverrideRow, {
    draft,
    profiles: [],
    providerDefinitions: [],
    disabled: false,
  }));
  await new Promise((r) => setImmediate(r));
  const failedState = renderer.rerender();

  // Toggle switch is disabled and error note with retry button is shown
  assert.ok(failedState.html.includes("无法读取当前模块设置"));
  const toggleSwitch = failedState.elements.find(
    (el) => el.type === "button" && el.props.role === "switch",
  );
  assert.ok(toggleSwitch);
  assert.equal(toggleSwitch.props.disabled, true);
  assert.equal(putPayloads.length, 0);

  // Now allow GET to succeed and click Retry
  failGet = false;
  const retryBtn = failedState.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("secondary-button"),
  );
  assert.ok(retryBtn);
  (retryBtn.props.onClick as () => void)();
  await new Promise((r) => setImmediate(r));
  const loadedState = renderer.rerender();
  const enabledSwitch = loadedState.elements.find(
    (el) => el.type === "button" && el.props.role === "switch",
  );
  assert.ok(enabledSwitch);
  assert.equal(enabledSwitch.props.disabled, false);
  renderer.unmount();
});

test("P1-2 regression: LiveConversationAudioControl enabling recordings preserves auto_new_conversation and auto_generate_summary via updateModSettings", async (t) => {
  let serverSettings: SpeakerSettings = {
    enabled: true,
    match_threshold: 0.42,
    save_audio_recordings: false,
    auto_new_conversation: false,
    microphone_asr_engine: "funasr_nano",
    auto_generate_summary: false,
  };
  const calls: Array<{ method: string; url: string; body?: SpeakerSettings }> = [];

  installFetchAndDom(t, async (url, init) => {
    const method = init?.method ?? "GET";
    if (url.endsWith("/api/speakers/settings") && method === "GET") {
      calls.push({ method, url });
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    if (url.endsWith("/api/speakers/settings") && method === "PUT") {
      const body = JSON.parse(String(init?.body ?? "{}")) as SpeakerSettings;
      calls.push({ method, url, body });
      serverSettings = body;
      return new Response(JSON.stringify(serverSettings), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    if (url.includes("/audio/summary")) {
      return new Response(JSON.stringify({
        conversation_id: "conv-1",
        conversation_title: "Test",
        total_clips: 0,
        speakers: [],
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    }
    if (url.endsWith("/api/speakers")) {
      return new Response(JSON.stringify({
        profiles: [],
        settings: serverSettings,
        model_id: "speaker_campplus_zh_en",
        model_installed: true,
        scene: { vrcx_state: "disabled", world_name: null, members: [] },
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    }
    return new Response("{}", { status: 404 });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    LiveConversationAudioControl: React.ComponentType<Record<string, unknown>>;
  }>(LIVE_AUDIO_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const closed = renderer.mount(
    React.createElement(mod.LiveConversationAudioControl, { conversationId: "conv-1" }),
  );
  const pillBtn = closed.elements.find(
    (el) => el.type === "button" && String(el.props.className ?? "").includes("live-mod-pill"),
  );
  assert.ok(pillBtn);
  (pillBtn.props.onClick as () => void)();
  renderer.rerender();
  await new Promise((r) => setImmediate(r));
  const opened = renderer.rerender();

  // Click "立即开启录音保存"
  const enableBtn = opened.elements.find(
    (el) => el.type === "button" && el.props.className === "primary-button" && el.props.children === "立即开启录音保存",
  );
  assert.ok(enableBtn, "Expected enable recordings button when save_audio_recordings is false");
  (enableBtn.props.onClick as () => void)();
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  const putCall = calls.find((c) => c.method === "PUT");
  assert.ok(putCall?.body);
  assert.equal(putCall.body.save_audio_recordings, true);
  assert.equal(putCall.body.auto_new_conversation, false);
  assert.equal(putCall.body.auto_generate_summary, false);
  assert.equal(putCall.body.microphone_asr_engine, "funasr_nano");
  renderer.unmount();
});
