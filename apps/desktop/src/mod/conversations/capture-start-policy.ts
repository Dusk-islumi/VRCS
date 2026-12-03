import type { TranscriptionStartBehavior } from "../../capture/transcription-start";
import type { ConversationCatalog } from "../../conversations/conversations";
import {
  modConversationsApi,
  type PrepareCaptureStartResponse,
} from "./api";

export type CatalogSelectionMode = "active" | "preserve";

export interface CaptureStartConversationDecision {
  action: "delegate_upstream" | "continue" | "stamped" | "rotated";
  shouldCreateUpstreamConversation: boolean;
}

export async function resolveCaptureStartConversation({
  fallbackBehavior,
  clearLookup,
  onCatalogUpdated,
  prepare = modConversationsApi.prepareCaptureStart,
}: {
  fallbackBehavior: TranscriptionStartBehavior;
  clearLookup?: () => void;
  onCatalogUpdated?: (
    catalog: ConversationCatalog,
    selectionMode: CatalogSelectionMode,
  ) => Promise<void> | void;
  prepare?: (
    fallbackBehavior?: TranscriptionStartBehavior,
  ) => Promise<PrepareCaptureStartResponse>;
}): Promise<CaptureStartConversationDecision> {
  try {
    const response = await prepare(fallbackBehavior);
    if (response.action === "delegate_upstream") {
      return {
        action: "delegate_upstream",
        shouldCreateUpstreamConversation: fallbackBehavior === "new_conversation",
      };
    }

    if (response.catalog && onCatalogUpdated) {
      const selectionMode: CatalogSelectionMode =
        response.action === "rotated" ? "active" : "preserve";
      await onCatalogUpdated(response.catalog, selectionMode);
    }

    if (response.action === "rotated") {
      clearLookup?.();
    }

    return {
      action: response.action,
      shouldCreateUpstreamConversation: false,
    };
  } catch {
    return {
      action: "delegate_upstream",
      shouldCreateUpstreamConversation: fallbackBehavior === "new_conversation",
    };
  }
}

export function createCaptureStartPolicy() {
  let pendingCreateUpstream: boolean | null = null;
  return {
    reset() {
      pendingCreateUpstream = null;
    },
    async prepare(
      options: Parameters<typeof resolveCaptureStartConversation>[0],
    ): Promise<boolean> {
      pendingCreateUpstream = null;
      const decision = await resolveCaptureStartConversation(options);
      pendingCreateUpstream = decision.shouldCreateUpstreamConversation;
      return true;
    },
    consumeShouldCreateUpstream(fallbackBehavior: TranscriptionStartBehavior): boolean {
      const decision = pendingCreateUpstream;
      pendingCreateUpstream = null;
      return decision ?? (fallbackBehavior === "new_conversation");
    },
    async runBeforeStart(options: {
      needsPlayerAudioStart: boolean;
      preparePlayerAudioStart: () => Promise<boolean>;
      fallbackBehavior: TranscriptionStartBehavior;
      clearLookup?: () => void;
      onCatalogUpdated?: (
        catalog: ConversationCatalog,
        selectionMode: CatalogSelectionMode,
      ) => Promise<void> | void;
    }): Promise<boolean> {
      pendingCreateUpstream = null;
      if (options.needsPlayerAudioStart && !(await options.preparePlayerAudioStart())) {
        return false;
      }
      return this.prepare({
        fallbackBehavior: options.fallbackBehavior,
        clearLookup: options.clearLookup,
        onCatalogUpdated: options.onCatalogUpdated,
      });
    },
  };
}
