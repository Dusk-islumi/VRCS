import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import * as React from "react";

import type { ModConversationSummaryResponse } from "../../src/mod/conversations/api.ts";
import { bundleWithReactHarness } from "../fixtures/mod-react-harness.ts";

const SUMMARY_CARD_PATH = fileURLToPath(
  new URL("../../src/mod/conversations/ModConversationSummaryCard.tsx", import.meta.url),
);

function installSummaryFetchEnv(
  t: test.TestContext,
  handler: (url: string, init?: RequestInit) => Promise<Response>,
) {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevFetch = globalThis.fetch;

  Object.assign(globalThis, {
    window: {
      setTimeout: () => 1,
      clearTimeout: () => {},
    },
    fetch: (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      return handler(url, init);
    },
  });

  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    globalThis.fetch = prevFetch;
  });
}

test("D09 summary card maps backend error codes accurately", async (t) => {
  const { mod } = await bundleWithReactHarness<{
    summaryErrorMessageKey: (code: string | null | undefined) => string;
  }>(SUMMARY_CARD_PATH, { onCleanup: (fn) => t.after(fn) });

  assert.equal(mod.summaryErrorMessageKey("mod.summary_empty"), "modConversations.summary.errors.empty");
  assert.equal(mod.summaryErrorMessageKey("mod.summary_not_configured"), "modConversations.summary.errors.notConfigured");
  assert.equal(mod.summaryErrorMessageKey("mod.summary_busy"), "modConversations.summary.errors.busy");
  assert.equal(mod.summaryErrorMessageKey("mod.summary_interrupted"), "modConversations.summary.errors.interrupted");
  assert.equal(mod.summaryErrorMessageKey("mod.summary_timeout"), "modConversations.summary.errors.timeout");
  assert.equal(mod.summaryErrorMessageKey("mod.summary_service_failed"), "modConversations.summary.errors.serviceFailed");
  assert.equal(mod.summaryErrorMessageKey("mod.summary_invalid_output"), "modConversations.summary.errors.invalidOutput");
  assert.equal(mod.summaryErrorMessageKey("unknown"), "modConversations.summary.errors.failed");
});

test("D09 summary card renders ready/pending/failed/unconfigured states, supports collapse/expand, and POSTs regenerate", async (t) => {
  const requests: Array<{ method: string; url: string }> = [];
  let currentResponse: ModConversationSummaryResponse = {
    conversation_id: "conv-1",
    summary_text: "Alice 和 Bob 约定下周继续探险。",
    summary_status: "ready",
    summary_error: null,
    summary_updated_at: "2026-12-03T12:00:00Z",
    configured: true,
    auto_generate_summary: true,
  };

  installSummaryFetchEnv(t, async (url, init) => {
    const method = init?.method ?? "GET";
    requests.push({ method, url });
    if (method === "POST" && url.endsWith("/api/mod/conversations/conv-1/summary/generate")) {
      currentResponse = {
        ...currentResponse,
        summary_status: "pending",
      };
      return new Response(JSON.stringify(currentResponse), {
        status: 202,
        headers: { "Content-Type": "application/json" },
      });
    }
    return new Response(JSON.stringify(currentResponse), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConversationSummaryCard: React.ComponentType<Record<string, unknown>>;
  }>(SUMMARY_CARD_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  let openedSettings = 0;
  renderer.mount(
    React.createElement(mod.ModConversationSummaryCard, {
      conversationId: "conv-1",
      subtitleCount: 6,
      onOpenTitleSettings: () => { openedSettings += 1; },
      initialSummary: currentResponse,
    }),
  );
  await new Promise((r) => setImmediate(r));
  const readyView = renderer.rerender();

  // Ready state shows summary text and "重新生成"
  assert.ok(readyView.html.includes("Alice 和 Bob 约定下周继续探险。"));
  assert.ok(readyView.html.includes("重新生成"));

  // Collapse toggle hides body and updates aria-expanded
  const toggleBtn = readyView.elements.find(
    (el) => el.type === "button" && el.props.className === "mod-summary-toggle",
  );
  assert.ok(toggleBtn);
  assert.equal(toggleBtn.props["aria-expanded"], true);
  (toggleBtn.props.onClick as () => void)();
  const collapsedView = renderer.rerender();
  assert.ok(!collapsedView.html.includes("Alice 和 Bob 约定下周继续探险。"));

  // Click "重新生成" expands and POSTs /summary/generate
  const regenBtn = collapsedView.elements.find(
    (el) => el.type === "button" && el.props.className === "mod-summary-action-btn",
  );
  assert.ok(regenBtn);
  (regenBtn.props.onClick as () => void)();
  await new Promise((r) => setImmediate(r));
  const pendingView = renderer.rerender();
  assert.ok(
    requests.some((r) => r.method === "POST" && r.url.endsWith("/api/mod/conversations/conv-1/summary/generate")),
    "Expected POST /api/mod/conversations/conv-1/summary/generate",
  );
  assert.ok(pendingView.html.includes("生成中…"));
  assert.ok(pendingView.html.includes('data-summary-status="pending"'));

  // Failed state renders localized error
  currentResponse = {
    conversation_id: "conv-2",
    summary_text: null,
    summary_status: "failed",
    summary_error: "mod.summary_interrupted",
    summary_updated_at: "2026-12-03T12:01:00Z",
    configured: true,
    auto_generate_summary: true,
  };
  renderer.rerender(
    React.createElement(mod.ModConversationSummaryCard, {
      conversationId: "conv-2",
      subtitleCount: 4,
      onOpenTitleSettings: () => { openedSettings += 1; },
    }),
  );
  await new Promise((r) => setImmediate(r));
  const failedView = renderer.rerender();
  assert.ok(failedView.html.includes("上次概览总结生成被中断"));

  // Unconfigured state shows shortcut button that invokes onOpenTitleSettings
  currentResponse = {
    conversation_id: "conv-3",
    summary_text: null,
    summary_status: "idle",
    summary_error: null,
    summary_updated_at: null,
    configured: false,
    auto_generate_summary: true,
  };
  renderer.rerender(
    React.createElement(mod.ModConversationSummaryCard, {
      conversationId: "conv-3",
      subtitleCount: 4,
      onOpenTitleSettings: () => { openedSettings += 1; },
    }),
  );
  await new Promise((r) => setImmediate(r));
  const unconfiguredView = renderer.rerender();
  assert.ok(unconfiguredView.html.includes("尚未配置文本生成模型"));
  const actionButtons = unconfiguredView.elements.filter(
    (el) => el.type === "button" && el.props.className === "mod-summary-action-btn",
  );
  assert.equal(actionButtons.length, 2);
  (actionButtons[0].props.onClick as () => void)();
  assert.equal(openedSettings, 1);
  assert.equal(actionButtons[1].props.disabled, true);
  renderer.unmount();
});

test("D09 P2-6 regression: switching conversationId during pending polling cancels old poll and ignores late stale response", async (t) => {
  const prevWindow = (globalThis as Record<string, unknown>).window;
  const prevFetch = globalThis.fetch;

  const timers = new Map<number, { fn: () => void; delay: number }>();
  let nextTimerId = 1;
  const latePollBox: { resolve: ((resp: Response) => void) | null } = { resolve: null };
  let oldPollCalls = 0;

  const pendingPollTimers = () => [...timers.values()].filter((t) => t.delay === 1800);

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
    fetch: (input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.endsWith("/api/mod/conversations/conv-old/summary")) {
        oldPollCalls += 1;
        if (oldPollCalls === 1) {
          return Promise.resolve(new Response(JSON.stringify({
            conversation_id: "conv-old",
            summary_text: null,
            summary_status: "pending",
            summary_error: null,
            summary_updated_at: null,
            configured: true,
            auto_generate_summary: true,
          }), { status: 200, headers: { "Content-Type": "application/json" } }));
        }
        // 2nd poll for conv-old hangs until after conversation switch
        return new Promise<Response>((resolve) => {
          latePollBox.resolve = resolve;
        });
      }
      if (url.endsWith("/api/mod/conversations/conv-new/summary")) {
        return Promise.resolve(new Response(JSON.stringify({
          conversation_id: "conv-new",
          summary_text: "新会话概览总结：一切正常。",
          summary_status: "ready",
          summary_error: null,
          summary_updated_at: "2026-12-03T12:10:00Z",
          configured: true,
          auto_generate_summary: true,
        }), { status: 200, headers: { "Content-Type": "application/json" } }));
      }
      return Promise.resolve(new Response("{}", { status: 404 }));
    },
  });
  t.after(() => {
    if (prevWindow === undefined) Reflect.deleteProperty(globalThis, "window");
    else Object.assign(globalThis, { window: prevWindow });
    globalThis.fetch = prevFetch;
  });

  const { mod, renderer } = await bundleWithReactHarness<{
    ModConversationSummaryCard: React.ComponentType<Record<string, unknown>>;
  }>(SUMMARY_CARD_PATH, { locale: "zh-CN", onCleanup: (fn) => t.after(fn) });

  // Mount on conv-old -> receives pending -> schedules poll timer
  renderer.mount(
    React.createElement(mod.ModConversationSummaryCard, {
      conversationId: "conv-old",
      subtitleCount: 5,
      onOpenTitleSettings: () => {},
    }),
  );
  await new Promise((r) => setImmediate(r));
  const pendingView = renderer.rerender();
  assert.ok(pendingView.html.includes('data-summary-status="pending"'));
  assert.equal(pendingPollTimers().length, 1, "Expected poll timer for pending conv-old");

  // Trigger the poll so a conv-old request is now in flight
  const pollTick = pendingPollTimers()[0].fn;
  timers.clear();
  pollTick();
  assert.ok(latePollBox.resolve, "Expected in-flight conv-old poll request");

  // Switch to conv-new while conv-old poll is still in flight
  renderer.rerender(
    React.createElement(mod.ModConversationSummaryCard, {
      conversationId: "conv-new",
      subtitleCount: 8,
      onOpenTitleSettings: () => {},
    }),
  );
  await new Promise((r) => setImmediate(r));
  const newView = renderer.rerender();
  assert.ok(newView.html.includes("新会话概览总结：一切正常。"));
  assert.equal(pendingPollTimers().length, 0, "Expected zero pending poll timers after switching to ready conv-new");

  // Now resolve the stale conv-old poll response late -> MUST NOT overwrite conv-new
  latePollBox.resolve(
    new Response(JSON.stringify({
      conversation_id: "conv-old",
      summary_text: "迟到的旧会话总结（不应显示）",
      summary_status: "ready",
      summary_error: null,
      summary_updated_at: "2026-12-03T12:11:00Z",
      configured: true,
      auto_generate_summary: true,
    }), { status: 200, headers: { "Content-Type": "application/json" } }),
  );
  await new Promise((r) => setImmediate(r));
  const afterStale = renderer.rerender();
  assert.ok(afterStale.html.includes("新会话概览总结：一切正常。"));
  assert.ok(!afterStale.html.includes("迟到的旧会话总结"));
  renderer.unmount();
});
