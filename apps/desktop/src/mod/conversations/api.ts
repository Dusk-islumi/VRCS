import type { TranscriptionStartBehavior } from "../../capture/transcription-start";
import type { ConversationCatalog } from "../../conversations/conversations";
import { request } from "../../core-client/transport";

export type ModSummaryStatus = "idle" | "pending" | "running" | "ready" | "failed";
export type ModSegmentsStatus = "idle" | "pending" | "running" | "ready" | "failed";
export type TitleDisplayMode = "none" | "world" | "ai";
export type WorldTitlePartKey = "world" | "room_type" | "region" | "room_number";
export type TimelineMode = "world" | "ai";
export type LocalDraftEngine = "auto" | "opus_mt" | "nllb";

export interface ModConversationWorldItem {
  world_name: string;
  room_type: string | null;
  region: string | null;
  room_number: string | null;
  display_label: string;
  first_seen_at: string;
  last_seen_at: string;
  subtitle_count: number;
}

export interface ModConversationMetaItem {
  vrchat_world_name: string | null;
  vrchat_room_type: string | null;
  pinned_at?: string | null;
  summary_text: string | null;
  summary_status: ModSummaryStatus;
  summary_error: string | null;
  summary_updated_at: string | null;
  worlds?: ModConversationWorldItem[];
  speakers: string[];
}

export interface ModConversationsMetaResponse {
  items: Record<string, ModConversationMetaItem>;
  summary_configured: boolean;
  segments_configured?: boolean;
  auto_generate_summary: boolean;
  auto_new_conversation: boolean;
  title_display_mode?: TitleDisplayMode;
}

export interface ModConversationSettings {
  title_display_mode: TitleDisplayMode;
  world_title_parts: WorldTitlePartKey[];
  retain_pinned_audio: boolean;
  summary_prompt: string;
  summary_max_chars: number;
  timeline_mode: TimelineMode;
  timeline_fallback_ai: boolean;
  auto_generate_segments: boolean;
  segments_prompt: string;
  segments_profile_id: string | null;
  segments_model: string;
  local_draft_engine: LocalDraftEngine;
}

export interface ModConversationSegment {
  title: string;
  subtitle_id: number | null;
  started_at: string | null;
}

export interface ModConversationTimelineResponse {
  conversation_id: string;
  worlds: ModConversationWorldItem[];
  segments: ModConversationSegment[];
  segments_status: ModSegmentsStatus;
  segments_error: string | null;
  segments_updated_at: string | null;
  configured: boolean;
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

  getSettings: () =>
    request<ModConversationSettings>("/api/mod/conversations/settings"),

  updateSettings: (settings: ModConversationSettings) =>
    request<ModConversationSettings>("/api/mod/conversations/settings", {
      method: "PUT",
      body: JSON.stringify(settings),
    }),

  createManualConversation: () =>
    request<ConversationCatalog>("/api/mod/conversations/new", {
      method: "POST",
      body: "{}",
    }),

  setPinned: (conversationId: string, pinned: boolean) =>
    request<{ conversation_id: string; pinned: boolean }>(
      `/api/mod/conversations/${encodeURIComponent(conversationId)}/pin`,
      {
        method: "PUT",
        body: JSON.stringify({ pinned }),
      },
    ),

  timeline: (conversationId: string) =>
    request<ModConversationTimelineResponse>(
      `/api/mod/conversations/${encodeURIComponent(conversationId)}/timeline`,
    ),

  generateSegments: (conversationId: string, force = true) =>
    request<{ status: string }>(
      `/api/mod/conversations/${encodeURIComponent(conversationId)}/segments/generate`,
      {
        method: "POST",
        body: JSON.stringify({ force }),
      },
    ),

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
