import { request } from "../../core-client/transport";

export interface OscRelaySettings {
  enabled: boolean;
  include_game_ocr: boolean;
  include_world_audio: boolean;
  include_player_voices: boolean;
  filter_vrc_players_by_voiceprint: boolean;
  dual_world_audio_enabled: boolean;
  translation_only: boolean;
  allow_when_muted: boolean;
  world_prefix: string;
  allowed_profile_ids: string[];
}

export interface OscRuntimeStatus {
  enabled: boolean;
  target: string;
  status: string;
  last_error: string | null;
  last_sent_at: string | null;
  dropped_messages: number;
  send_gate: string;
}

export interface UniTextRuntimeStatus {
  enabled: boolean;
  status: string;
  target: string;
  detected_tier: string | null;
  active_tier: string | null;
  last_error: string | null;
  last_sent_at: string | null;
}

export interface OscRelayStatus {
  settings: OscRelaySettings;
  osc_enabled: boolean;
  osc_status: OscRuntimeStatus;
  output_mode: string;
  world_audio_running: boolean;
  unitext_status: UniTextRuntimeStatus;
  unitext_include_speaker: boolean;
}

export const oscRelayApi = {
  get: () => request<OscRelayStatus>("/api/osc/relay"),
  update: (settings: OscRelaySettings) =>
    request<OscRelayStatus>("/api/osc/relay", {
      method: "PUT",
      body: JSON.stringify(settings),
    }),
};
