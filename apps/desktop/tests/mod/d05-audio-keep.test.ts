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
