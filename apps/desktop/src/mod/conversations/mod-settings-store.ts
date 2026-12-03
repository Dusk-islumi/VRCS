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
let writeQueue: Promise<unknown> = Promise.resolve();

const settingsListeners = new Set<SettingsListener>();
const summaryListeners = new Set<SummaryListener>();
const audioKeepListeners = new Set<AudioKeepListener>();

export function getCachedModSettings(): SpeakerSettings | null {
  return cachedSettings;
}

/**
 * Publishes a complete, authoritative `SpeakerSettings` snapshot into the shared store.
 * Never accepts partial objects to prevent fabricated defaults from polluting other settings.
 */
export function publishModSettings(next: SpeakerSettings): SpeakerSettings {
  const snapshot: SpeakerSettings = {
    enabled: next.enabled,
    match_threshold: next.match_threshold,
    save_audio_recordings: next.save_audio_recordings,
    auto_new_conversation: next.auto_new_conversation,
    microphone_asr_engine: next.microphone_asr_engine,
    auto_generate_summary: next.auto_generate_summary,
  };
  cachedSettings = snapshot;
  for (const listener of settingsListeners) {
    listener(snapshot);
  }
  return snapshot;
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

/**
 * Serializes updates against `PUT /api/speakers/settings`:
 * always re-fetches the latest full settings from the backend before merging `patch`
 * so concurrent or cross-screen edits can never clobber unrelated fields.
 */
export function updateModSettings(
  patch: Partial<SpeakerSettings>,
): Promise<SpeakerSettings> {
  const task = writeQueue.then(async () => {
    const latest = await speakersApi.getSettings();
    const payload: SpeakerSettings = { ...latest, ...patch };
    const saved = await speakersApi.updateSettings(payload);
    return publishModSettings(saved);
  });
  writeQueue = task.catch(() => undefined);
  return task;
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
  writeQueue = Promise.resolve();
  settingsListeners.clear();
  summaryListeners.clear();
  audioKeepListeners.clear();
}
