import { speakersApi, type SpeakerSettings } from "../speakers/api";
import type { ModConversationSummaryResponse } from "./api";

export const DEFAULT_SPEAKER_SETTINGS: SpeakerSettings = {
  enabled: true,
  match_threshold: 0.42,
  save_audio_recordings: true,
  auto_new_conversation: true,
  microphone_asr_engine: "auto_chinese",
  auto_generate_summary: true,
};

export interface ModSummaryUpdateEvent {
  conversationId: string;
  summary?: ModConversationSummaryResponse;
}

export interface ModAudioKeepEvent {
  subtitleIds: number[];
  kept: boolean;
}

type SettingsListener = (settings: SpeakerSettings) => void;
type SummaryListener = (event: ModSummaryUpdateEvent) => void;
type AudioKeepListener = (event: ModAudioKeepEvent) => void;

let cachedSettings: SpeakerSettings | null = null;
let inflightLoad: Promise<SpeakerSettings> | null = null;

const settingsListeners = new Set<SettingsListener>();
const summaryListeners = new Set<SummaryListener>();
const audioKeepListeners = new Set<AudioKeepListener>();

function normalizeSettings(raw: Partial<SpeakerSettings>): SpeakerSettings {
  return {
    enabled: raw.enabled ?? DEFAULT_SPEAKER_SETTINGS.enabled,
    match_threshold:
      typeof raw.match_threshold === "number"
        ? raw.match_threshold
        : DEFAULT_SPEAKER_SETTINGS.match_threshold,
    save_audio_recordings:
      raw.save_audio_recordings ?? DEFAULT_SPEAKER_SETTINGS.save_audio_recordings,
    auto_new_conversation:
      raw.auto_new_conversation ?? DEFAULT_SPEAKER_SETTINGS.auto_new_conversation,
    microphone_asr_engine:
      raw.microphone_asr_engine ?? DEFAULT_SPEAKER_SETTINGS.microphone_asr_engine,
    auto_generate_summary:
      raw.auto_generate_summary ?? DEFAULT_SPEAKER_SETTINGS.auto_generate_summary,
  };
}

export function getCachedModSettings(): SpeakerSettings | null {
  return cachedSettings;
}

export function publishModSettings(next: Partial<SpeakerSettings>): SpeakerSettings {
  const normalized = normalizeSettings(
    cachedSettings ? { ...cachedSettings, ...next } : next,
  );
  cachedSettings = normalized;
  for (const listener of settingsListeners) {
    listener(normalized);
  }
  return normalized;
}

export function subscribeModSettings(listener: SettingsListener): () => void {
  settingsListeners.add(listener);
  return () => {
    settingsListeners.delete(listener);
  };
}

export async function loadModSettings(force = false): Promise<SpeakerSettings> {
  if (!force && cachedSettings) {
    return cachedSettings;
  }
  if (!inflightLoad) {
    inflightLoad = speakersApi
      .getSettings()
      .then((settings) => publishModSettings(settings))
      .finally(() => {
        inflightLoad = null;
      });
  }
  return inflightLoad;
}

export async function updateModSettings(
  patch: Partial<SpeakerSettings>,
): Promise<SpeakerSettings> {
  const base = cachedSettings ?? (await loadModSettings().catch(() => DEFAULT_SPEAKER_SETTINGS));
  const payload: SpeakerSettings = normalizeSettings({ ...base, ...patch });
  const saved = await speakersApi.updateSettings(payload);
  return publishModSettings(saved);
}

export function publishConversationSummaryUpdate(event: ModSummaryUpdateEvent): void {
  for (const listener of summaryListeners) {
    listener(event);
  }
}

export function subscribeConversationSummaryUpdate(listener: SummaryListener): () => void {
  summaryListeners.add(listener);
  return () => {
    summaryListeners.delete(listener);
  };
}

export function publishAudioKeepUpdate(event: ModAudioKeepEvent): void {
  for (const listener of audioKeepListeners) {
    listener(event);
  }
}

export function subscribeAudioKeepUpdate(listener: AudioKeepListener): () => void {
  audioKeepListeners.add(listener);
  return () => {
    audioKeepListeners.delete(listener);
  };
}

export function resetModSettingsStoreForTest(): void {
  cachedSettings = null;
  inflightLoad = null;
  settingsListeners.clear();
  summaryListeners.clear();
  audioKeepListeners.clear();
}
