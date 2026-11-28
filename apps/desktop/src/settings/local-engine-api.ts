import { request } from "../core-client/transport";

export interface LocalEngineModel {
  id: string;
  name: string;
  family: "sherpa" | "moonshine" | "opus_mt" | "nllb_ct2" | "hy_mt_gguf" | "speaker_id";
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
  hy_mt_installed?: boolean;
  speaker_id_installed?: boolean;
  engines?: string[];
  error?: string;
}

export const localEngineApi = {
  status: () => request<LocalEngineStatus>("/api/local-engine/status"),
  models: () => request<{ models: LocalEngineModel[] }>("/api/local-engine/models"),
  download: (id: string, language?: string) => request<{ status: string; model_id: string }>(
    `/api/local-engine/models/${encodeURIComponent(id)}/download`,
    {
      method: "POST",
      body: JSON.stringify(language ? { language } : {}),
    },
  ),
};
