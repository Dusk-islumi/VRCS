import type { TranscriptionStartBehavior } from "../../capture/transcription-start";
import type { ConversationCatalog } from "../../conversations/conversations";
import { request } from "../../core-client/transport";

export type ModSummaryStatus = "idle" | "pending" | "running" | "ready" | "failed";

export interface ModConversationMetaItem {
  vrchat_world_name: string | null;
  vrchat_room_type: string | null;
  summary_text: string | null;
  summary_status: ModSummaryStatus;
  summary_error: string | null;
  summary_updated_at: string | null;
  speakers: string[];
}

export interface ModConversationsMetaResponse {
  items: Record<string, ModConversationMetaItem>;
  summary_configured: boolean;
  auto_generate_summary: boolean;
  auto_new_conversation: boolean;
}

export interface ModConversationSummaryResponse {
  conversation_id: string;
  summary_text: string | null;
  summary_status: ModSummaryStatus;
  summary_error: string | null;
  summary_updated_at: string | null;
  configured: boolean;
  auto_generate_summary: boolean;
}

export interface ModAudioRetentionClip {
  has_audio: boolean;
  kept: boolean;
}

export interface ModAudioRetentionResponse {
  retention_days: number;
  clips: Record<string, ModAudioRetentionClip>;
}

export interface ModAudioKeepUpdate {
  subtitle_ids: number[];
  kept: boolean;
}

export type PrepareCaptureStartResponse =
  | { action: "delegate_upstream" }
  | {
      action: "continue" | "stamped" | "rotated";
      catalog: ConversationCatalog;
    };

export const modConversationsApi = {
  meta: () => request<ModConversationsMetaResponse>("/api/mod/conversations/meta"),

  getSummary: (conversationId: string) =>
    request<ModConversationSummaryResponse>(
      `/api/mod/conversations/${encodeURIComponent(conversationId)}/summary`,
    ),

  generateSummary: (conversationId: string) =>
    request<ModConversationSummaryResponse>(
      `/api/mod/conversations/${encodeURIComponent(conversationId)}/summary/generate`,
      { method: "POST" },
    ),

  audioRetention: (conversationId: string) =>
    request<ModAudioRetentionResponse>(
      `/api/mod/conversations/${encodeURIComponent(conversationId)}/audio-retention`,
    ),

  setSubtitleAudioKeep: (subtitleId: number, kept: boolean) =>
    request<ModAudioKeepUpdate>(`/api/mod/subtitles/${subtitleId}/audio-keep`, {
      method: "PUT",
      body: JSON.stringify({ kept }),
    }),

  prepareCaptureStart: (fallbackBehavior?: TranscriptionStartBehavior) =>
    request<PrepareCaptureStartResponse>("/api/mod/conversations/prepare-capture-start", {
      method: "POST",
      body: JSON.stringify(
        fallbackBehavior ? { fallback_behavior: fallbackBehavior } : {},
      ),
    }),
};
