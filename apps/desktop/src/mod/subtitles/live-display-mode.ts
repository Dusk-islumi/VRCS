import { useCallback, useEffect, useRef, useState } from "react";
import type { LiveTranscription } from "../../capture/types";

export type LiveDisplayMode = "smooth" | "settled" | "instant";

const STORAGE_KEY = "vrcs.live-display-mode.v1";
const CHANGE_EVENT = "vrcs:live-display-mode-changed";
const SMOOTH_INTERVAL_MS = 450;

export function readLiveDisplayMode(): LiveDisplayMode {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw === "smooth" || raw === "settled" || raw === "instant") return raw;
  } catch {
    // ignore storage errors
  }
  return "smooth";
}

export function writeLiveDisplayMode(mode: LiveDisplayMode): void {
  try {
    localStorage.setItem(STORAGE_KEY, mode);
  } catch {
    // ignore storage errors
  }
  window.dispatchEvent(new CustomEvent<LiveDisplayMode>(CHANGE_EVENT, { detail: mode }));
}

export function useLiveDisplayMode(): [LiveDisplayMode, (next: LiveDisplayMode) => void] {
  const [mode, setModeState] = useState<LiveDisplayMode>(readLiveDisplayMode);

  useEffect(() => {
    const onCustom = (event: Event) => {
      const detail = (event as CustomEvent<LiveDisplayMode>).detail;
      if (detail === "smooth" || detail === "settled" || detail === "instant") {
        setModeState(detail);
      }
    };
    const onStorage = (event: StorageEvent) => {
      if (event.key === STORAGE_KEY) {
        setModeState(readLiveDisplayMode());
      }
    };
    window.addEventListener(CHANGE_EVENT, onCustom);
    window.addEventListener("storage", onStorage);
    return () => {
      window.removeEventListener(CHANGE_EVENT, onCustom);
      window.removeEventListener("storage", onStorage);
    };
  }, []);

  const setMode = useCallback((next: LiveDisplayMode) => {
    setModeState(next);
    writeLiveDisplayMode(next);
  }, []);

  return [mode, setMode];
}

/**
 * 防止流式识别“打字机式高频抖动”的草稿稳定器：
 * - `settled`：隐藏跳动草稿，仅保留安静的聆听指示器，成句后一次性平滑呈现。
 * - `smooth`：每 320ms 柔和更新一次草稿，彻底消除每秒 12 次的闪屏与换行跳动。
 * - `instant`：保持原版 80ms 极速逐字流。
 */
export function useStabilizedPartials(
  partials: LiveTranscription[],
  mode: LiveDisplayMode,
): LiveTranscription[] {
  const [shown, setShown] = useState<LiveTranscription[]>(() => (mode === "settled" ? [] : partials));
  const lastFlushRef = useRef<number>(0);
  const timerRef = useRef<number | null>(null);
  const latestRef = useRef(partials);
  latestRef.current = partials;

  useEffect(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (mode === "settled") {
      setShown([]);
      return;
    }
    if (mode === "instant" || partials.length === 0) {
      lastFlushRef.current = performance.now();
      setShown(partials);
      return;
    }
    const now = performance.now();
    const elapsed = now - lastFlushRef.current;
    // 若出现了全新的 utterance_id 或距上次刷新 >= 320ms，立即刷新；否则合并到下一节拍
    const prevIds = new Set(shown.map((p) => `${p.source}:${p.utterance_id}`));
    const hasNewUtterance = partials.some((p) => !prevIds.has(`${p.source}:${p.utterance_id}`));
    if (hasNewUtterance || elapsed >= SMOOTH_INTERVAL_MS) {
      lastFlushRef.current = now;
      setShown(partials);
      return;
    }
    timerRef.current = window.setTimeout(() => {
      lastFlushRef.current = performance.now();
      setShown(latestRef.current);
      timerRef.current = null;
    }, Math.max(40, SMOOTH_INTERVAL_MS - elapsed));

    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
    };
  }, [partials, mode]);

  if (mode === "settled") return [];
  if (mode === "instant") return partials;
  return shown;
}
