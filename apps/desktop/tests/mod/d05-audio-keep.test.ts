import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

const BUTTON_PATH = fileURLToPath(
  new URL("../../src/mod/speakers/ModSubtitleAudioKeepButton.tsx", import.meta.url),
);
const HOOK_PATH = fileURLToPath(
  new URL("../../src/mod/speakers/useConversationAudioRetention.ts", import.meta.url),
);

test("D05: parseAudioRetentionClips filters clips with audio and applyAudioKeepUpdate syncs all shared-WAV sibling rows", async (t) => {
  const { mod } = await bundleWithReactHarness<{
    parseAudioRetentionClips: (raw: Record<string, { has_audio: boolean; kept: boolean }>) => Record<number, { has_audio: boolean; kept: boolean }>;
    applyAudioKeepUpdate: (
      current: Record<number, { has_audio: boolean; kept: boolean }>,
      update: { subtitle_ids: number[]; kept: boolean },
    ) => Record<number, { has_audio: boolean; kept: boolean }>;
  }>(HOOK_PATH, { onCleanup: (fn) => t.after(fn) });

  const clips = mod.parseAudioRetentionClips({
    "10": { has_audio: true, kept: false },
    "11": { has_audio: true, kept: false },
    "12": { has_audio: true, kept: false },
    "13": { has_audio: false, kept: false },
  });

  assert.deepEqual(clips, {
    10: { has_audio: true, kept: false },
    11: { has_audio: true, kept: false },
    12: { has_audio: true, kept: false },
  });

  // Shared audio_path returns both split-sentence siblings [10, 11]
  const updated = mod.applyAudioKeepUpdate(clips, { subtitle_ids: [10, 11], kept: true });
  assert.equal(updated[10].kept, true);
  assert.equal(updated[11].kept, true);
  assert.equal(updated[12].kept, false);

  // Unkeeping syncs siblings back to false
  const reverted = mod.applyAudioKeepUpdate(updated, { subtitle_ids: [10, 11], kept: false });
  assert.equal(reverted[10].kept, false);
  assert.equal(reverted[11].kept, false);
});

test("D05: ModSubtitleAudioKeepButton renders only when has_audio is true and toggles via onToggle", async (t) => {
  const { mod, renderer } = await bundleWithReactHarness<{
    ModSubtitleAudioKeepButton: React.ComponentType<Record<string, unknown>>;
  }>(BUTTON_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  // Hidden when clip is missing or has_audio is false
  const hidden1 = renderer.mount(
    React.createElement(mod.ModSubtitleAudioKeepButton, {
      subtitleId: 10,
      clip: undefined,
      onToggle: () => {},
    }),
  );
  assert.equal(hidden1.html, "");

  const hidden2 = renderer.rerender(
    React.createElement(mod.ModSubtitleAudioKeepButton, {
      subtitleId: 10,
      clip: { has_audio: false, kept: false },
      onToggle: () => {},
    }),
  );
  assert.equal(hidden2.html, "");

  // Rendered when has_audio is true; clicking calls onToggle(10, true)
  const calls: Array<[number, boolean]> = [];
  const unkept = renderer.rerender(
    React.createElement(mod.ModSubtitleAudioKeepButton, {
      subtitleId: 10,
      clip: { has_audio: true, kept: false },
      retentionDays: 7,
      onToggle: (id: number, next: boolean) => { calls.push([id, next]); },
    }),
  );
  assert.ok(unkept.html.includes("保留"));
  const btn = unkept.elements.find((el) => el.type === "button");
  assert.ok(btn);
  assert.equal(btn.props["aria-pressed"], false);
  (btn.props.onClick as (e: { stopPropagation: () => void }) => void)({ stopPropagation() {} });
  assert.deepEqual(calls, [[10, true]]);

  // Kept state shows "已保留" and aria-pressed="true"
  const kept = renderer.rerender(
    React.createElement(mod.ModSubtitleAudioKeepButton, {
      subtitleId: 10,
      clip: { has_audio: true, kept: true },
      retentionDays: 7,
      onToggle: (id: number, next: boolean) => { calls.push([id, next]); },
    }),
  );
  assert.ok(kept.html.includes("已保留"));
  const keptBtn = kept.elements.find((el) => el.type === "button");
  assert.ok(keptBtn);
  assert.equal(keptBtn.props["aria-pressed"], true);
  (keptBtn.props.onClick as (e: { stopPropagation: () => void }) => void)({ stopPropagation() {} });
  assert.deepEqual(calls, [[10, true], [10, false]]);
});

test("D05: useConversationAudioRetention loads retention map once, calls PUT /audio-keep, and syncs split siblings", async (t) => {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevFetch = globalThis.fetch;
  const requests: Array<{ method: string; url: string; body?: string }> = [];

  Object.assign(globalThis, {
    window: { setTimeout: () => 1, clearTimeout: () => {} },
    fetch: async (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      requests.push({ method, url, body: typeof init?.body === "string" ? init.body : undefined });
      if (method === "GET" && url.endsWith("/api/mod/conversations/conv-audio/audio-retention")) {
        return new Response(JSON.stringify({
          retention_days: 7,
          clips: {
            "21": { has_audio: true, kept: false },
            "22": { has_audio: true, kept: false },
            "23": { has_audio: true, kept: false },
          },
        }), { status: 200, headers: { "Content-Type": "application/json" } });
      }
      if (method === "PUT" && url.endsWith("/api/mod/subtitles/21/audio-keep")) {
        return new Response(JSON.stringify({
          subtitle_ids: [21, 22],
          kept: true,
        }), { status: 200, headers: { "Content-Type": "application/json" } });
      }
      return new Response("{}", { status: 404 });
    },
  });
  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    globalThis.fetch = prevFetch;
  });

  const HOOK_PATH = fileURLToPath(
    new URL("../../src/mod/speakers/useConversationAudioRetention.ts", import.meta.url),
  );
  const { mod, renderer } = await bundleWithReactHarness<{
    useConversationAudioRetention: (
      conversationId: string | null,
      subtitleCount: number,
    ) => {
      clipsBySubtitleId: Record<number, { has_audio: boolean; kept: boolean }>;
      retentionDays: number;
      toggleKeep: (subtitleId: number, nextKept: boolean) => Promise<void>;
    };
  }>(HOOK_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let latestHook!: ReturnType<typeof mod.useConversationAudioRetention>;
  function Probe({ conversationId, count }: { conversationId: string; count: number }) {
    latestHook = mod.useConversationAudioRetention(conversationId, count);
    return React.createElement("div", null, JSON.stringify(latestHook.clipsBySubtitleId));
  }

  renderer.mount(React.createElement(Probe, { conversationId: "conv-audio", count: 3 }));
  await new Promise((r) => setImmediate(r));
  renderer.rerender();

  assert.equal(requests.filter((r) => r.method === "GET").length, 1);
  assert.equal(latestHook.clipsBySubtitleId[21]?.kept, false);
  assert.equal(latestHook.clipsBySubtitleId[22]?.kept, false);

  await latestHook.toggleKeep(21, true);
  renderer.rerender();

  const putReq = requests.find((r) => r.method === "PUT");
  assert.ok(putReq);
  assert.ok(putReq.url.endsWith("/api/mod/subtitles/21/audio-keep"));
  assert.deepEqual(JSON.parse(putReq.body ?? "{}"), { kept: true });
  // Both 21 and split-sentence sibling 22 are now kept, while 23 remains false
  assert.equal(latestHook.clipsBySubtitleId[21]?.kept, true);
  assert.equal(latestHook.clipsBySubtitleId[22]?.kept, true);
  assert.equal(latestHook.clipsBySubtitleId[23]?.kept, false);

  // Error rollback: PUT for 23 returns 404 -> kept rolls back cleanly to false
  await latestHook.toggleKeep(23, true);
  renderer.rerender();
  assert.equal(latestHook.clipsBySubtitleId[23]?.kept, false);
  renderer.unmount();
});

test("D05 P1-1 regression: newly arrived speech subtitle whose WAV lands late gets picked up by bounded retry", async (t) => {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevFetch = globalThis.fetch;

  const timers = new Map<number, { fn: () => void; delay: number }>();
  let nextTimerId = 1;
  let getCount = 0;

  Object.assign(globalThis, {
    window: {
      setTimeout(fn: () => void, delay = 0) {
        const id = nextTimerId++;
        timers.set(id, { fn, delay });
        return id;
      },
      clearTimeout(id: number) {
        timers.delete(id);
      },
    },
    fetch: async (input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.endsWith("/api/mod/conversations/conv-live/audio-retention")) {
        getCount += 1;
        // 1st GET (initial open): only subtitle 21
        // 2nd GET (after subtitle 30 arrives): WAV not flushed yet -> still only subtitle 21
        // 3rd GET (first bounded retry at 350ms): WAV flushed -> subtitle 30 now has_audio: true
        const clips = getCount >= 3
          ? {
              "21": { has_audio: true, kept: false },
              "30": { has_audio: true, kept: false },
            }
          : {
              "21": { has_audio: true, kept: false },
            };
        return new Response(JSON.stringify({ retention_days: 7, clips }), {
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

  const { mod, renderer } = await bundleWithReactHarness<{
    latestAudioCandidateSubtitleId: (subtitles: Array<{ id: number | null; source?: string | null }>) => number | null;
    useConversationAudioRetention: (
      conversationId: string | null,
      subtitleCount: number,
      latestAudioCandidateId?: number | null,
    ) => {
      clipsBySubtitleId: Record<number, { has_audio: boolean; kept: boolean }>;
      retentionDays: number;
      toggleKeep: (subtitleId: number, nextKept: boolean) => Promise<void>;
    };
  }>(HOOK_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  // Verify non-audio sources (including game_ocr) are excluded from candidate detection
  assert.equal(
    mod.latestAudioCandidateSubtitleId([
      { id: 21, source: "speaker" },
      { id: 25, source: "world" },
      { id: 26, source: "chatbox" },
      { id: 27, source: "vrchat_chatbox" },
      { id: 28, source: "game_ocr" },
      { id: null, source: "microphone" },
    ]),
    21,
  );

  const hookBox: { current?: ReturnType<typeof mod.useConversationAudioRetention> } = {};
  const getClip = (id: number) => hookBox.current?.clipsBySubtitleId[id];
  function Probe({
    conversationId,
    count,
    latestAudioId,
  }: {
    conversationId: string;
    count: number;
    latestAudioId: number | null;
  }) {
    hookBox.current = mod.useConversationAudioRetention(conversationId, count, latestAudioId);
    return React.createElement("div", null, Object.keys(hookBox.current.clipsBySubtitleId).join(","));
  }

  // Initial open: 1 immediate GET
  renderer.mount(React.createElement(Probe, { conversationId: "conv-live", count: 1, latestAudioId: 21 }));
  await new Promise((r) => setImmediate(r));
  renderer.rerender();
  assert.equal(getCount, 1);
  assert.equal(getClip(21)?.has_audio, true);
  assert.equal(getClip(30), undefined);

  // New speech subtitle #30 arrives -> debounced fetch fires
  renderer.rerender(React.createElement(Probe, { conversationId: "conv-live", count: 2, latestAudioId: 30 }));
  assert.equal(timers.size, 1, "Expected debounce timer for incremental subtitle");
  const debounceEntry = [...timers.values()][0];
  timers.clear();
  debounceEntry.fn();
  await new Promise((r) => setImmediate(r));
  renderer.rerender();

  // 2nd GET still lacked #30 -> bounded retry timer (350ms) must be scheduled
  assert.equal(getCount, 2);
  assert.equal(getClip(30), undefined);
  assert.equal(timers.size, 1, "Expected bounded retry timer when latest audio clip is missing");
  const retryEntry = [...timers.values()][0];
  assert.equal(retryEntry.delay, 350);
  timers.clear();
  retryEntry.fn();
  await new Promise((r) => setImmediate(r));
  renderer.rerender();

  // 3rd GET returned #30 -> clip is now present and no further retry timers are scheduled
  assert.equal(getCount, 3);
  assert.equal(getClip(30)?.has_audio, true);
  assert.equal(getClip(30)?.kept, false);
  assert.equal(timers.size, 0, "Retry timer must stop once latest clip appears");
  renderer.unmount();
});

test("D05 P2 regression: non-audio subtitle (e.g. game_ocr/world) arriving mid-retry does NOT cancel pending audio retry for speech subtitle", async (t) => {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevFetch = globalThis.fetch;

  const timers = new Map<number, { fn: () => void; delay: number }>();
  let nextTimerId = 1;
  let getCount = 0;

  Object.assign(globalThis, {
    window: {
      setTimeout(fn: () => void, delay = 0) {
        const id = nextTimerId++;
        timers.set(id, { fn, delay });
        return id;
      },
      clearTimeout(id: number) {
        timers.delete(id);
      },
    },
    fetch: async (input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.endsWith("/api/mod/conversations/conv-ocr-interleave/audio-retention")) {
        getCount += 1;
        // 1st GET (initial open): #21
        // 2nd GET (after speech #30): #30 not flushed yet
        // 3rd GET (after game_ocr #31 arrives before retry fires): #30 still not flushed yet -> must STILL schedule retry!
        // 4th GET (retry after #31): #30 now has_audio: true!
        const clips = getCount >= 4
          ? { "21": { has_audio: true, kept: false }, "30": { has_audio: true, kept: false } }
          : { "21": { has_audio: true, kept: false } };
        return new Response(JSON.stringify({ retention_days: 7, clips }), {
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

  const { mod, renderer } = await bundleWithReactHarness<{
    useConversationAudioRetention: (
      conversationId: string | null,
      subtitleCount: number,
      latestAudioCandidateId?: number | null,
    ) => {
      clipsBySubtitleId: Record<number, { has_audio: boolean; kept: boolean }>;
    };
  }>(HOOK_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  const hookBox: { current?: ReturnType<typeof mod.useConversationAudioRetention> } = {};
  function Probe({ count, latestAudioId }: { count: number; latestAudioId: number | null }) {
    hookBox.current = mod.useConversationAudioRetention("conv-ocr-interleave", count, latestAudioId);
    return React.createElement("div", null, Object.keys(hookBox.current.clipsBySubtitleId).join(","));
  }

  // Initial open
  renderer.mount(React.createElement(Probe, { count: 1, latestAudioId: 21 }));
  await new Promise((r) => setImmediate(r));
  renderer.rerender();
  assert.equal(getCount, 1);

  // Speech #30 arrives -> debounced GET runs -> #30 missing -> 350ms retry scheduled
  renderer.rerender(React.createElement(Probe, { count: 2, latestAudioId: 30 }));
  const firstDebounce = [...timers.values()][0];
  timers.clear();
  firstDebounce.fn();
  await new Promise((r) => setImmediate(r));
  renderer.rerender();
  assert.equal(getCount, 2);
  assert.equal(timers.size, 1);

  // Before the 350ms retry fires, a game_ocr subtitle (#31) arrives: count=3, latestAudioId STILL 30!
  renderer.rerender(React.createElement(Probe, { count: 3, latestAudioId: 30 }));
  const secondDebounce = [...timers.values()][0];
  timers.clear();
  secondDebounce.fn();
  await new Promise((r) => setImmediate(r));
  renderer.rerender();

  // 3rd GET still missed #30 -> pending retry for #30 MUST survive and schedule next retry (900ms)!
  assert.equal(getCount, 3);
  assert.equal(timers.size, 1, "Pending audio retry must NOT be dropped by interleaved non-audio subtitle");
  const nextRetry = [...timers.values()][0];
  assert.equal(nextRetry.delay, 900);
  timers.clear();
  nextRetry.fn();
  await new Promise((r) => setImmediate(r));
  renderer.rerender();

  // 4th GET delivers #30 -> resolved and cleared!
  assert.equal(getCount, 4);
  assert.equal(hookBox.current?.clipsBySubtitleId[30]?.has_audio, true);
  assert.equal(timers.size, 0);
  renderer.unmount();
});
