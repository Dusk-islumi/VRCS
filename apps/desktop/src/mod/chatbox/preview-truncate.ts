import { isValidChatboxCustomFormat, type ChatboxDraft } from "../../chatbox/chatbox";
import type {
  ChatboxMessageFormat,
  ChatboxPreview,
  ChatboxSendMode,
} from "../../chatbox/types";

function compactText(value: string): string {
  return value.replace(/[\u0000-\u001f\u007f-\u009f]+/g, " ").trim().replace(/\s+/g, " ");
}

function truncateChars(value: string, limit: number): string {
  const chars = [...value];
  if (chars.length <= limit) return value;
  if (limit <= 0) return "";
  return `${chars.slice(0, limit - 1).join("")}…`;
}

function resolveBilingualTemplate(
  messageFormat: ChatboxMessageFormat,
  customFormat: string | null | undefined,
): string {
  if (messageFormat === "translation_newline_original") {
    return "{translation}\n{original}";
  }
  if (messageFormat === "slash_separated") {
    return "{original} / {translation}";
  }
  if (messageFormat === "custom") {
    return customFormat ?? "";
  }
  return "{original}\n{translation}";
}

function renderTemplate(template: string, original: string, translation: string): string {
  return template.replace(
    /\{original\}|\{translation\}/g,
    (token) => (token === "{original}" ? original : translation),
  );
}

/**
 * Mirrors `truncate_bilingual` in `core/src/chatbox.rs`.
 */
function truncateBilingual(
  template: string,
  original: string,
  translation: string,
  limit: number,
): string | null {
  const fixed = [...template.replace("{original}", "").replace("{translation}", "")].length;
  if (fixed >= limit) return null;

  const available = limit - fixed;
  const originalLength = [...original].length;
  const translationLength = [...translation].length;
  let originalBudget = Math.floor(available / 2);
  let translationBudget = available - originalBudget;

  if (originalLength < originalBudget) {
    translationBudget += originalBudget - originalLength;
    originalBudget = originalLength;
  } else if (translationLength < translationBudget) {
    originalBudget += translationBudget - translationLength;
    translationBudget = translationLength;
  }

  return renderTemplate(
    template,
    truncateChars(original, originalBudget),
    truncateChars(translation, translationBudget),
  );
}

/**
 * Mirrors `core/src/chatbox.rs` smart truncation locally when `previewChatboxLocally`
 * reports `truncated: true` with an un-truncated `char_count > limit`.
 * Preserves `limit`, `over_limit`, `truncated`, and `sendable` flags verbatim.
 */
export function applyLocalSmartTruncatePreview(
  preview: ChatboxPreview,
  draft: Pick<ChatboxDraft, "original" | "translation" | "send_mode" | "message_format" | "custom_format">,
  options?: {
    messageFormat?: ChatboxMessageFormat;
    customFormat?: string | null;
  },
): ChatboxPreview {
  if (!preview.truncated || preview.limit === null || preview.char_count <= preview.limit) {
    return preview;
  }

  const limit = preview.limit;
  const sendMode: ChatboxSendMode = draft.send_mode;
  const original = compactText(draft.original);
  const translation = compactText(draft.translation ?? "");

  let truncatedText: string | null;
  if (sendMode === "original") {
    truncatedText = truncateChars(original, limit);
  } else if (sendMode === "translation") {
    truncatedText = truncateChars(translation, limit);
  } else {
    const messageFormat = options?.messageFormat ?? draft.message_format;
    const customFormat = messageFormat === "custom"
      ? (options?.customFormat !== undefined ? options.customFormat : draft.custom_format)
      : null;
    const template = resolveBilingualTemplate(messageFormat, customFormat);
    if (messageFormat === "custom" && !isValidChatboxCustomFormat(template)) {
      return preview;
    }
    truncatedText = truncateBilingual(template, original, translation, limit);
  }

  if (truncatedText === null) {
    return preview;
  }

  return {
    ...preview,
    text: truncatedText,
    char_count: [...truncatedText].length,
  };
}
