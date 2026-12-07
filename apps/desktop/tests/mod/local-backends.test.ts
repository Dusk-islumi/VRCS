import assert from "node:assert/strict";
import test from "node:test";

import {
  defaultTargetLanguageForBackend,
  isLocalTranslationBackend,
  isLocalTranslationSelection,
  isModelBindingConfigured,
  isValidLocalBackendModel,
  localBackendLabel,
  localBackendModelId,
  localBackendNeedsLlama,
  NLLB_LOCAL_MODEL_ID,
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

test("opus_mt_local and plamo_local are recognized as local and configured without an API profile", () => {
  assert.equal(isLocalTranslationBackend("opus_mt_local"), true);
  assert.equal(isLocalTranslationBackend("plamo_local"), true);
  assert.equal(isLocalTranslationBackend("api"), false);

  assert.equal(isLocalTranslationSelection("text_translation", "opus_mt_local"), true);
  assert.equal(isLocalTranslationSelection("text_translation", "plamo_local"), true);
  assert.equal(isLocalTranslationSelection("text_translation", "api"), false);
  assert.equal(isLocalTranslationSelection("text_generation", "opus_mt_local"), false);
  assert.equal(isLocalTranslationSelection("image_understanding", "opus_mt_local"), false);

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

test("local backend descriptors expose model IDs, dual opus_mt_local models, labels, runtime and prompt capabilities", () => {
  assert.equal(localBackendModelId("plamo_local"), PLAMO_LOCAL_MODEL_ID);
  assert.equal(localBackendModelId("opus_mt_local"), OPUS_MT_LOCAL_MODEL_ID);
  assert.equal(localBackendModelId("api"), null);

  assert.equal(isValidLocalBackendModel("opus_mt_local", OPUS_MT_LOCAL_MODEL_ID), true);
  assert.equal(isValidLocalBackendModel("opus_mt_local", NLLB_LOCAL_MODEL_ID), true);
  assert.equal(isValidLocalBackendModel("opus_mt_local", PLAMO_LOCAL_MODEL_ID), false);
  assert.equal(isValidLocalBackendModel("plamo_local", PLAMO_LOCAL_MODEL_ID), true);

  assert.equal(localBackendLabel("opus_mt_local", OPUS_MT_LOCAL_MODEL_ID), "OPUS-MT (en→zh · CPU)");
  assert.equal(localBackendLabel("opus_mt_local", NLLB_LOCAL_MODEL_ID), "NLLB-200 Distilled 600M (CPU)");
  assert.equal(localBackendLabel("plamo_local"), "PLaMo 3 Translate 0.8B");
  assert.equal(localBackendLabel("api"), null);

  assert.equal(localBackendNeedsLlama("plamo_local"), true);
  assert.equal(localBackendNeedsLlama("opus_mt_local"), false);

  assert.equal(supportsPromptEnhancementBackend("api"), true);
  assert.equal(supportsPromptEnhancementBackend("plamo_local"), true);
  assert.equal(supportsPromptEnhancementBackend("opus_mt_local"), false);

  assert.equal(supportsCustomSystemPrompt("api"), true);
  assert.equal(supportsCustomSystemPrompt("plamo_local"), false);
  assert.equal(supportsCustomSystemPrompt("opus_mt_local"), false);

  assert.equal(defaultTargetLanguageForBackend("opus_mt_local"), "zh-Hans");
  assert.equal(defaultTargetLanguageForBackend("plamo_local"), "en");
});

test("switchTranslationBackend, translationSelectionReady and language helpers distinguish OPUS-MT and NLLB-200", () => {
  const switchedOpus = switchTranslationBackend(
    {
      target_language: "zh-Hans",
      backend: "api",
      profile_id: "p1",
      model: "gpt-4o-mini",
      use_default_model: false,
      thinking_enabled: true,
      reasoning_control: { type: "effort" as const, value: "low" },
    },
    "opus_mt_local",
  );
  assert.equal(switchedOpus.backend, "opus_mt_local");
  assert.equal(switchedOpus.profile_id, null);
  assert.equal(switchedOpus.model, OPUS_MT_LOCAL_MODEL_ID);
  assert.equal(switchedOpus.thinking_enabled, false);
  assert.equal(switchedOpus.reasoning_control, null);

  assert.equal(translationSelectionReady(switchedOpus, []), true);
  assert.equal(
    translationSelectionReady(
      { backend: "opus_mt_local", profile_id: null, model: NLLB_LOCAL_MODEL_ID },
      [],
    ),
    true,
  );
  assert.equal(
    translationSelectionReady(
      { backend: "opus_mt_local", profile_id: "p1", model: OPUS_MT_LOCAL_MODEL_ID },
      [],
    ),
    false,
  );

  assert.equal(supportsModTranslationLanguage("opus_mt_local", "zh-Hans", OPUS_MT_LOCAL_MODEL_ID), true);
  assert.equal(supportsModTranslationLanguage("opus_mt_local", "ja", OPUS_MT_LOCAL_MODEL_ID), false);
  assert.equal(supportsModTranslationLanguage("opus_mt_local", "ja", NLLB_LOCAL_MODEL_ID), true);
  assert.equal(supportsModTranslationLanguage("opus_mt_local", "tlh", NLLB_LOCAL_MODEL_ID), false);
  assert.equal(supportsModTranslationLanguage("plamo_local", "ja"), null);

  assert.deepEqual(
    translationLanguageCodesForProfile(undefined, "opus_mt_local", OPUS_MT_LOCAL_MODEL_ID),
    ["zh-Hans", "zh-Hant"],
  );
  assert.ok(
    translationLanguageCodesForProfile(undefined, "opus_mt_local", NLLB_LOCAL_MODEL_ID).includes("ja"),
  );

  const nllbTargets = targetLanguageCodes(
    { ...switchedOpus, model: NLLB_LOCAL_MODEL_ID },
    ["en"],
    [],
  );
  assert.ok(nllbTargets.includes("zh-Hans"));
  assert.ok(!nllbTargets.includes("en"));
});

test("applyModelDefaults resolves opus_mt_local NLLB fallback and coerces unsupported target language to zh-Hans", () => {
  const settings = {
    asr: { backend: "local_streaming_asr" },
    model_defaults: {
      text: { backend: "api", profile_id: null, model: "" },
      translation: { backend: "opus_mt_local", profile_id: null, model: NLLB_LOCAL_MODEL_ID },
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
  assert.equal(applied.translation.model_selection?.backend, "opus_mt_local");
  assert.equal(applied.translation.model_selection?.model, NLLB_LOCAL_MODEL_ID);
  assert.equal(applied.translation.speaker_targets[0].backend, "opus_mt_local");
  assert.equal(applied.translation.speaker_targets[0].target_language, "zh-Hans");
  assert.equal(applied.translation.speaker_targets[0].thinking_enabled, false);
  assert.equal(applied.translation.microphone_targets[0].target_language, "en");
});

test("translationPromptBackend preserves opus_mt_local and plamo_local while returning api for mixed routes", () => {
  assert.equal(translationPromptBackend([{ backend: "opus_mt_local" }]), "opus_mt_local");
  assert.equal(translationPromptBackend([{ backend: "plamo_local" }]), "plamo_local");
  assert.equal(
    translationPromptBackend([{ backend: "opus_mt_local" }, { backend: "api" }]),
    "api",
  );
  assert.equal(
    translationPromptBackend([{ backend: "opus_mt_local" }, { backend: undefined }]),
    "api",
  );
  assert.equal(translationPromptBackend([]), "plamo_local");
  assert.equal(resolvePromptBackend([{ backend: "opus_mt_local" }]), "opus_mt_local");

  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "opus_mt_local" }])), true);
  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "plamo_local" }])), true);
  assert.equal(!supportsCustomSystemPrompt(translationPromptBackend([{ backend: "opus_mt_local" }, { backend: "api" }])), false);
});
