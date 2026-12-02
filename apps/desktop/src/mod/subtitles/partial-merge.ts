//! Preserves hybrid/streaming partial translations across plain-text ASR partial updates.

import type { LiveTranscription } from "../../capture/types";

export function mergeLivePartial(
  current: LiveTranscription | undefined,
  partial: LiveTranscription,
): LiveTranscription {
  // 保留同一句已由 OPUS-MT 混血草稿或流式翻译生成的译文，避免下一次纯原文
  // RecognitionPartial 到达时把 translation 抹空造成“一会儿有翻译一会儿没翻译”的闪烁。
  const preservedTranslation = partial.translation?.trim()
    ? partial.translation
    : current?.translation;
  const preservedTargetLanguage = partial.target_language ?? current?.target_language;
  const preservedPreview = partial.conversation_preview
    ? {
        ...partial.conversation_preview,
        translation: partial.conversation_preview.translation?.trim()
          ? partial.conversation_preview.translation
          : (current?.conversation_preview?.translation || preservedTranslation || ""),
      }
    : partial.conversation_preview;
  return {
    ...partial,
    ...(preservedTranslation ? { translation: preservedTranslation } : {}),
    ...(preservedTargetLanguage ? { target_language: preservedTargetLanguage } : {}),
    ...(preservedPreview !== undefined ? { conversation_preview: preservedPreview } : {}),
    received_at: current?.received_at ?? Date.now(),
  };
}
