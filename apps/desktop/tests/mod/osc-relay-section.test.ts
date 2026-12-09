import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { Health } from "../../src/core-client/types.ts";
import {
  applyOscUnifiedSendFormat,
  computeDragSlotShift,
  createLatestWriteQueue,
  DEFAULT_OSC_HOLD_SECONDS,
  DEFAULT_OSC_PRIORITY_ORDER,
  DEFAULT_UNITEXT_ROUTING,
  deriveUnitextCoarseGates,
  MAX_OSC_HOLD_SECONDS,
  moveOscPriorityChannel,
  moveOscPriorityToIndex,
  normalizeOscHoldSeconds,
  normalizeOscPriorityOrder,
  normalizeOscRelaySettings,
  normalizeUnitextRoutingSettings,
  resolveOscUnifiedSendFormat,
  toggleChatboxRelaySource,
  toggleUnitextRoutingSource,
  validateUnitextEnable,
  validateVrchatPort,
} from "../../src/mod/osc/osc-relay-policy.ts";
import { DEFAULT_FEATURE_SETTINGS } from "../../src/settings/feature-availability.ts";
import type { Settings } from "../../src/settings/types.ts";
import { DEFAULT_VISION_SETTINGS } from "../../src/settings/vision-settings.ts";
import { DEFAULT_OCR_SETTINGS, DEFAULT_VR_OVERLAY_SETTINGS } from "../../src/settings/vr-overlay-settings.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

const VRCHAT_OUTPUT_HUB_PATH = fileURLToPath(
  new URL("../../src/mod/osc/ModVrchatOutputHub.tsx", import.meta.url),
);
const MOD_CONNECTIONS_SECTION_PATH = fileURLToPath(
  new URL("../../src/mod/settings/ModConnectionsSection.tsx", import.meta.url),
);
const CORE_RUNTIME_PATH = fileURLToPath(
  new URL("../../src/core-client/useCoreRuntime.ts", import.meta.url),
);

function installFetchStub(
  t: test.TestContext,
  fetchImpl: (url: string, init?: RequestInit) => Promise<Response>,
) {
  const prevFetch = globalThis.fetch;
  const prevWindow = (globalThis as Record<string, unknown>).window;
  (globalThis as Record<string, unknown>).window = {
    setTimeout: globalThis.setTimeout.bind(globalThis),
    clearTimeout: globalThis.clearTimeout.bind(globalThis),
  };
  globalThis.fetch = ((input: string | URL | Request, init?: RequestInit) =>
    fetchImpl(
      typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url,
      init,
    )) as typeof fetch;
  t.after(() => {
    globalThis.fetch = prevFetch;
    if (prevWindow === undefined) {
      delete (globalThis as Record<string, unknown>).window;
    } else {
      (globalThis as Record<string, unknown>).window = prevWindow;
    }
  });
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
      enabled: true,
      port: 9000,
      mute_sync_enabled: true,
      preserve_original_text: true,
      translation_strategy: "preferred_only",
      inbound: {
        enabled: false,
        port: 9002,
        intercept_chatbox_input: true,
        forward_unmatched: true,
      },
    },
    unitext: {
      enabled: true,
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
      enabled: false,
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

test("osc-relay-policy normalizes UnitextRoutingSettings, priority order, hold seconds, presets, source toggles, and unified ports", () => {
  assert.deepEqual(normalizeUnitextRoutingSettings(), DEFAULT_UNITEXT_ROUTING);
  assert.equal(DEFAULT_UNITEXT_ROUTING.hybrid_streaming, true);
  assert.equal(DEFAULT_UNITEXT_ROUTING.skip_untranslated, false);
  assert.equal(DEFAULT_UNITEXT_ROUTING.filter_vrc_players_by_voiceprint, false);

  assert.deepEqual(
    normalizeOscPriorityOrder(["world", "world", "manual"]),
    ["world", "manual", "osc_inbound", "microphone", "player"],
  );
  assert.deepEqual(
    moveOscPriorityChannel(DEFAULT_OSC_PRIORITY_ORDER, "microphone", -1),
    ["manual", "microphone", "osc_inbound", "world", "player"],
  );
  assert.deepEqual(
    normalizeOscHoldSeconds({ manual: 99, world: -5, player: 0 }),
    {
      ...DEFAULT_OSC_HOLD_SECONDS,
      manual: MAX_OSC_HOLD_SECONDS,
      world: 0,
      player: 0,
    },
  );

  const base = normalizeOscRelaySettings();

  // Unified 6-way OSC send format maps cleanly onto preserve_original_text + message_format + osc_original_only
  assert.equal(
    resolveOscUnifiedSendFormat(
      { preserve_original_text: true, message_format: "original_newline_translation" },
      { osc_original_only: true },
    ),
    "original_only",
  );
  assert.equal(
    resolveOscUnifiedSendFormat(
      { preserve_original_text: false, message_format: "slash_separated" },
      { osc_original_only: false },
    ),
    "translation_only",
  );
  assert.equal(
    resolveOscUnifiedSendFormat(
      { preserve_original_text: true, message_format: "slash_separated" },
      { osc_original_only: false },
    ),
    "slash_separated",
  );
  assert.deepEqual(applyOscUnifiedSendFormat("original_only"), {
    oscPatch: { preserve_original_text: true },
    oscOriginalOnly: true,
  });
  assert.deepEqual(applyOscUnifiedSendFormat("translation_only"), {
    oscPatch: { preserve_original_text: false },
    oscOriginalOnly: false,
  });
  assert.deepEqual(applyOscUnifiedSendFormat("translation_newline_original"), {
    oscPatch: { preserve_original_text: true, message_format: "translation_newline_original" },
    oscOriginalOnly: false,
  });

  // Coarse UniText gates derive from fine-grained UnitextRoutingSettings
  assert.deepEqual(
    deriveUnitextCoarseGates({
      ...DEFAULT_UNITEXT_ROUTING,
      include_world_audio: false,
      include_game_ocr: false,
      include_player_voices: false,
    }),
    { include_microphone: true, include_speaker: false },
  );
  assert.deepEqual(
    deriveUnitextCoarseGates({
      ...DEFAULT_UNITEXT_ROUTING,
      include_microphone: false,
      include_world_audio: true,
    }),
    { include_microphone: false, include_speaker: true },
  );

  // Toggling Chatbox player from disabled relay must NOT wake up world audio / game OCR
  const onlyPlayer = toggleChatboxRelaySource(base, "player");
  assert.equal(onlyPlayer.enabled, true);
  assert.equal(onlyPlayer.include_player_voices, true);
  assert.equal(onlyPlayer.include_world_audio, false);
  assert.equal(onlyPlayer.include_game_ocr, false);

  // Toggling UniText player when coarse include_speaker was false must NOT wake up world
  const utPlayerOnly = toggleUnitextRoutingSource(base, "player", {
    includeMicrophone: true,
    includeSpeaker: false,
  });
  assert.equal(utPlayerOnly.unitext.include_player_voices, true);
  assert.equal(utPlayerOnly.unitext.include_world_audio, false);
  assert.equal(utPlayerOnly.unitext.include_game_ocr, false);

  // Chatbox self-source toggles work freely (manual, microphone, osc_inbound)
  const manualOff = toggleChatboxRelaySource(base, "manual");
  assert.equal(manualOff.include_manual, false);
  const micOff = toggleChatboxRelaySource(manualOff, "microphone");
  assert.equal(micOff.include_microphone, false);

  // Live neighbor displacement & destination-index drag reordering
  assert.deepEqual(
    moveOscPriorityToIndex(DEFAULT_OSC_PRIORITY_ORDER, "manual", 2),
    ["osc_inbound", "microphone", "manual", "world", "player"],
  );
  assert.deepEqual(
    moveOscPriorityToIndex(DEFAULT_OSC_PRIORITY_ORDER, "world", 0),
    ["world", "manual", "osc_inbound", "microphone", "player"],
  );
  assert.deepEqual(
    moveOscPriorityToIndex(DEFAULT_OSC_PRIORITY_ORDER, "microphone", 2),
    [...DEFAULT_OSC_PRIORITY_ORDER],
  );
  // Dragging index 0 down to index 2 shifts 0 -> +100, 1 -> -50, 2 -> -50, 3 -> 0
  assert.equal(computeDragSlotShift(0, 0, 2, 50), 100);
  assert.equal(computeDragSlotShift(1, 0, 2, 50), -50);
  assert.equal(computeDragSlotShift(2, 0, 2, 50), -50);
  assert.equal(computeDragSlotShift(3, 0, 2, 50), 0);
  // Dragging index 3 up to index 1 shifts 3 -> -100, 1 -> +50, 2 -> +50, 0 -> 0
  assert.equal(computeDragSlotShift(0, 3, 1, 50), 0);
  assert.equal(computeDragSlotShift(1, 3, 1, 50), 50);
  assert.equal(computeDragSlotShift(2, 3, 1, 50), 50);
  assert.equal(computeDragSlotShift(3, 3, 1, 50), -100);

  // Unified port conflict validation
  const portCtx = {
    oscPort: 9000,
    unitextEnabled: true,
    unitextPort: 9000,
    inboundEnabled: true,
    inboundPort: 9002,
  };
  assert.equal(validateVrchatPort("osc", 0, portCtx), "invalid_port");
  assert.equal(validateVrchatPort("osc", 9002, portCtx), "conflict_osc");
  assert.equal(validateVrchatPort("osc", 9005, portCtx), null);
  assert.equal(validateVrchatPort("unitext", 9002, portCtx), "conflict_unitext");
  assert.equal(validateVrchatPort("inbound", 9000, portCtx), "conflict_osc");
  assert.equal(validateVrchatPort("inbound", 9001, portCtx), "conflict_unitext");
  assert.equal(
    validateUnitextEnable({ ...portCtx, inboundPort: 9001 }),
    "conflict_unitext",
  );
});

test("createLatestWriteQueue serializes and coalesces concurrent writes without races", async () => {
  const started: number[] = [];
  const resolvers: Array<(v: string) => void> = [];
  let inFlight = 0;
  let maxConcurrent = 0;

  const queue = createLatestWriteQueue<number, string>((value) => {
    started.push(value);
    inFlight += 1;
    maxConcurrent = Math.max(maxConcurrent, inFlight);
    return new Promise<string>((resolve) => {
      resolvers.push((res) => {
        inFlight -= 1;
        resolve(res);
      });
    });
  });

  const p1 = queue.enqueue(1);
  const p2 = queue.enqueue(2);
  const p3 = queue.enqueue(3);

  assert.deepEqual(started, [1]);
  assert.equal(maxConcurrent, 1);

  resolvers[0]("ok-1");
  assert.equal(await p1, "ok-1");
  // Wait microtask for drain()
  await new Promise((r) => setImmediate(r));
  // Intermediate write (2) was coalesced; only latest (3) was sent
  assert.deepEqual(started, [1, 3]);
  assert.equal(maxConcurrent, 1);

  resolvers[1]("ok-3");
  assert.deepEqual(await Promise.all([p2, p3]), ["ok-3", "ok-3"]);
  assert.equal(queue.isBusy(), false);
});

test("P0 re-render storm fix: shellHealthKey and settingsHealthKey ignore volatile last_sent_at and inbound counters", async (t) => {
  const coreMod = await bundleWithReactHarness<{
    shellHealthKey: (health: Health | null) => string | null;
    settingsHealthKey: (health: Health | null) => string | null;
  }>(CORE_RUNTIME_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const baseHealth: Health = {
    status: "ok",
    capture_running: true,
    capture_requested: true,
    microphone_capture_state: "running",
    audio_device: null,
    asr_status: "ready",
    vad_backend: "silero",
    vad_model_version: "v5",
    last_error: null,
    vrchat_mute_sync: { enabled: true, connection: "connected", muted: false, last_error: null },
    osc: {
      enabled: true,
      target: "127.0.0.1:9000",
      status: "ready",
      last_error: null,
      last_sent_at: "2026-12-08T00:00:01Z",
      dropped_messages: 0,
      send_gate: "open",
    },
    unitext: {
      enabled: true,
      status: "ready",
      target: "127.0.0.1:9000",
      detected_tier: "standard",
      active_tier: "standard",
      last_error: null,
      last_sent_at: "2026-12-08T00:00:01Z",
    },
    osc_inbound: {
      enabled: true,
      state: "listening",
      listen_address: "127.0.0.1:9002",
      received_packets: 10,
      intercepted_chatbox_messages: 2,
      forwarded_packets: 8,
      dropped_messages: 0,
      decode_errors: 0,
      last_received_at: "2026-12-08T00:00:01Z",
      last_error: null,
    },
  };

  const tickedHealth: Health = {
    ...baseHealth,
    osc: {
      ...baseHealth.osc!,
      last_sent_at: "2026-12-08T00:00:04Z",
      dropped_messages: 3,
    },
    unitext: {
      ...baseHealth.unitext!,
      last_sent_at: "2026-12-08T00:00:04Z",
    },
    osc_inbound: {
      ...baseHealth.osc_inbound!,
      received_packets: 999,
      intercepted_chatbox_messages: 42,
      forwarded_packets: 957,
      last_received_at: "2026-12-08T00:00:04Z",
    },
  };

  assert.equal(
    coreMod.mod.shellHealthKey(baseHealth),
    coreMod.mod.shellHealthKey(tickedHealth),
    "shellHealthKey must remain stable when only volatile OSC/UniText timestamps tick",
  );
  assert.equal(
    coreMod.mod.settingsHealthKey(baseHealth),
    coreMod.mod.settingsHealthKey(tickedHealth),
    "settingsHealthKey must remain stable when only volatile OSC/UniText/Inbound counters tick",
  );

  // Real state transitions still trigger re-render
  const mutedHealth: Health = {
    ...baseHealth,
    osc: { ...baseHealth.osc!, send_gate: "blocked_vrchat_muted" },
  };
  assert.notEqual(
    coreMod.mod.shellHealthKey(baseHealth),
    coreMod.mod.shellHealthKey(mutedHealth),
  );
  assert.notEqual(
    coreMod.mod.settingsHealthKey(baseHealth),
    coreMod.mod.settingsHealthKey(mutedHealth),
  );
});

test("ModVrchatOutputHub renders unified 3-layer hub, dual-screen preset, contextual drawers, and collapsed Advanced priority editor", async (t) => {
  const savedRelayPayloads: Record<string, unknown>[] = [];
  installFetchStub(t, async (url, init) => {
    if (url.endsWith("/api/osc/relay") && init?.method === "PUT") {
      const parsed = JSON.parse(String(init.body)) as Record<string, unknown>;
      savedRelayPayloads.push(parsed);
      return new Response(
        JSON.stringify({
          settings: parsed,
          osc_enabled: true,
          output_mode: "vrchat_players",
          world_audio_running: false,
          unitext_include_speaker: true,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    if (url.endsWith("/api/osc/relay")) {
      return new Response(
        JSON.stringify({
          settings: normalizeOscRelaySettings({
            enabled: false,
            unitext: { ...DEFAULT_UNITEXT_ROUTING, include_world_audio: false, include_game_ocr: false, include_player_voices: false },
          }),
          osc_enabled: true,
          output_mode: "vrchat_players",
          world_audio_running: false,
          unitext_include_speaker: false,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    return new Response(JSON.stringify({ profiles: [] }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModVrchatOutputHub: React.ComponentType<Record<string, unknown>>;
  }>(VRCHAT_OUTPUT_HUB_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let currentDraft = makeSettings({
    unitext: {
      ...makeSettings().unitext,
      include_microphone: true,
      include_speaker: false,
    },
  });
  const applySettings = (updater: (current: Settings) => Settings) => {
    currentDraft = updater(currentDraft);
  };

  const makeProps = () => ({
    draft: currentDraft,
    health: null,
    saveState: "idle",
    applySettings,
    onTestOsc: async () => {},
  });

  renderer.mount(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  await new Promise((resolve) => setImmediate(resolve));
  const mounted = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));

  // Layer 1: No redundant top "VRChat 字幕输出" heading; 2 flat sink rows with inline actions
  assert.ok(!mounted.html.includes("<h3>VRChat 字幕输出</h3>"));
  assert.ok(!mounted.html.includes("头顶气泡"));
  assert.ok(!mounted.html.includes("模型字幕板"));
  assert.ok(mounted.html.includes('data-output-sink="osc"'));
  assert.ok(mounted.html.includes('data-output-sink="unitext"'));
  assert.ok(mounted.html.includes("<h3>OSC Chatbox</h3>"));
  assert.ok(mounted.html.includes("<h3>UniText</h3>"));
  assert.ok(mounted.html.includes("mod-hub-sink-actions"));
  assert.ok(mounted.html.includes("https://github.com/Dreaminko/UniText"));
  assert.ok(mounted.html.includes("VRChat 闭麦时仅暂停我的麦克风"));

  // Layer 2: Scheme A recessed shared tray + dynamic scope + NO presets + 5 draggable rows with inline hold seconds
  assert.ok(mounted.html.includes('data-shared-output-tray="true"'));
  assert.ok(mounted.html.includes('data-shared-scope="both"'));
  assert.ok(mounted.html.includes("OSC Chatbox · UniText 共用设置"));
  assert.ok(mounted.html.includes("发送内容"));
  assert.ok(!mounted.html.includes("发什么内容"));
  assert.ok(!mounted.html.includes("data-output-scene-preset"));
  for (const source of DEFAULT_OSC_PRIORITY_ORDER) {
    assert.ok(mounted.html.includes(`data-output-source="${source}"`));
    assert.ok(mounted.html.includes(`data-source-drag-handle="${source}"`));
  }
  // Inline hold seconds show ONLY on active Chatbox sources (manual & microphone by default, not world/player)
  assert.ok(mounted.html.includes('data-source-hold="manual"'));
  assert.ok(mounted.html.includes('data-source-hold="microphone"'));
  assert.ok(!mounted.html.includes('data-source-hold="world"'));
  assert.ok(!mounted.html.includes('data-source-hold="player"'));
  assert.ok(mounted.html.includes("127.0.0.1:9002"));
  assert.ok(mounted.html.includes(">Chatbox<"));
  assert.ok(mounted.html.includes(">UniText<"));
  assert.ok(!mounted.html.includes("mod-hub-sink-pill active locked"));
  assert.ok(!mounted.html.includes('data-context-drawer="world-player"'));
  assert.ok(!mounted.html.includes('data-context-drawer="osc-inbound"'));

  // Clicking Chatbox pill on "自己打字" turns include_manual OFF and hides its inline hold input
  const oscPills = mounted.elements.filter(
    (el) => el.type === "button" && el.props["data-source-sink"] === "osc",
  );
  assert.equal(oscPills.length, 5);
  assert.equal(oscPills[0].props.disabled, undefined);
  assert.equal(oscPills[2].props.disabled, undefined);
  (oscPills[0].props.onClick as () => void)();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(savedRelayPayloads.at(-1)?.include_manual, false);

  // Drag handle keyboard reorder on "自己的麦克风" moves it above "第三方 OSC 接管" and reveals "恢复默认"
  const micHandle = mounted.elements.find(
    (el) => el.type === "button" && el.props["data-source-drag-handle"] === "microphone",
  );
  assert.ok(micHandle);
  (micHandle.props.onKeyDown as (event: { key: string; preventDefault: () => void }) => void)({
    key: "ArrowUp",
    preventDefault: () => {},
  });
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(savedRelayPayloads.at(-1)?.priority_order, [
    "manual",
    "microphone",
    "osc_inbound",
    "world",
    "player",
  ]);
  const afterReorder = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(afterReorder.html.includes('data-reset-priority="true"'));
  const resetBtn = afterReorder.elements.find(
    (el) => el.type === "button" && el.props["data-reset-priority"] === "true",
  );
  assert.ok(resetBtn);
  (resetBtn.props.onClick as () => void)();
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(savedRelayPayloads.at(-1)?.priority_order, [...DEFAULT_OSC_PRIORITY_ORDER]);

  // Per-sink Advanced buttons belong to each sink and start collapsed
  assert.ok(!mounted.html.includes('data-hub-advanced="true"'));
  assert.ok(mounted.html.includes('data-sink-advanced-trigger="osc"'));
  assert.ok(mounted.html.includes('data-sink-advanced-trigger="unitext"'));
  assert.ok(!mounted.html.includes("data-osc-priority-channel"));
  assert.ok(!mounted.html.includes("Hybrid 防闪烁流式模式"));

  // Shared mute sync writes BOTH osc.mute_sync_enabled and unitext.mute_sync_enabled
  const muteSwitch = mounted.elements.find(
    (el) =>
      el.type === "button"
      && el.props.role === "switch"
      && el.props["aria-label"] === "VRChat 闭麦时仅暂停我的麦克风",
  );
  assert.ok(muteSwitch);
  (muteSwitch.props.onClick as () => void)();
  assert.equal(currentDraft.osc.mute_sync_enabled, false);
  assert.equal(currentDraft.unitext.mute_sync_enabled, false);

  // Turning on UniText world source opens contextual world-player drawer; Chatbox-only "同传仅发送译文" stays hidden until Chatbox relays world/player
  const unitextPills = afterReorder.elements.filter(
    (el) => el.type === "button" && el.props["data-source-sink"] === "unitext",
  );
  assert.equal(unitextPills.length, 5);
  (unitextPills[3].props.onClick as () => void)();
  await new Promise((resolve) => setImmediate(resolve));
  const afterWorldUt = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.equal(currentDraft.unitext.include_speaker, true);
  assert.ok(afterWorldUt.html.includes('data-context-drawer="world-player"'));
  assert.ok(!afterWorldUt.html.includes('data-world-relay-translation-only="true"'));

  // Turning on Chatbox world source reveals contextual "同传仅发送译文" inside world-player drawer
  const afterUtOscPills = afterWorldUt.elements.filter(
    (el) => el.type === "button" && el.props["data-source-sink"] === "osc",
  );
  (afterUtOscPills[3].props.onClick as () => void)();
  await new Promise((resolve) => setImmediate(resolve));
  const afterWorldBoth = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(afterWorldBoth.html.includes('data-world-relay-translation-only="true"'));

  // Turning on Third-party OSC inbound reveals inline editable port 127.0.0.1:[9002] right in its status bar
  (afterUtOscPills[1].props.onClick as () => void)();
  await new Promise((resolve) => setImmediate(resolve));
  const afterInboundOn = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(afterInboundOn.html.includes('data-context-drawer="osc-inbound"'));
  assert.ok(afterInboundOn.html.includes('data-inline-port="inbound"'));

  // Expand OSC Chatbox's own Advanced -> shows unified "发送格式" select + inline editable port, NO duplicate status line or priority list
  const oscAdvBtn = afterInboundOn.elements.find(
    (el) => el.type === "button" && el.props["data-sink-advanced-trigger"] === "osc",
  );
  assert.ok(oscAdvBtn);
  (oscAdvBtn.props.onClick as () => void)();
  const oscExpanded = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(oscExpanded.html.includes('data-sink-advanced="osc" data-expanded="true"'));
  assert.ok(oscExpanded.html.includes('data-osc-send-format="true"'));
  assert.ok(oscExpanded.html.includes('data-inline-port="osc"'));
  assert.ok(!oscExpanded.html.includes("<strong>OSC 发送器就绪</strong><p>OSC 发送器就绪</p>"));
  assert.ok(!oscExpanded.html.includes("data-osc-priority-channel"));
  assert.ok(!oscExpanded.html.includes("Hybrid 防闪烁流式模式"));

  // Expand UniText's own Advanced -> reveals inline editable port + Hybrid anti-flicker toggle
  const unitextAdvBtn = oscExpanded.elements.find(
    (el) => el.type === "button" && el.props["data-sink-advanced-trigger"] === "unitext",
  );
  assert.ok(unitextAdvBtn);
  (unitextAdvBtn.props.onClick as () => void)();
  const unitextExpanded = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(unitextExpanded.html.includes('data-sink-advanced="unitext" data-expanded="true"'));
  assert.ok(unitextExpanded.html.includes('data-inline-port="unitext"'));
  assert.ok(unitextExpanded.html.includes("Hybrid 防闪烁流式模式"));

  // UniText-only mode hides drag handles & hold seconds cleanly and updates scope badge
  currentDraft = makeSettings({
    osc: { ...currentDraft.osc, enabled: false },
    unitext: { ...currentDraft.unitext, enabled: true },
  });
  const unitextOnly = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(unitextOnly.html.includes('data-shared-scope="unitext"'));
  assert.ok(unitextOnly.html.includes("UniText 发送设置"));
  assert.ok(unitextOnly.html.includes("选择需要显示到 UniText 的内容来源。"));
  assert.ok(!unitextOnly.html.includes("data-source-drag-handle"));
  assert.ok(!unitextOnly.html.includes("data-source-hold"));

  // Turning both sinks OFF removes sink action triggers/status badges and collapses the active body
  currentDraft = makeSettings({
    osc: { ...currentDraft.osc, enabled: false },
    unitext: { ...currentDraft.unitext, enabled: false },
  });
  const bothOff = renderer.rerender(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(!bothOff.html.includes('data-sink-advanced-trigger="osc"'));
  assert.ok(!bothOff.html.includes('data-sink-advanced-trigger="unitext"'));
  assert.ok(!bothOff.html.includes("mod-hub-sink-status"));
  assert.ok(bothOff.html.includes('aria-hidden="true"'));
  renderer.unmount();

  // Fresh mount with both sinks OFF renders only the clean 2-row native surface
  const cleanOff = renderer.mount(React.createElement(mod.ModVrchatOutputHub, makeProps()));
  assert.ok(!cleanOff.html.includes('data-sink-advanced-trigger="osc"'));
  assert.ok(!cleanOff.html.includes('data-sink-advanced-trigger="unitext"'));
  assert.ok(!cleanOff.html.includes("mod-hub-sink-status"));
  assert.ok(!cleanOff.html.includes('data-output-source="manual"'));
  renderer.unmount();
});

test("ModConnectionsSection wraps VRChat Output Hub alongside Anki, VRCX, and External API cards", async (t) => {
  installFetchStub(t, async (url) => {
    if (url.endsWith("/api/osc/relay")) {
      return new Response(JSON.stringify({ settings: normalizeOscRelaySettings() }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    return new Response(JSON.stringify({ profiles: [] }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConnectionsSection: React.ComponentType<Record<string, unknown>>;
  }>(MOD_CONNECTIONS_SECTION_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const settings = makeSettings();
  const out = renderer.mount(
    React.createElement(mod.ModConnectionsSection, {
      draft: settings,
      features: settings.features,
      health: null,
      saveState: "idle",
      applySettings: () => {},
      onTest: async () => {},
      anki: {
        status: null,
        busy: false,
        message: "",
        portText: "8765",
        portError: "",
        deckNames: [],
        modelOptions: [],
        frontFieldOptions: [],
        backFieldOptions: [],
        onLoadStatus: async () => {},
        onSetPortText: () => {},
        onCommitPort: () => {},
        onUpdate: () => {},
      },
    }),
  );

  assert.ok(out.html.includes('data-vrchat-output-hub="true"'));
  assert.ok(out.html.includes("Anki"));
  assert.ok(out.html.includes("VRCX"));
  assert.ok(out.html.includes("external-api-settings"));
  renderer.unmount();
});
