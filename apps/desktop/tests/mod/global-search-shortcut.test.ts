import assert from "node:assert/strict";
import test from "node:test";

import type { Page } from "../../src/app/app-types.ts";
import {
  isLocalAsrBackend,
  isNonChineseMicrophoneAsr,
  LOCAL_STREAMING_RECOGNITION_SOURCE,
  modRecognitionEngineLabel,
  selectModRecognitionProfile,
} from "../../src/mod/asr/recognition-services.ts";
import {
  createGlobalSearchShortcutHandlers,
  type ShortcutKeyboardEventLike,
} from "../../src/mod/shell/global-search-shortcut.ts";
import { patchSubtitlesSpeaker } from "../../src/mod/speakers/history-patch.ts";
import type { AsrSettings } from "../../src/providers/types.ts";
import type { Subtitle } from "../../src/subtitles/types.ts";

function makeKeyEvent(
  init: Partial<ShortcutKeyboardEventLike> & { key: string },
) {
  let prevented = init.defaultPrevented ?? false;
  let stoppedImmediate = false;
  const event: ShortcutKeyboardEventLike = {
    ctrlKey: init.ctrlKey ?? false,
    metaKey: init.metaKey ?? false,
    key: init.key,
    get defaultPrevented() {
      return prevented;
    },
    preventDefault() {
      prevented = true;
    },
    stopImmediatePropagation() {
      stoppedImmediate = true;
    },
  };
  return {
    event,
    isPrevented: () => prevented,
    isStoppedImmediate: () => stoppedImmediate,
  };
}

test("Ctrl+F on live page intercepts capture phase and suppresses upstream bubble listener", () => {
  let page: Page = "live";
  let opened = 0;
  let toggled = 0;
  let upstreamFocusSearchCalled = 0;

  const { onCaptureKeyDown, onBubbleKeyDown } = createGlobalSearchShortcutHandlers({
    getPage: () => page,
    onOpen: () => { opened += 1; },
    onToggle: () => { toggled += 1; },
  });

  const dispatch = (init: Partial<ShortcutKeyboardEventLike> & { key: string }) => {
    const ev = makeKeyEvent(init);
    // Capture phase on window (ModGlobalOverlays)
    onCaptureKeyDown(ev.event);
    if (!ev.isStoppedImmediate()) {
      // Bubble phase on window (upstream useConversationWorkspace + ModGlobalOverlays Ctrl+K)
      if (page === "live" && (ev.event.ctrlKey || ev.event.metaKey) && ev.event.key.toLocaleLowerCase() === "f") {
        upstreamFocusSearchCalled += 1;
      }
      onBubbleKeyDown(ev.event);
    }
    return ev;
  };

  // Live page Ctrl+F -> opens GlobalSearchModal, blocks upstream sidebar search focus
  const liveCtrlF = dispatch({ ctrlKey: true, key: "f" });
  assert.equal(opened, 1);
  assert.equal(upstreamFocusSearchCalled, 0);
  assert.equal(liveCtrlF.isPrevented(), true);
  assert.equal(liveCtrlF.isStoppedImmediate(), true);

  // Live page Meta+F -> same behavior on macOS/Meta
  dispatch({ metaKey: true, key: "F" });
  assert.equal(opened, 2);
  assert.equal(upstreamFocusSearchCalled, 0);

  // Non-live page Ctrl+F -> NOT intercepted
  page = "settings";
  const settingsCtrlF = dispatch({ ctrlKey: true, key: "f" });
  assert.equal(opened, 2);
  assert.equal(settingsCtrlF.isPrevented(), false);
  assert.equal(settingsCtrlF.isStoppedImmediate(), false);

  // Ctrl+K toggles GlobalSearchModal when not already prevented by ShortcutField
  const settingsCtrlK = dispatch({ ctrlKey: true, key: "k" });
  assert.equal(toggled, 1);
  assert.equal(settingsCtrlK.isPrevented(), true);

  // When ShortcutField capture listener already prevented Ctrl+K, ModGlobalOverlays does not toggle
  const shortcutFieldCtrlK = dispatch({ ctrlKey: true, key: "k", defaultPrevented: true });
  assert.equal(toggled, 1);
  assert.equal(shortcutFieldCtrlK.isPrevented(), true);
});

test("mod ASR recognition-services and speaker history patch helpers preserve behavior", () => {
  assert.equal(isLocalAsrBackend("local_streaming_asr"), true);
  assert.equal(isLocalAsrBackend("qwen_local_managed"), true);
  assert.equal(isLocalAsrBackend("openai_realtime"), false);

  const baseAsr: AsrSettings = {
    backend: "openai_realtime",
    speaker_languages: [],
    microphone_languages: [],
    managed_qwen: { package_id: "qwen3-asr-0.6b-q8_0", device: "auto" },
    active_profile_id: "p1",
    service_settings: {},
  };
  const selected = selectModRecognitionProfile(baseAsr, LOCAL_STREAMING_RECOGNITION_SOURCE);
  assert.ok(selected);
  assert.equal(selected.backend, "local_streaming_asr");
  assert.equal(selected.active_profile_id, null);
  assert.deepEqual(selected.local_streaming, { engine: "sensevoice_small", threads: 6 });
  assert.equal(modRecognitionEngineLabel(selected), "SenseVoice-Small (INT8)");
  assert.equal(selectModRecognitionProfile(baseAsr, "managed_qwen"), null);

  // Dual-language microphone override detection mirrors core/src/mod_ext/capture.rs
  assert.equal(isNonChineseMicrophoneAsr({ ...baseAsr, speaker_languages: ["en"], microphone_languages: [] }), false);
  assert.equal(isNonChineseMicrophoneAsr({ ...baseAsr, speaker_languages: ["en"], microphone_languages: ["en"] }), true);
  assert.equal(isNonChineseMicrophoneAsr({ ...baseAsr, speaker_languages: ["en"], microphone_languages: ["ja", "zh"] }), false);
  assert.equal(isNonChineseMicrophoneAsr({ ...baseAsr, speaker_languages: ["en"], microphone_languages: ["ja", "en"] }), true);
  assert.equal(isNonChineseMicrophoneAsr({ ...selected, local_streaming: { engine: "parakeet_tdt_en", threads: 6 } }), true);
  assert.equal(isNonChineseMicrophoneAsr({ ...selected, local_streaming: { engine: "moonshine_v2_medium", threads: 6 }, microphone_languages: ["zh"] }), false);
  assert.equal(isNonChineseMicrophoneAsr({ ...selected, local_streaming: { engine: "moonshine_v2_medium", threads: 6 }, microphone_languages: ["en"] }), true);

  const subtitles: Subtitle[] = [
    { id: 1, text: "a", language: "en", started_at: null, ended_at: null, created_at: "2026-01-01T00:00:00Z", translations: [] },
    { id: 2, text: "b", language: "en", started_at: null, ended_at: null, created_at: "2026-01-01T00:00:01Z", translations: [] },
  ];
  const updated = patchSubtitlesSpeaker(subtitles, [2], { id: "spk_1", index: 0, display_name: "Alice" });
  assert.equal(updated[0].speaker, undefined);
  assert.equal(updated[1].speaker?.display_name, "Alice");
  assert.equal(patchSubtitlesSpeaker(subtitles, [99], { id: "spk_1", index: 0, display_name: "Alice" }), subtitles);
});
