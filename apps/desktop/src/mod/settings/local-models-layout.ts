//! Pure TypeScript helpers for the reorganized Local Models page:
//! collapsible Local Inference Environment summary + 4 horizontal category tabs.

import type { QwenRuntimeStatus } from "../../providers/types";

export type ModLocalModelsTab = "speech" | "translation" | "custom" | "other";

export const MOD_LOCAL_MODELS_TABS: readonly ModLocalModelsTab[] = [
  "speech",
  "translation",
  "custom",
  "other",
];

export type LocalRuntimeSummaryKind =
  | "checking"
  | "unsupported"
  | "installing"
  | "updateAvailable"
  | "error"
  | "missing"
  | "installed";

export interface LocalEnvironmentRuntimeSummary {
  kind: LocalRuntimeSummaryKind;
  needsAttention: boolean;
  progressPercent?: number;
}

export function resolveLocalRuntimeSummary(
  runtime: Pick<QwenRuntimeStatus, "available" | "installation"> | null | undefined,
): LocalEnvironmentRuntimeSummary {
  const installation = runtime?.installation;
  if (!runtime || !installation) {
    return { kind: "checking", needsAttention: false };
  }
  if (installation.status === "unsupported") {
    return { kind: "unsupported", needsAttention: false };
  }
  if (installation.status === "downloading" || installation.status === "verifying") {
    return {
      kind: "installing",
      needsAttention: true,
      progressPercent: Math.round(Math.max(0, Math.min(1, installation.progress)) * 100),
    };
  }
  if (installation.status === "error" || Boolean(installation.error)) {
    return { kind: "error", needsAttention: true };
  }
  if (installation.update_available) {
    return { kind: "updateAvailable", needsAttention: true };
  }
  if (!runtime.available) {
    return { kind: "missing", needsAttention: true };
  }
  return { kind: "installed", needsAttention: false };
}
