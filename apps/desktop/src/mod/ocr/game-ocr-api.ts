import { request } from "../../core-client/transport";

export interface OcrRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface MonitorInfo {
  index: number;
  name: string;
  left: number;
  top: number;
  width: number;
  height: number;
  is_primary: boolean;
}

export interface GameOcrConfig {
  monitor_index: number | null;
  tracking_mode?: "fixed_hud" | "auto_track";
  region: OcrRegion;
  poll_interval_ms: number;
  min_confidence: number;
  pixel_diff_threshold: number;
  dedup_window_secs: number;
  dedup_similarity: number;
  auto_translate: boolean;
}

export interface GameOcrStatus {
  running: boolean;
  config: GameOcrConfig;
  ocr_model_ready: boolean;
  ocr_wins: number;
  asr_wins: number;
  dedup_suppressed: number;
  frames_scanned: number;
  frames_skipped_unchanged: number;
  last_ocr_ms: number | null;
  last_text: string | null;
  last_error: string | null;
}

export interface GameOcrPreview {
  image_data_url: string;
  width: number;
  height: number;
  region: OcrRegion;
  selected_monitor_index: number;
  monitors: MonitorInfo[];
}

export interface GameOcrScanOutcome {
  text: string;
  ocr_ms: number;
  published: boolean;
  deduped: boolean;
  subtitle_id: number | null;
}

export const gameOcrApi = {
  status: () => request<GameOcrStatus>("/api/game-ocr/status"),
  updateConfig: (config: GameOcrConfig) =>
    request<GameOcrConfig>("/api/game-ocr/config", {
      method: "PUT",
      body: JSON.stringify(config),
    }),
  start: () => request<GameOcrStatus>("/api/game-ocr/start", { method: "POST" }),
  stop: () => request<GameOcrStatus>("/api/game-ocr/stop", { method: "POST" }),
  previewCapture: (monitorIndex?: number | null) =>
    request<GameOcrPreview>("/api/game-ocr/preview-capture", {
      method: "POST",
      body: JSON.stringify({ monitor_index: monitorIndex ?? null }),
      timeoutMs: 12_000,
    }),
  scanOnce: (options?: {
    fullScreen?: boolean;
    region?: OcrRegion;
    monitorIndex?: number | null;
    dryRun?: boolean;
  }) =>
    request<GameOcrScanOutcome>("/api/game-ocr/scan-once", {
      method: "POST",
      body: JSON.stringify({
        full_screen: Boolean(options?.fullScreen),
        region: options?.region ?? null,
        monitor_index: options?.monitorIndex ?? null,
        dry_run: Boolean(options?.dryRun),
      }),
      timeoutMs: 15_000,
    }),
  downloadOcrModels: () =>
    request<unknown>("/api/ocr/models/download", { method: "POST" }),
};
