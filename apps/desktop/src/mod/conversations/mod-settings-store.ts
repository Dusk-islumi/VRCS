import { speakersApi, type SpeakerSettings } from "../speakers/api";
import {
  modConversationsApi,
  type ModConversationSettings,
  type ModConversationSummaryResponse,
} from "./api";

export const DEFAULT_SPEAKER_SETTINGS: SpeakerSettings = {
  enabled: true,
  match_threshold: 0.42,
  save_audio_recordings: true,
  audio_retention_days: 3,
  auto_new_conversation: true,
  microphone_asr_engine: "auto_chinese",
  microphone_asr: null,
  auto_generate_summary: true,
};

export const DEFAULT_MOD_CONVERSATION_SETTINGS: ModConversationSettings = {
  title_display_mode: "world",
  world_title_parts: ["world", "room_type"],
  retain_pinned_audio: false,
  summary_prompt: "",
  summary_max_chars: 500,
  timeline_mode: "world",
  timeline_fallback_ai: true,
  auto_generate_segments: false,
  segments_prompt: "",
  segments_profile_id: null,
  segments_model: "",
  local_draft_engine: "auto",
};

export interface ModSummaryUpdateEvent {
  conversationId: string;
  summary?: ModConversationSummaryResponse;
}

export interface ModAudioKeepEvent {
  subtitleIds: number[];
  kept: boolean;
}

export interface ModPinUpdateEvent {
  conversationId: string;
  pinned: boolean;
}

export interface ModSegmentsTriggerEvent {
  conversationId: string;
}

type SettingsListener = (settings: SpeakerSettings) => void;
type ConversationSettingsListener = (settings: ModConversationSettings) => void;
type SummaryListener = (event: ModSummaryUpdateEvent) => void;
type AudioKeepListener = (event: ModAudioKeepEvent) => void;
type PinListener = (event: ModPinUpdateEvent) => void;
type SegmentsTriggerListener = (event: ModSegmentsTriggerEvent) => void;

let cachedSettings: SpeakerSettings | null = null;
let inflightLoad: Promise<SpeakerSettings> | null = null;
let writeQueue: Promise<unknown> = Promise.resolve();

let cachedConversationSettings: ModConversationSettings | null = null;
let inflightConvSettingsLoad: Promise<ModConversationSettings> | null = null;
let convSettingsWriteQueue: Promise<unknown> = Promise.resolve();

const settingsListeners = new Set<SettingsListener>();
const convSettingsListeners = new Set<ConversationSettingsListener>();
const summaryListeners = new Set<SummaryListener>();
const audioKeepListeners = new Set<AudioKeepListener>();
const pinListeners = new Set<PinListener>();
const segmentsTriggerListeners = new Set<SegmentsTriggerListener>();

export function getCachedModSettings(): SpeakerSettings | null {
  return cachedSettings;
}

/**
 * Publishes a complete, authoritative `SpeakerSettings` snapshot into the shared store.
 * Never accepts partial objects to prevent fabricated defaults from polluting other settings.
 */
export function publishModSettings(next: SpeakerSettings): SpeakerSettings {
  const audioRetentionDays =
    typeof next.audio_retention_days === "number"
      ? next.audio_retention_days
      : next.save_audio_recordings
        ? 3
        : 0;
  const snapshot: SpeakerSettings = {
    enabled: next.enabled,
    match_threshold: next.match_threshold,
    save_audio_recordings: audioRetentionDays > 0,
    audio_retention_days: audioRetentionDays,
    auto_new_conversation: next.auto_new_conversation,
    microphone_asr_engine: next.microphone_asr_engine,
    ...(next.microphone_asr !== undefined ? { microphone_asr: next.microphone_asr } : {}),
    ...(next.microphone_asr_apply_error !== undefined
      ? { microphone_asr_apply_error: next.microphone_asr_apply_error }
      : {}),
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
    delete payload.microphone_asr_apply_error;
    const saved = await speakersApi.updateSettings(payload);
    return publishModSettings(saved);
  });
  writeQueue = task.catch(() => undefined);
  return task;
}

export function getCachedConversationSettings(): ModConversationSettings | null {
  return cachedConversationSettings;
}

export function publishConversationSettings(
  next: ModConversationSettings,
): ModConversationSettings {
  const snapshot: ModConversationSettings = {
    ...DEFAULT_MOD_CONVERSATION_SETTINGS,
    ...next,
    world_title_parts: [...(next.world_title_parts ?? ["world", "room_type"])],
  };
  cachedConversationSettings = snapshot;
  for (const listener of convSettingsListeners) {
    listener(snapshot);
  }
  return snapshot;
}

export function subscribeConversationSettings(
  listener: ConversationSettingsListener,
): () => void {
  convSettingsListeners.add(listener);
  return () => {
    convSettingsListeners.delete(listener);
  };
}

export async function loadConversationSettings(
  force = false,
): Promise<ModConversationSettings> {
  if (!force && cachedConversationSettings) {
    return cachedConversationSettings;
  }
  if (!inflightConvSettingsLoad) {
    inflightConvSettingsLoad = modConversationsApi
      .getSettings()
      .then((settings) => publishConversationSettings(settings))
      .finally(() => {
        inflightConvSettingsLoad = null;
      });
  }
  return inflightConvSettingsLoad;
}

export function updateConversationSettings(
  patch: Partial<ModConversationSettings>,
): Promise<ModConversationSettings> {
  const task = convSettingsWriteQueue.then(async () => {
    const latest = await modConversationsApi
      .getSettings()
      .catch(() => cachedConversationSettings ?? DEFAULT_MOD_CONVERSATION_SETTINGS);
    const payload: ModConversationSettings = {
      ...DEFAULT_MOD_CONVERSATION_SETTINGS,
      ...latest,
      ...patch,
    };
    const saved = await modConversationsApi.updateSettings(payload);
    return publishConversationSettings(saved);
  });
  convSettingsWriteQueue = task.catch(() => undefined);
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

export function publishConversationPinUpdate(event: ModPinUpdateEvent): void {
  for (const listener of pinListeners) {
    listener(event);
  }
}

export function subscribeConversationPinUpdate(listener: PinListener): () => void {
  pinListeners.add(listener);
  return () => {
    pinListeners.delete(listener);
  };
}

export function publishConversationSegmentsTrigger(event: ModSegmentsTriggerEvent): void {
  for (const listener of segmentsTriggerListeners) {
    listener(event);
  }
}

export function subscribeConversationSegmentsTrigger(
  listener: SegmentsTriggerListener,
): () => void {
  segmentsTriggerListeners.add(listener);
  return () => {
    segmentsTriggerListeners.delete(listener);
  };
}

export function resetModSettingsStoreForTest(): void {
  cachedSettings = null;
  inflightLoad = null;
  writeQueue = Promise.resolve();
  cachedConversationSettings = null;
  inflightConvSettingsLoad = null;
  convSettingsWriteQueue = Promise.resolve();
  settingsListeners.clear();
  convSettingsListeners.clear();
  summaryListeners.clear();
  audioKeepListeners.clear();
  pinListeners.clear();
  segmentsTriggerListeners.clear();
}
