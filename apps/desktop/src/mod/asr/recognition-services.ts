//! VRCS-mod local streaming ASR helpers extracted from `providers/recognition-services.ts`.

import type { AsrSettings } from "../../providers/types";

export const LOCAL_STREAMING_RECOGNITION_SOURCE = "local_streaming_asr";

const LOCAL_STREAMING_ENGINE_LABELS: Record<string, string> = {
  sensevoice_small: "SenseVoice-Small (INT8)",
  funasr_nano: "Fun-ASR-Nano-2512 (INT8)",
  parakeet_tdt_en: "NVIDIA Parakeet-TDT-0.6B-v2",
  parakeet_tdt_v3_eu: "NVIDIA Parakeet-TDT-0.6B-v3 (25欧洲语种)",
  moonshine_v2_medium: "Moonshine v2 Medium Streaming",
  moonshine_v2_small_en: "Moonshine v2 Small (EN)",
  moonshine_v2_small_ja: "Moonshine v2 Small (JA)",
};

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

export function selectModRecognitionProfile(asr: AsrSettings, source: string): AsrSettings | null {
  if (source !== LOCAL_STREAMING_RECOGNITION_SOURCE) return null;
  return {
    ...asr,
    backend: LOCAL_STREAMING_RECOGNITION_SOURCE,
    active_profile_id: null,
    local_streaming: asr.local_streaming ?? { engine: "sensevoice_small", threads: 6 },
  };
}

export function modRecognitionEngineLabel(asr: AsrSettings): string | null {
  return asr.backend === LOCAL_STREAMING_RECOGNITION_SOURCE
    ? localStreamingEngineLabel(asr.local_streaming?.engine)
    : null;
}
