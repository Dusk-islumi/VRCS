import assert from "node:assert/strict";
import test from "node:test";

import {
  MOD_LOCAL_MODELS_TABS,
  resolveLocalRuntimeSummary,
} from "../../src/mod/settings/local-models-layout.ts";

function makeRuntime(overrides: {
  available?: boolean;
  status?: "not_downloaded" | "downloading" | "verifying" | "installed" | "error" | "unsupported";
  progress?: number;
  update_available?: boolean;
  error?: string | null;
}) {
  return {
    available: overrides.available ?? true,
    installation: {
      version: "b5000",
      installed_version: overrides.available ? "b5000" : null,
      update_available: overrides.update_available ?? false,
      status: overrides.status ?? "installed",
      downloaded_bytes: 0,
      total_bytes: 100,
      progress: overrides.progress ?? 0,
      error: overrides.error ?? null,
    },
  };
}

test("Local Models page exposes the 4 horizontal category tabs in expected order", () => {
  assert.deepEqual(MOD_LOCAL_MODELS_TABS, ["speech", "translation", "custom", "other"]);
});

test("Local inference environment collapses by default when llama.cpp is installed and up to date", () => {
  assert.deepEqual(resolveLocalRuntimeSummary(null), {
    kind: "checking",
    needsAttention: false,
  });
  assert.deepEqual(resolveLocalRuntimeSummary(makeRuntime({ available: true, status: "installed" })), {
    kind: "installed",
    needsAttention: false,
  });
  assert.deepEqual(resolveLocalRuntimeSummary(makeRuntime({ available: false, status: "unsupported" })), {
    kind: "unsupported",
    needsAttention: false,
  });
});

test("Local inference environment requests auto-expand when llama.cpp is missing, updating, downloading, or errored", () => {
  assert.deepEqual(resolveLocalRuntimeSummary(makeRuntime({ available: false, status: "not_downloaded" })), {
    kind: "missing",
    needsAttention: true,
  });
  assert.deepEqual(resolveLocalRuntimeSummary(makeRuntime({ available: true, status: "installed", update_available: true })), {
    kind: "updateAvailable",
    needsAttention: true,
  });
  assert.deepEqual(resolveLocalRuntimeSummary(makeRuntime({ available: false, status: "downloading", progress: 0.426 })), {
    kind: "installing",
    needsAttention: true,
    progressPercent: 43,
  });
  assert.deepEqual(resolveLocalRuntimeSummary(makeRuntime({ available: false, status: "error", error: "network" })), {
    kind: "error",
    needsAttention: true,
  });
});
