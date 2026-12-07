//! Unified descriptor registry for local translation backends (PLaMo / OPUS-MT / NLLB-200).
//! Pure TypeScript (no React/DOM imports) so Node unit tests can import directly.

import type { ApiCapability } from "../../providers/types";
import type { ModelBinding, TranslationBackend } from "../../settings/types";
import type { ModTranslationBackend } from "../types";

export const OPUS_MT_LOCAL_MODEL_ID = "opus-mt-en-zh-ct2-int8";
export const NLLB_LOCAL_MODEL_ID = "nllb-200-distilled-600M-ct2-int8";

export const OPUS_MT_TARGET_LANGUAGE_CODES = ["zh-Hans", "zh-Hant"] as const;

export const NLLB_TRANSLATION_LANGUAGE_CODES = [
  "zh-Hans", "zh-Hant", "en", "ja", "ko", "de", "ru", "fr", "es",
  "it", "pt-BR", "pt-PT", "nl", "pl", "tr", "vi", "th", "id", "ar", "uk", "yue-Hant",
] as const;

export const OPUS_MT_TRANSLATION_LANGUAGE_CODES = NLLB_TRANSLATION_LANGUAGE_CODES;

export interface LocalTranslationBackendDescriptor {
  id: Exclude<TranslationBackend, "api">;
  modelId: string;
  label: string;
  cardTitle: string;
  cardNoteKey?: string;
  icon: "cpu" | "zap" | "languages";
  needsLlamaRuntime: boolean;
  supportsPromptEnhancement: boolean;
  supportsCustomSystemPrompt: boolean;
  languages: readonly string[] | null;
  defaultTargetLanguage: string;
}

const OPUS_MT_TARGET_SET = new Set<string>(OPUS_MT_TARGET_LANGUAGE_CODES);
const NLLB_LANGUAGE_SET = new Set<string>(NLLB_TRANSLATION_LANGUAGE_CODES);

export const LOCAL_TRANSLATION_BACKENDS: Record<
  Exclude<TranslationBackend, "api">,
  LocalTranslationBackendDescriptor
> = {
  plamo_local: {
    id: "plamo_local",
    modelId: "plamo-3-translate-0.8b-q4_k_m",
    label: "PLaMo 3 Translate 0.8B",
    cardTitle: "PLaMo 3 Translate 0.8B · CPU",
    icon: "cpu",
    needsLlamaRuntime: true,
    supportsPromptEnhancement: true,
    supportsCustomSystemPrompt: false,
    languages: null, // Uses upstream PLAMO_TRANSLATION_LANGUAGE_CODES
    defaultTargetLanguage: "en",
  },
  opus_mt_local: {
    id: "opus_mt_local",
    modelId: OPUS_MT_LOCAL_MODEL_ID,
    label: "OPUS-MT / NLLB-200 (CPU)",
    cardTitle: "OPUS-MT / NLLB-200 INT8 · CPU (0 VRAM)",
    cardNoteKey: "settings.translation.opusLocalModelNote",
    icon: "zap",
    needsLlamaRuntime: false,
    supportsPromptEnhancement: false,
    supportsCustomSystemPrompt: false,
    languages: NLLB_TRANSLATION_LANGUAGE_CODES,
    defaultTargetLanguage: "zh-Hans",
  },
};

export const TRANSLATION_BACKEND_ORDER: readonly TranslationBackend[] = [
  "api",
  "opus_mt_local",
  "plamo_local",
];

export const MOD_PREFERRED_TRANSLATION_MODELS: Record<string, readonly string[]> = {
  alibaba_cloud: ["qwen-mt-flash", "qwen3.6-flash", "qwen-mt-lite", "qwen-mt-plus", "qwen3.7-plus", "qwen3.7-max"],
  tencent_tokenhub: ["hy-mt2-lite", "hy-mt2-pro", "hy-mt2-plus"],
};

export function isLocalTranslationBackend(
  backend?: string | null,
): backend is Exclude<TranslationBackend, "api"> {
  return Boolean(backend && Object.hasOwn(LOCAL_TRANSLATION_BACKENDS, backend));
}

export function isModLocalTranslationBackend(
  backend?: string | null,
): backend is ModTranslationBackend {
  return backend === "opus_mt_local";
}

export function getLocalTranslationBackend(
  backend?: string | null,
): LocalTranslationBackendDescriptor | null {
  return isLocalTranslationBackend(backend) ? LOCAL_TRANSLATION_BACKENDS[backend] : null;
}

export function localBackendModelId(backend?: string | null): string | null {
  return getLocalTranslationBackend(backend)?.modelId ?? null;
}

export function isValidLocalBackendModel(
  backend?: string | null,
  model?: string | null,
): boolean {
  if (backend === "plamo_local") {
    return model === LOCAL_TRANSLATION_BACKENDS.plamo_local.modelId;
  }
  if (backend === "opus_mt_local") {
    return model === OPUS_MT_LOCAL_MODEL_ID || model === NLLB_LOCAL_MODEL_ID;
  }
  return false;
}

export function localBackendLabel(
  backend?: string | null,
  model?: string | null,
): string | null {
  if (backend === "opus_mt_local") {
    if (model === NLLB_LOCAL_MODEL_ID) return "NLLB-200 Distilled 600M (CPU)";
    if (model === OPUS_MT_LOCAL_MODEL_ID) return "OPUS-MT (en→zh · CPU)";
  }
  return getLocalTranslationBackend(backend)?.label ?? null;
}

export function localBackendNeedsLlama(backend?: string | null): boolean {
  return getLocalTranslationBackend(backend)?.needsLlamaRuntime ?? false;
}

export function supportsPromptEnhancementBackend(backend?: string | null): boolean {
  const spec = getLocalTranslationBackend(backend);
  return spec ? spec.supportsPromptEnhancement : true;
}

export function supportsCustomSystemPrompt(backend?: string | null): boolean {
  const spec = getLocalTranslationBackend(backend);
  return spec ? spec.supportsCustomSystemPrompt : true;
}

export function modTranslationLanguagesForBackend(
  backend?: string | null,
  model?: string | null,
): string[] | null {
  if (!isModLocalTranslationBackend(backend)) return null;
  if (model === OPUS_MT_LOCAL_MODEL_ID) {
    return [...OPUS_MT_TARGET_LANGUAGE_CODES];
  }
  return [...NLLB_TRANSLATION_LANGUAGE_CODES];
}

export function supportsModTranslationLanguage(
  backend: string | null | undefined,
  code: string,
  model?: string | null,
): boolean | null {
  if (backend === "opus_mt_local") {
    if (model === OPUS_MT_LOCAL_MODEL_ID) {
      return OPUS_MT_TARGET_SET.has(code);
    }
    return NLLB_LANGUAGE_SET.has(code);
  }
  return null;
}

export function defaultTargetLanguageForBackend(backend?: string | null): string {
  return getLocalTranslationBackend(backend)?.defaultTargetLanguage ?? "en";
}

export function isLocalTranslationSelection(
  capability: ApiCapability,
  backend?: string | null,
): boolean {
  return capability === "text_translation" && isLocalTranslationBackend(backend);
}

export function isModelBindingConfigured(
  capability: ApiCapability,
  binding: Pick<ModelBinding, "backend" | "profile_id">,
): boolean {
  return Boolean(binding.profile_id) || isLocalTranslationSelection(capability, binding.backend);
}

export function resolvePromptBackend(
  routes: Pick<ModelBinding, "backend">[],
): TranslationBackend {
  if (routes.some((route) => !isLocalTranslationBackend(route.backend))) {
    return "api";
  }
  return routes[0]?.backend ?? "plamo_local";
}
