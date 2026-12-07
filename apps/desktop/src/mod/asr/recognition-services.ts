//! VRCS-mod local streaming ASR & unified recognition provider helpers.

import type {
  ApiProfileView,
  AsrSettings,
  ProviderDefinition,
} from "../../providers/types";
import type { ModelCapabilityTagKey, ModelRatings } from "../shared/ModelCapabilityBadges";

export const LOCAL_STREAMING_RECOGNITION_SOURCE = "local_streaming_asr";
export const LOCAL_MODEL_SERVICE_SOURCE = "local_model_service";

export interface LocalAsrCatalogEntry {
  id: string;
  name: string;
  supportedLanguages: readonly string[];
  defaultLanguage: string;
  manualLanguageRequired: boolean;
  tags: readonly ModelCapabilityTagKey[];
  ratings: ModelRatings;
  descriptionKey: string;
  description: string;
}

export const LOCAL_ASR_CATALOG: readonly LocalAsrCatalogEntry[] = [
  {
    id: "sensevoice_small",
    name: "SenseVoice-Small (INT8)",
    supportedLanguages: ["en", "ja", "zh", "ko", "yue"],
    defaultLanguage: "auto",
    manualLanguageRequired: false,
    tags: ["local", "cpu", "noContext", "multilingual", "balanced"],
    ratings: { accuracy: 3, speed: 5, memory: 5 },
    descriptionKey: "modModels.descriptions.sensevoice_small",
    description: "中/日/韩/粤/英自动免切，纯 CPU 极速低内存，支持滑窗草稿；干净语音表现均衡，嘈杂英语较弱",
  },
  {
    id: "funasr_nano",
    name: "Fun-ASR-Nano-2512 (INT8)",
    supportedLanguages: ["en", "ja", "zh", "yue"],
    defaultLanguage: "auto",
    manualLanguageRequired: false,
    tags: ["local", "cpu", "noContext", "multilingual", "highAccuracy"],
    ratings: { accuracy: 4, speed: 2, memory: 2 },
    descriptionKey: "modModels.descriptions.funasr_nano",
    description: "中/英/日/粤自动免切（不含韩语），标点与口语准确率高；纯 CPU 推理偏慢、内存占用较高",
  },
  {
    id: "parakeet_tdt_en",
    name: "NVIDIA Parakeet-TDT-0.6B-v2 (INT8)",
    supportedLanguages: ["en"],
    defaultLanguage: "en",
    manualLanguageRequired: true,
    tags: ["local", "cpu", "noContext", "enOnly", "highAccuracy"],
    ratings: { accuracy: 5, speed: 4, memory: 3 },
    descriptionKey: "modModels.descriptions.parakeet_tdt_en",
    description: "纯英语本地高精度首选，嘈杂背景与快语速下抗噪出色、标点大小写自然，纯 CPU 运行",
  },
  {
    id: "moonshine_v2_medium",
    name: "Moonshine v2 Medium Streaming",
    supportedLanguages: ["en", "ja", "zh"],
    defaultLanguage: "en",
    manualLanguageRequired: true,
    tags: ["local", "cpu", "noContext", "streaming", "multilingual"],
    ratings: { accuracy: 3, speed: 4, memory: 4 },
    descriptionKey: "modModels.descriptions.moonshine_v2_medium",
    description: "低负载真流式（英 Medium / 日 Small / 中 Tiny），需手动切换语种；日语与干净英语较准，中文偏基础且无标点",
  },
  {
    id: "moonshine_v2_small_en",
    name: "Moonshine v2 Small (EN)",
    supportedLanguages: ["en"],
    defaultLanguage: "en",
    manualLanguageRequired: true,
    tags: ["local", "cpu", "noContext", "streaming", "enOnly"],
    ratings: { accuracy: 3, speed: 5, memory: 5 },
    descriptionKey: "modModels.descriptions.moonshine_v2_small_en",
    description: "纯英语轻量真流式，纯 CPU 低占用、出字快；抗噪与生僻词准确率低于 Parakeet",
  },
  {
    id: "moonshine_v2_small_ja",
    name: "Moonshine v2 Small (JA)",
    supportedLanguages: ["ja"],
    defaultLanguage: "ja",
    manualLanguageRequired: true,
    tags: ["local", "cpu", "noContext", "streaming", "jaOnly"],
    ratings: { accuracy: 4, speed: 5, memory: 5 },
    descriptionKey: "modModels.descriptions.moonshine_v2_small_ja",
    description: "纯日语轻量真流式，日语识别准确率高且内存占用小，输出不含句末标点",
  },
];

export const QWEN_ASR_MODEL_META: Record<
  string,
  {
    tags: readonly ModelCapabilityTagKey[];
    ratings: ModelRatings;
    descriptionKey: string;
  }
> = {
  "qwen3-asr-0.6b-q8_0": {
    tags: ["local", "cpuGpu", "noContext", "multilingual", "highAccuracy"],
    ratings: { accuracy: 4, speed: 3, memory: 2 },
    descriptionKey: "modModels.descriptions.qwen3_asr_0_6b",
  },
  "qwen3-asr-1.7b-q8_0": {
    tags: ["local", "cpuGpu", "noContext", "multilingual", "highAccuracy"],
    ratings: { accuracy: 5, speed: 2, memory: 1 },
    descriptionKey: "modModels.descriptions.qwen3_asr_1_7b",
  },
};

const LOCAL_STREAMING_ENGINE_LABELS: Record<string, string> = Object.fromEntries(
  LOCAL_ASR_CATALOG.map((item) => [item.id, item.name]),
);

export function getLocalAsrCatalogEntry(engine?: string | null): LocalAsrCatalogEntry {
  const found = LOCAL_ASR_CATALOG.find((item) => item.id === engine);
  return found ?? LOCAL_ASR_CATALOG[0];
}

export function isLocalAsrBackend(backend?: string | null): boolean {
  return backend === "qwen_local_managed" || backend === LOCAL_STREAMING_RECOGNITION_SOURCE;
}

export function localStreamingEngineLabel(engine?: string): string {
  if (!engine) return LOCAL_STREAMING_ENGINE_LABELS.sensevoice_small;
  return Object.hasOwn(LOCAL_STREAMING_ENGINE_LABELS, engine)
    ? LOCAL_STREAMING_ENGINE_LABELS[engine]
    : engine;
}

export function modRecognitionSourceValue(asr: AsrSettings): string | null {
  return asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
    ? LOCAL_STREAMING_RECOGNITION_SOURCE
    : null;
}

export function unifiedRecognitionSourceValue(asr: AsrSettings): string {
  return isLocalAsrBackend(asr.backend)
    ? LOCAL_MODEL_SERVICE_SOURCE
    : (asr.active_profile_id ?? "");
}

export function selectModRecognitionProfile(asr: AsrSettings, source: string): AsrSettings | null {
  if (source === LOCAL_MODEL_SERVICE_SOURCE) {
    if (isLocalAsrBackend(asr.backend)) {
      return {
        ...asr,
        active_profile_id: null,
        local_streaming: asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 },
      };
    }
    return {
      ...asr,
      backend: LOCAL_STREAMING_RECOGNITION_SOURCE,
      active_profile_id: null,
      local_streaming: asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 },
    };
  }
  if (source === LOCAL_STREAMING_RECOGNITION_SOURCE) {
    return {
      ...asr,
      backend: LOCAL_STREAMING_RECOGNITION_SOURCE,
      active_profile_id: null,
      local_streaming: asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 },
    };
  }
  return null;
}

export function modRecognitionEngineLabel(asr: AsrSettings): string | null {
  return asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
    ? localStreamingEngineLabel(asr.local_streaming?.engine)
    : null;
}

export function localAsrSupportedLanguages(asr: AsrSettings): readonly string[] | undefined {
  if (asr.backend !== LOCAL_STREAMING_RECOGNITION_SOURCE) return undefined;
  return getLocalAsrCatalogEntry(asr.local_streaming?.engine).supportedLanguages;
}

export function coerceLanguagesForLocalEngine(
  engineId: string,
  currentLanguages: readonly string[],
): string[] {
  const entry = getLocalAsrCatalogEntry(engineId);
  if (entry.supportedLanguages.length === 1) {
    return [entry.supportedLanguages[0]];
  }
  const filtered = currentLanguages.filter((lang) => entry.supportedLanguages.includes(lang));
  if (entry.manualLanguageRequired && filtered.length === 0) {
    return [entry.defaultLanguage];
  }
  return filtered;
}

const NON_CHINESE_LOCAL_ENGINES = new Set([
  "parakeet_tdt_en",
  "moonshine_v2_small_en",
  "moonshine_v2_small_ja",
]);

export function isNonChineseMicrophoneAsr(asr: AsrSettings): boolean {
  const langs = asr.microphone_languages ?? [];
  const hasChinese = langs.some((lang) => lang.trim().toLowerCase().startsWith("zh"));
  if (asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE) {
    const engine = asr.local_streaming?.engine ?? "sensevoice_small";
    return NON_CHINESE_LOCAL_ENGINES.has(engine)
      || (engine === "moonshine_v2_medium" && !hasChinese);
  }
  if (langs.length === 0) return false;
  return !langs.some((lang) => {
    const lower = lang.trim().toLowerCase();
    return lower === "" || lower === "auto" || lower.startsWith("zh");
  });
}

export function summarizeAsrSelection({
  asr,
  apiProfiles,
  providerDefinitions,
  localProviderLabel,
  localStreamingServiceLabel,
  qwenServiceLabel,
  unconfiguredLabel,
}: {
  asr: Pick<AsrSettings, "backend" | "active_profile_id" | "service_settings" | "managed_qwen" | "local_streaming">;
  apiProfiles: ApiProfileView[];
  providerDefinitions: ProviderDefinition[];
  localProviderLabel: string;
  localStreamingServiceLabel: string;
  qwenServiceLabel: string;
  unconfiguredLabel: string;
}): string {
  if (asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE) {
    const modelName = localStreamingEngineLabel(asr.local_streaming?.engine);
    return `${localProviderLabel} · ${localStreamingServiceLabel} · ${modelName}`;
  }
  if (asr.backend === "qwen_local_managed") {
    const modelId = asr.managed_qwen?.package_id || "Qwen3-ASR";
    return `${localProviderLabel} · ${qwenServiceLabel} · ${modelId}`;
  }
  const profile = apiProfiles.find((item) => item.id === asr.active_profile_id);
  if (!profile) return unconfiguredLabel;
  const def = providerDefinitions.find((item) => item.id === profile.provider);
  const service = def?.services.find((item) => item.id === asr.backend);
  const serviceName = service?.display_name ?? asr.backend;
  const modelName = asr.service_settings?.[asr.backend]?.model || service?.models?.[0] || "";
  return [profile.name, serviceName, modelName].filter(Boolean).join(" · ");
}
