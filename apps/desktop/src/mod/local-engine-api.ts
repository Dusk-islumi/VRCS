import { request } from "../core-client/transport";

export interface LocalEngineModel {
  id: string;
  name: string;
  family: "sherpa" | "moonshine" | "opus_mt" | "nllb_ct2" | "speaker_id";
  kind: "asr" | "translation" | "speaker";
  languages: string[];
  default_language: string;
  manual_language_required: boolean;
  folder_name: string;
  approx_bytes: number;
  description: string;
  status: "not_downloaded" | "downloading" | "verifying" | "installed" | "error";
  progress: number;
  downloaded_bytes: number;
  total_bytes: number;
  error: string | null;
  installed_path: string | null;
}

export interface LocalEngineStatus {
  available: boolean;
  running: boolean;
  models_dir: string;
  opus_mt_installed: boolean;
  nllb_200_installed?: boolean;
  speaker_id_installed?: boolean;
  engines?: string[];
  error?: string;
}

export interface AsrContextPreviewResponse {
  capability: "unsupported" | "live_phrases" | "prompt_text";
  context_max_chars: number | null;
  effective_text: string;
  live_phrases: string[];
  live_phrases_count: number;
  glossary_enabled: boolean;
}

export const localEngineApi = {
  status: () => request<LocalEngineStatus>("/api/local-engine/status"),
  models: () => request<{ models: LocalEngineModel[] }>("/api/local-engine/models"),
  download: (id: string, language?: string) =>
    request<{ status: string; model_id: string }>(
      `/api/local-engine/models/${encodeURIComponent(id)}/download`,
      {
        method: "POST",
        body: JSON.stringify(language ? { language } : {}),
      },
    ),
  remove: (id: string) =>
    request<{ deleted: boolean; model_id: string }>(
      `/api/local-engine/models/${encodeURIComponent(id)}`,
      {
        method: "DELETE",
      },
    ),
  previewAsrContext: (payload: { backend: string; manual_context?: string }) =>
    request<AsrContextPreviewResponse>("/api/mod/asr/context-preview", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
};
