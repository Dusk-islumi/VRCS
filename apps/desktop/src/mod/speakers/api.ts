import type { AsrSettings } from "../../providers/types";
import { rawCoreFetch, request } from "../../core-client/transport";

export interface SceneMember {
  display_name: string;
  user_id?: string | null;
  is_self?: boolean;
}

export interface MicrophoneAsrOverride {
  backend: string;
  active_profile_id: string | null;
  service_settings: AsrSettings["service_settings"];
  managed_qwen: AsrSettings["managed_qwen"];
  local_streaming: NonNullable<AsrSettings["local_streaming"]>;
}

export interface SpeakerSettings {
  enabled: boolean;
  match_threshold: number;
  save_audio_recordings: boolean;
  auto_new_conversation: boolean;
  microphone_asr_engine: string;
  microphone_asr?: MicrophoneAsrOverride | null;
  microphone_asr_apply_error?: string | null;
  auto_generate_summary: boolean;
}

export interface SpeakerProfileSummary {
  id: string;
  display_name: string;
  vrchat_user_id: string | null;
  notes: string;
  color: string;
  sample_count: number;
  has_voiceprint: boolean;
  utterance_count: number;
  world_count: number;
  last_world_name: string | null;
  created_at: string;
  updated_at: string;
  last_seen_at: string;
}

export interface LiveSceneInfo {
  vrcx_state: string;
  world_name: string | null;
  members: SceneMember[];
}

export interface SpeakersListResponse {
  profiles: SpeakerProfileSummary[];
  settings: SpeakerSettings;
  model_id: string;
  model_installed: boolean;
  scene: LiveSceneInfo;
}

export interface SpeakerWorldStat {
  world_name: string;
  utterance_count: number;
  last_seen_at: string;
}

export interface SpeakerCoPresentStat {
  display_name: string;
  user_id: string | null;
  count: number;
}

export interface TimelineTranslation {
  text: string;
  source_language: string | null;
  target_language: string;
  provider: string;
  model: string | null;
  created_at: string;
}

export interface SpeakerTimelineItem {
  subtitle_id: number;
  conversation_id: string;
  conversation_title: string | null;
  text: string;
  language: string | null;
  source: string;
  created_at: string;
  speaker_profile_id: string | null;
  speaker_name: string | null;
  speaker_color: string | null;
  world_name: string | null;
  room_members: SceneMember[];
  has_audio: boolean;
  audio_kept: boolean;
  translations: TimelineTranslation[];
}

export interface SpeakerTimelineResponse {
  profile: SpeakerProfileSummary;
  worlds: SpeakerWorldStat[];
  co_present: SpeakerCoPresentStat[];
  items: SpeakerTimelineItem[];
  has_more: boolean;
  next_before_id: number | null;
}

export interface WorldSummary {
  world_name: string;
  utterance_count: number;
  speaker_count: number;
  speakers: string[];
  last_seen_at: string;
}

export interface WorldTimelineResponse {
  world_name: string;
  items: SpeakerTimelineItem[];
  has_more: boolean;
  next_before_id: number | null;
}

export interface ConversationAudioSpeaker {
  key: string;
  profile_id: string | null;
  display_name: string;
  color: string;
  is_self: boolean;
  clip_count: number;
  utterance_count: number;
  has_voiceprint: boolean;
  sample_count: number;
}

export interface ConversationAudioSummary {
  conversation_id: string;
  conversation_title: string;
  total_clips: number;
  speakers: ConversationAudioSpeaker[];
}

export interface AssignSubtitleResponse {
  assigned: boolean;
  speaker?: { id: string; index: number; display_name?: string | null; user_id?: string | null } | null;
  profile_id?: string | null;
  vrchat_user_id?: string | null;
  voiceprint_synced?: boolean;
  sample_count?: number | null;
  updated_subtitle_ids?: number[];
}

export interface ReassignConversationSpeakerResponse {
  updated_count: number;
  profile_id: string;
  speaker?: { id: string; index: number; display_name?: string | null; user_id?: string | null } | null;
  voiceprint_synced: boolean;
  sample_count: number | null;
}

export interface ConsolidateSpeakersReport {
  merged_count: number;
  removed_empty_count: number;
  remaining_count: number;
  threshold_used: number;
}

function filenameFromDisposition(header: string | null, fallback: string): string {
  if (header) {
    const match = /filename="([^"]+)"/i.exec(header);
    if (match?.[1]) return match[1];
  }
  return fallback;
}

async function downloadWavResponse(resp: Response, fallbackFilename: string): Promise<string> {
  if (!resp.ok) {
    let detail = `Audio export failed (${resp.status})`;
    try {
      const payload = (await resp.json()) as { detail?: string; message?: string; error?: { message?: string } };
      detail = payload.error?.message || payload.detail || payload.message || detail;
    } catch {
      // ignore body parse failure
    }
    throw new Error(detail);
  }
  const filename = filenameFromDisposition(resp.headers.get("Content-Disposition"), fallbackFilename);
  const blob = await resp.blob();
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
  return filename;
}

export const speakersApi = {
  list: (query?: string) => {
    const params = new URLSearchParams();
    if (query?.trim()) params.set("q", query.trim());
    const qs = params.toString();
    return request<SpeakersListResponse>(`/api/speakers${qs ? `?${qs}` : ""}`);
  },
  getSettings: () => request<SpeakerSettings>("/api/speakers/settings"),
  updateSettings: (settings: SpeakerSettings) =>
    request<SpeakerSettings>("/api/speakers/settings", {
      method: "PUT",
      body: JSON.stringify(settings),
    }),
  create: (payload: { display_name: string; vrchat_user_id?: string; notes?: string; color?: string }) =>
    request<SpeakerProfileSummary>("/api/speakers", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  update: (id: string, patch: { display_name?: string; vrchat_user_id?: string; notes?: string; color?: string }) =>
    request<SpeakerProfileSummary>(`/api/speakers/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  remove: (id: string) =>
    request<{ deleted: boolean }>(`/api/speakers/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  merge: (source_id: string, target_id: string) =>
    request<SpeakerProfileSummary>("/api/speakers/merge", {
      method: "POST",
      body: JSON.stringify({ source_id, target_id }),
    }),
  consolidate: (threshold?: number) =>
    request<ConsolidateSpeakersReport>("/api/speakers/consolidate", {
      method: "POST",
      body: JSON.stringify(threshold !== undefined ? { threshold } : {}),
    }),
  timeline: (
    id: string,
    options?: { world?: string; q?: string; limit?: number; before_id?: number },
  ) => {
    const params = new URLSearchParams();
    if (options?.world) params.set("world", options.world);
    if (options?.q?.trim()) params.set("q", options.q.trim());
    if (options?.limit) params.set("limit", String(options.limit));
    if (options?.before_id) params.set("before_id", String(options.before_id));
    const qs = params.toString();
    return request<SpeakerTimelineResponse>(
      `/api/speakers/${encodeURIComponent(id)}/timeline${qs ? `?${qs}` : ""}`,
    );
  },
  assignSubtitle: (
    subtitleId: number,
    target:
      | string
      | null
      | {
          profile_id?: string | null;
          vrchat_user_id?: string;
          display_name?: string;
          sync_similar?: boolean;
        },
  ) => {
    const body = typeof target === "string" || target === null
      ? { profile_id: target }
      : target;
    return request<AssignSubtitleResponse>(
      `/api/speakers/subtitles/${subtitleId}/assign`,
      {
        method: "POST",
        body: JSON.stringify(body),
      },
    );
  },
  conversationAudioSummary: (conversationId: string) =>
    request<ConversationAudioSummary>(
      `/api/speakers/conversations/${encodeURIComponent(conversationId)}/audio/summary`,
    ),
  reassignConversationSpeaker: (
    conversationId: string,
    payload: {
      from_key: string;
      to_profile_id?: string;
      vrchat_user_id?: string;
      display_name?: string;
    },
  ) =>
    request<ReassignConversationSpeakerResponse>(
      `/api/speakers/conversations/${encodeURIComponent(conversationId)}/reassign`,
      {
        method: "POST",
        body: JSON.stringify(payload),
      },
    ),
  downloadConversationAudio: async (
    conversationId: string,
    options?: { speakerIds?: string[]; gapMs?: number; filename?: string },
  ): Promise<string> => {
    const params = new URLSearchParams();
    if (options?.speakerIds && options.speakerIds.length > 0) {
      params.set("speaker_ids", options.speakerIds.join(","));
    }
    if (options?.gapMs !== undefined) {
      params.set("gap_ms", String(options.gapMs));
    }
    const qs = params.toString();
    const resp = await rawCoreFetch(
      `/api/speakers/conversations/${encodeURIComponent(conversationId)}/audio/export${qs ? `?${qs}` : ""}`,
      { headers: { Accept: "audio/wav" } },
    );
    return downloadWavResponse(resp, options?.filename ?? "conversation.wav");
  },
  downloadSpeakerAudio: async (
    profileId: string,
    options?: { world?: string; gapMs?: number; filename?: string },
  ): Promise<string> => {
    const params = new URLSearchParams();
    if (options?.world) params.set("world", options.world);
    if (options?.gapMs !== undefined) params.set("gap_ms", String(options.gapMs));
    const qs = params.toString();
    const resp = await rawCoreFetch(
      `/api/speakers/${encodeURIComponent(profileId)}/audio/export${qs ? `?${qs}` : ""}`,
      { headers: { Accept: "audio/wav" } },
    );
    return downloadWavResponse(resp, options?.filename ?? "speaker_voice.wav");
  },
  listWorlds: (query?: string) => {
    const params = new URLSearchParams();
    if (query?.trim()) params.set("q", query.trim());
    const qs = params.toString();
    return request<{ worlds: WorldSummary[] }>(`/api/speakers/worlds${qs ? `?${qs}` : ""}`);
  },
  worldTimeline: (
    world: string,
    options?: { q?: string; limit?: number; before_id?: number },
  ) => {
    const params = new URLSearchParams({ world });
    if (options?.q?.trim()) params.set("q", options.q.trim());
    if (options?.limit) params.set("limit", String(options.limit));
    if (options?.before_id) params.set("before_id", String(options.before_id));
    return request<WorldTimelineResponse>(`/api/speakers/worlds/timeline?${params.toString()}`);
  },
  fetchAudioUrl: async (subtitleId: number): Promise<string> => {
    const resp = await rawCoreFetch(`/api/speakers/subtitles/${subtitleId}/audio`, {
      headers: { Accept: "audio/wav" },
    });
    if (!resp.ok) {
      throw new Error(`Audio load failed (${resp.status})`);
    }
    const blob = await resp.blob();
    return URL.createObjectURL(blob);
  },
};
