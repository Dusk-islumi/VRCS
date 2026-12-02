import assert from "node:assert/strict";
import test from "node:test";

import {
  defaultTargetLanguageForBackend,
  HY_MT_LOCAL_MODEL_ID,
  isLocalTranslationBackend,
  isLocalTranslationSelection,
  isModelBindingConfigured,
  localBackendLabel,
  localBackendModelId,
  localBackendNeedsLlama,
  OPUS_MT_LOCAL_MODEL_ID,
  resolvePromptBackend,
  supportsCustomSystemPrompt,
  supportsModTranslationLanguage,
  supportsPromptEnhancementBackend,
} from "../../src/mod/translation/local-backends.ts";
import {
  applyModelDefaults,
  translationPromptBackend,
  translationSelectionReady,
} from "../../src/settings/model-selection.ts";
import { targetLanguageCodes } from "../../src/settings/translation/language-settings.ts";
import {
  PLAMO_LOCAL_MODEL_ID,
  translationLanguageCodesForProfile,
} from "../../src/translation/translation-languages.ts";
import { switchTranslationBackend } from "../../src/translation/translation-model-selection.ts";
import type { Settings } from "../../src/settings/types.ts";

test("hy_mt_local is recognized as local and configured without an API profile", () => {
  assert.equal(isLocalTranslationBackend("hy_mt_local"), true);
  assert.equal(isLocalTranslationBackend("opus_mt_local"), true);
  assert.equal(isLocalTranslationBackend("plamo_local"), true);
  assert.equal(isLocalTranslationBackend("api"), false);

  // Regression tests for the ModelSelectionField draftLocal / unconfigured bug on hy_mt_local
  assert.equal(isLocalTranslationSelection("text_translation", "hy_mt_local"), true);
  assert.equal(isLocalTranslationSelection("text_translation", "opus_mt_local"), true);
  assert.equal(isLocalTranslationSelection("text_translation", "plamo_local"), true);
  assert.equal(isLocalTranslationSelection("text_translation", "api"), false);
  assert.equal(isLocalTranslationSelection("text_generation", "hy_mt_local"), false);
  assert.equal(isLocalTranslationSelection("image_understanding", "hy_mt_local"), false);

  assert.equal(
    isModelBindingConfigured("text_translation", { backend: "hy_mt_local", profile_id: null }),
    true,
  );
  assert.equal(
    isModelBindingConfigured("text_translation", { backend: "opus_mt_local", profile_id: null }),
    true,
  );
  assert.equal(
    isModelBindingConfigured("text_translation", { backend: "plamo_local", profile_id: null }),
    true,
  );
  assert.equal(
    isModelBindingConfigured("text_translation", { backend: "api", profile_id: null }),
    false,
  );
  assert.equal(
    isModelBindingConfigured("text_translation", { backend: "api", profile_id: "profile-1" }),
    true,
  );
});

test("local backend descriptors expose model IDs, labels, runtime and prompt capabilities", () => {
  assert.equal(localBackendModelId("plamo_local"), PLAMO_LOCAL_MODEL_ID);
  assert.equal(localBackendModelId("opus_mt_local"), OPUS_MT_LOCAL_MODEL_ID);
  assert.equal(localBackendModelId("hy_mt_local"), HY_MT_LOCAL_MODEL_ID);
  assert.equal(localBackendModelId("api"), null);

  assert.equal(localBackendLabel("hy_mt_local"), "Tencent HY-MT1.5-1.8B (CPU)");
  assert.equal(localBackendLabel("opus_mt_local"), "OPUS-MT + NLLB-200 (CPU)");
  assert.equal(localBackendLabel("plamo_local"), "PLaMo 3 Translate 0.8B");
  assert.equal(localBackendLabel("api"), null);

  assert.equal(localBackendNeedsLlama("plamo_local"), true);
  assert.equal(localBackendNeedsLlama("hy_mt_local"), true);
  assert.equal(localBackendNeedsLlama("opus_mt_local"), false);

  assert.equal(supportsPromptEnhancementBackend("api"), true);
  assert.equal(supportsPromptEnhancementBackend("plamo_local"), true);
  assert.equal(supportsPromptEnhancementBackend("hy_mt_local"), true);
  assert.equal(supportsPromptEnhancementBackend("opus_mt_local"), false);

  assert.equal(supportsCustomSystemPrompt("api"), true);
  assert.equal(supportsCustomSystemPrompt("plamo_local"), false);
  assert.equal(supportsCustomSystemPrompt("hy_mt_local"), false);
  assert.equal(supportsCustomSystemPrompt("opus_mt_local"), false);

  assert.equal(defaultTargetLanguageForBackend("hy_mt_local"), "zh-Hans");
  assert.equal(defaultTargetLanguageForBackend("opus_mt_local"), "zh-Hans");
  assert.equal(defaultTargetLanguageForBackend("plamo_local"), "en");
});

test("switchTranslationBackend, translationSelectionReady and language helpers handle hy_mt_local and opus_mt_local", () => {
  const switchedHy = switchTranslationBackend(
    {
      target_language: "zh-Hans",
      backend: "api",
      profile_id: "p1",
      model: "gpt-4o-mini",
      use_default_model: false,
      thinking_enabled: true,
      reasoning_control: { type: "effort" as const, value: "low" },
    },
    "hy_mt_local",
  );
  assert.equal(switchedHy.backend, "hy_mt_local");
  assert.equal(switchedHy.profile_id, null);
  assert.equal(switchedHy.model, HY_MT_LOCAL_MODEL_ID);
  assert.equal(switchedHy.thinking_enabled, false);
  assert.equal(switchedHy.reasoning_control, null);

  assert.equal(translationSelectionReady(switchedHy, []), true);
  assert.equal(
    translationSelectionReady(
      { backend: "hy_mt_local", profile_id: "p1", model: HY_MT_LOCAL_MODEL_ID },
      [],
    ),
    false,
  );
  assert.equal(
    translationSelectionReady(
      { backend: "opus_mt_local", profile_id: null, model: OPUS_MT_LOCAL_MODEL_ID },
      [],
    ),
    true,
  );

  assert.equal(supportsModTranslationLanguage("hy_mt_local", "zh-Hans"), true);
  assert.equal(supportsModTranslationLanguage("hy_mt_local", "tlh"), false);
  assert.equal(supportsModTranslationLanguage("opus_mt_local", "ja"), true);
  assert.equal(supportsModTranslationLanguage("plamo_local", "ja"), null);

  assert.ok(translationLanguageCodesForProfile(undefined, "hy_mt_local").includes("zh-Hans"));
  assert.ok(translationLanguageCodesForProfile(undefined, "opus_mt_local").includes("yue-Hant"));

  const hyTargets = targetLanguageCodes(switchedHy, ["en"], []);
  assert.ok(hyTargets.includes("zh-Hans"));
  assert.ok(!hyTargets.includes("en"));
});

test("applyModelDefaults resolves hy_mt_local fallback and coerces unsupported target language to zh-Hans", () => {
  const settings = {
    asr: { backend: "local_streaming_asr" },
    model_defaults: {
      text: { backend: "api", profile_id: null, model: "" },
      translation: { backend: "hy_mt_local", profile_id: null, model: HY_MT_LOCAL_MODEL_ID },
      vision: { backend: "api", profile_id: null, model: "" },
    },
    translation: {
      model_selection: { backend: "api", profile_id: null, model: "", use_default_model: true },
      speaker_targets: [
        { target_language: "tlh", backend: "api", profile_id: null, model: "", use_default_model: true, thinking_enabled: true },
      ],
      microphone_targets: [
        { target_language: "en", backend: "api", profile_id: null, model: "", use_default_model: true, thinking_enabled: false },
      ],
    },
    ocr: {
      model_selection: { backend: "api", profile_id: null, model: "", use_default_model: true },
      targets: [],
    },
    conversation_titles: { backend: "api", profile_id: null, model: "", use_default_model: true },
    vision: { backend: "api", profile_id: null, model: "", use_default_model: true },
    learning_ai: { backend: "api", profile_id: null, model: "", use_default_model: true, thinking_enabled: false, reasoning_control: null },
    language_presets: [],
  } as unknown as Settings;

  const applied = applyModelDefaults(settings);
  assert.equal(applied.translation.model_selection?.backend, "hy_mt_local");
  assert.equal(applied.translation.speaker_targets[0].backend, "hy_mt_local");
  assert.equal(applied.translation.speaker_targets[0].target_language, "zh-Hans");
  assert.equal(applied.translation.speaker_targets[0].thinking_enabled, false);
  assert.equal(applied.translation.microphone_targets[0].target_language, "en");
});

test("translationPromptBackend preserves hy_mt_local, opus_mt_local, and plamo_local while returning api for mixed routes", () => {
  assert.equal(translationPromptBackend([{ backend: "hy_mt_local" }]), "hy_mt_local");
  assert.equal(translationPromptBackend([{ backend: "opus_mt_local" }]), "opus_mt_local");
  assert.equal(translationPromptBackend([{ backend: "plamo_local" }]), "plamo_local");
  assert.equal(
    translationPromptBackend([{ backend: "hy_mt_local" }, { backend: "api" }]),
    "api",
  );
  assert.equal(
    translationPromptBackend([{ backend: "hy_mt_local" }, { backend: undefined }]),
    "api",
  );
  assert.equal(translationPromptBackend([]), "plamo_local");
  assert.equal(resolvePromptBackend([{ backend: "hy_mt_local" }]), "hy_mt_local");

  // TranslationEnhancementSettings hides custom system prompt whenever resolved backend is local
  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "hy_mt_local" }])), true);
  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "opus_mt_local" }])), true);
  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "plamo_local" }])), true);
  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "hy_mt_local" }, { backend: "api" }])), false);
});
