import { useCallback, useEffect, useRef, useState } from "react";

import {
  modConversationsApi,
  type ModAudioKeepUpdate,
  type ModAudioRetentionClip,
} from "../conversations/api";
import {
  publishAudioKeepUpdate,
  subscribeAudioKeepUpdate,
} from "../conversations/mod-settings-store";

export type AudioRetentionClipMap = Record<number, ModAudioRetentionClip>;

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
) {
  const [clipsBySubtitleId, setClipsBySubtitleId] = useState<AudioRetentionClipMap>({});
  const [retentionDays, setRetentionDays] = useState(7);
  const [pendingIds, setPendingIds] = useState<ReadonlySet<number>>(() => new Set());
  const activeConversationRef = useRef(conversationId ?? null);
  const pendingRef = useRef<Set<number>>(new Set());
  const clipsRef = useRef<AudioRetentionClipMap>(clipsBySubtitleId);
  const lastFetchedRef = useRef<{ conversationId: string | null; count: number }>({
    conversationId: null,
    count: -1,
  });

  activeConversationRef.current = conversationId ?? null;
  clipsRef.current = clipsBySubtitleId;

  useEffect(() => {
    if (!conversationId) {
      setClipsBySubtitleId({});
      lastFetchedRef.current = { conversationId: null, count: -1 };
      return;
    }
    const prev = lastFetchedRef.current;
    if (prev.conversationId === conversationId && subtitleCount <= prev.count) {
      return;
    }
    lastFetchedRef.current = { conversationId, count: subtitleCount };
    let cancelled = false;
    void modConversationsApi
      .audioRetention(conversationId)
      .then((response) => {
        if (cancelled || activeConversationRef.current !== conversationId) return;
        setRetentionDays(response.retention_days || 7);
        setClipsBySubtitleId(parseAudioRetentionClips(response.clips));
      })
      .catch(() => {
        // ignore transient fetch errors
      });
    return () => {
      cancelled = true;
    };
  }, [conversationId, subtitleCount]);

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
