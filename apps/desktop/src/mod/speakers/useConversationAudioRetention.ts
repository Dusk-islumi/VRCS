import { useCallback, useEffect, useRef, useState } from "react";

import {
  modConversationsApi,
  type ModAudioKeepUpdate,
  type ModAudioRetentionClip,
} from "../conversations/api";
import {
  getCachedModSettings,
  publishAudioKeepUpdate,
  subscribeAudioKeepUpdate,
  subscribeModSettings,
} from "../conversations/mod-settings-store";

export type AudioRetentionClipMap = Record<number, ModAudioRetentionClip>;

export interface AudioCandidateSubtitle {
  id: number | null;
  source?: string | null;
}

const NON_AUDIO_SOURCES = new Set(["world", "chatbox", "vrchat_chatbox"]);
const INCREMENTAL_DEBOUNCE_MS = 220;
export const AUDIO_RETENTION_RETRY_DELAYS_MS = [350, 900, 1800] as const;

export function latestAudioCandidateSubtitleId(
  subtitles: readonly AudioCandidateSubtitle[],
): number | null {
  let latest: number | null = null;
  for (const subtitle of subtitles) {
    if (subtitle.id === null || subtitle.id <= 0) continue;
    if (subtitle.source && NON_AUDIO_SOURCES.has(subtitle.source)) continue;
    if (latest === null || subtitle.id > latest) {
      latest = subtitle.id;
    }
  }
  return latest;
}

export function parseAudioRetentionClips(
  rawClips: Record<string, ModAudioRetentionClip> | null | undefined,
): AudioRetentionClipMap {
  const next: AudioRetentionClipMap = {};
  if (!rawClips) return next;
  for (const [key, clip] of Object.entries(rawClips)) {
    const id = Number(key);
    if (Number.isInteger(id) && id > 0 && clip?.has_audio) {
      next[id] = { has_audio: true, kept: Boolean(clip.kept) };
    }
  }
  return next;
}

export function applyAudioKeepUpdate(
  current: AudioRetentionClipMap,
  update: ModAudioKeepUpdate,
): AudioRetentionClipMap {
  if (!update.subtitle_ids.length) return current;
  let changed = false;
  const next: AudioRetentionClipMap = { ...current };
  for (const id of update.subtitle_ids) {
    const existing = next[id];
    if (!existing) continue;
    if (existing.kept !== update.kept) {
      next[id] = { ...existing, kept: update.kept };
      changed = true;
    }
  }
  return changed ? next : current;
}

export function useConversationAudioRetention(
  conversationId: string | null | undefined,
  subtitleCount: number,
  latestAudioCandidateId: number | null = null,
) {
  const [clipsBySubtitleId, setClipsBySubtitleId] = useState<AudioRetentionClipMap>({});
  const [retentionDays, setRetentionDays] = useState(7);
  const [pendingIds, setPendingIds] = useState<ReadonlySet<number>>(() => new Set());

  const activeConversationRef = useRef<string | null>(conversationId ?? null);
  const observedConversationRef = useRef<string | null>(null);
  const generationRef = useRef(0);
  const pendingRef = useRef<Set<number>>(new Set());
  const clipsRef = useRef<AudioRetentionClipMap>(clipsBySubtitleId);
  const saveAudioRef = useRef<boolean>(
    getCachedModSettings()?.save_audio_recordings !== false,
  );
  const debounceTimerRef = useRef<number | null>(null);
  const retryTimerRef = useRef<number | null>(null);

  const completedRef = useRef<{
    conversationId: string | null;
    count: number;
    latestAudioId: number | null;
  }>({
    conversationId: null,
    count: -1,
    latestAudioId: null,
  });
  const seenMaxAudioIdRef = useRef<{
    conversationId: string | null;
    maxAudioId: number | null;
  }>({
    conversationId: null,
    maxAudioId: null,
  });

  activeConversationRef.current = conversationId ?? null;
  clipsRef.current = clipsBySubtitleId;

  const clearTimers = useCallback(() => {
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
    if (retryTimerRef.current !== null) {
      window.clearTimeout(retryTimerRef.current);
      retryTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return subscribeModSettings((settings) => {
      saveAudioRef.current = settings.save_audio_recordings;
      if (!settings.save_audio_recordings && retryTimerRef.current !== null) {
        window.clearTimeout(retryTimerRef.current);
        retryTimerRef.current = null;
      }
    });
  }, []);

  useEffect(() => () => {
    generationRef.current += 1;
    clearTimers();
  }, [clearTimers]);

  useEffect(() => {
    if (!conversationId) {
      generationRef.current += 1;
      clearTimers();
      setClipsBySubtitleId({});
      observedConversationRef.current = null;
      completedRef.current = { conversationId: null, count: -1, latestAudioId: null };
      seenMaxAudioIdRef.current = { conversationId: null, maxAudioId: null };
      return;
    }

    const isConversationSwitch = observedConversationRef.current !== conversationId;
    if (isConversationSwitch) {
      observedConversationRef.current = conversationId;
      generationRef.current += 1;
      clearTimers();
      setClipsBySubtitleId({});
      completedRef.current = { conversationId: null, count: -1, latestAudioId: null };
      seenMaxAudioIdRef.current = {
        conversationId,
        maxAudioId: latestAudioCandidateId,
      };
    }

    const prevCompleted = completedRef.current;
    const initialNotCompleted = prevCompleted.conversationId !== conversationId;
    const prevMaxAudio = seenMaxAudioIdRef.current.conversationId === conversationId
      ? seenMaxAudioIdRef.current.maxAudioId
      : null;
    const audioCandidateIncreased =
      !isConversationSwitch
      && latestAudioCandidateId !== null
      && (prevMaxAudio === null || latestAudioCandidateId > prevMaxAudio);

    if (
      latestAudioCandidateId !== null
      && (prevMaxAudio === null || latestAudioCandidateId > prevMaxAudio)
    ) {
      seenMaxAudioIdRef.current = { conversationId, maxAudioId: latestAudioCandidateId };
    }

    const needsFetch =
      isConversationSwitch
      || initialNotCompleted
      || subtitleCount > prevCompleted.count
      || (
        latestAudioCandidateId !== null
        && (prevCompleted.latestAudioId === null || latestAudioCandidateId > prevCompleted.latestAudioId)
      );

    if (!needsFetch) {
      return;
    }

    const targetAudioIdForRetry = audioCandidateIncreased ? latestAudioCandidateId : null;
    const requestGeneration = ++generationRef.current;
    clearTimers();

    const runFetch = async (retryIndex: number) => {
      try {
        const response = await modConversationsApi.audioRetention(conversationId);
        if (
          activeConversationRef.current !== conversationId
          || generationRef.current !== requestGeneration
        ) {
          return;
        }
        const parsed = parseAudioRetentionClips(response.clips);
        setRetentionDays(response.retention_days || 7);
        setClipsBySubtitleId(parsed);
        completedRef.current = {
          conversationId,
          count: Math.max(
            completedRef.current.conversationId === conversationId ? completedRef.current.count : 0,
            subtitleCount,
          ),
          latestAudioId:
            latestAudioCandidateId !== null
              ? Math.max(
                  completedRef.current.conversationId === conversationId
                    ? (completedRef.current.latestAudioId ?? 0)
                    : 0,
                  latestAudioCandidateId,
                )
              : completedRef.current.latestAudioId,
        };

        if (
          targetAudioIdForRetry !== null
          && !parsed[targetAudioIdForRetry]?.has_audio
          && saveAudioRef.current
          && retryIndex < AUDIO_RETENTION_RETRY_DELAYS_MS.length
        ) {
          retryTimerRef.current = window.setTimeout(() => {
            retryTimerRef.current = null;
            void runFetch(retryIndex + 1);
          }, AUDIO_RETENTION_RETRY_DELAYS_MS[retryIndex]);
        }
      } catch {
        // Leave completedRef untouched so subsequent updates or bounded retries can recover.
        if (
          activeConversationRef.current === conversationId
          && generationRef.current === requestGeneration
          && targetAudioIdForRetry !== null
          && saveAudioRef.current
          && retryIndex < AUDIO_RETENTION_RETRY_DELAYS_MS.length
        ) {
          retryTimerRef.current = window.setTimeout(() => {
            retryTimerRef.current = null;
            void runFetch(retryIndex + 1);
          }, AUDIO_RETENTION_RETRY_DELAYS_MS[retryIndex]);
        }
      }
    };

    if (isConversationSwitch) {
      void runFetch(0);
    } else {
      debounceTimerRef.current = window.setTimeout(() => {
        debounceTimerRef.current = null;
        void runFetch(0);
      }, INCREMENTAL_DEBOUNCE_MS);
    }
  }, [clearTimers, conversationId, latestAudioCandidateId, subtitleCount]);

  useEffect(() => {
    return subscribeAudioKeepUpdate(({ subtitleIds, kept }) => {
      setClipsBySubtitleId((prev) =>
        applyAudioKeepUpdate(prev, { subtitle_ids: subtitleIds, kept }),
      );
    });
  }, []);

  const toggleKeep = useCallback(async (subtitleId: number, nextKept: boolean) => {
    if (pendingRef.current.has(subtitleId)) return;
    const previousClip = clipsRef.current[subtitleId];
    if (!previousClip?.has_audio) return;

    pendingRef.current.add(subtitleId);
    setPendingIds(new Set(pendingRef.current));
    setClipsBySubtitleId((prev) => ({
      ...prev,
      [subtitleId]: { ...previousClip, kept: nextKept },
    }));

    try {
      const update = await modConversationsApi.setSubtitleAudioKeep(subtitleId, nextKept);
      setClipsBySubtitleId((prev) => applyAudioKeepUpdate(prev, update));
      publishAudioKeepUpdate({
        subtitleIds: update.subtitle_ids,
        kept: update.kept,
      });
    } catch {
      setClipsBySubtitleId((prev) => {
        const current = prev[subtitleId];
        if (!current) return prev;
        return {
          ...prev,
          [subtitleId]: { ...current, kept: previousClip.kept },
        };
      });
    } finally {
      pendingRef.current.delete(subtitleId);
      setPendingIds(new Set(pendingRef.current));
    }
  }, []);

  return {
    clipsBySubtitleId,
    retentionDays,
    pendingIds,
    toggleKeep,
  };
}
