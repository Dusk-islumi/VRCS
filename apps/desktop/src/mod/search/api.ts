import { request } from "../../core-client/transport";
import type { SubtitleSearchPage } from "../../subtitles/types";

export interface ModSubtitleSearchOptions {
  limit?: number;
  offset?: number;
  speakerProfileId?: string | null;
  speakerName?: string | null;
  source?: "microphone" | "speaker" | "game_ocr" | "vrchat_chatbox" | null;
  worldName?: string | null;
  signal?: AbortSignal;
}

export const modSearchApi = {
  search: (
    query: string,
    {
      limit = 50,
      offset = 0,
      speakerProfileId,
      speakerName,
      source,
      worldName,
      signal,
    }: ModSubtitleSearchOptions = {},
  ) => {
    const params = new URLSearchParams({
      limit: String(limit),
      offset: String(offset),
    });
    if (query.trim()) params.set("q", query);
    if (speakerProfileId?.trim()) params.set("speaker_profile_id", speakerProfileId.trim());
    if (speakerName?.trim()) params.set("speaker_name", speakerName.trim());
    if (source) params.set("source", source);
    if (worldName?.trim()) params.set("world_name", worldName.trim());
    return request<SubtitleSearchPage>(`/api/subtitles/search?${params}`, { signal });
  },
};
