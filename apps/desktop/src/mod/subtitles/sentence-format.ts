const ABBREVIATIONS = new Set([
  "mr.", "mrs.", "ms.", "dr.", "prof.", "sr.", "jr.", "st.",
  "vs.", "etc.", "e.g.", "i.e.", "u.s.", "u.k.", "no.", "fig.",
]);

function visualSentenceLen(text: string): number {
  let len = 0;
  for (const ch of text) {
    const code = ch.codePointAt(0) ?? 0;
    len += (code >= 0x3000 && code <= 0x9fff) || (code >= 0xf900 && code <= 0xffef) ? 2 : 1;
  }
  return len;
}

/**
 * 将较长且包含多个句末标点的字幕按句子自动换行排版（CJK 字符按双倍宽计），
 * 避免历史记录或实时流式草稿在视觉上挤成一堵难以阅读的文字墙。
 * 自动保护常见缩写（Mr./Dr./U.S.）、小数（3.5）和省略号（...）。
 */
export function formatReadableSentences(raw: string): string {
  const trimmed = raw.trim();
  if (visualSentenceLen(trimmed) < 84 || trimmed.includes("\n")) {
    return raw;
  }
  const parts: string[] = [];
  let start = 0;
  let i = 0;
  while (i < trimmed.length) {
    const ch = trimmed[i];
    const isCjkEnd = ch === "。" || ch === "？" || ch === "！";
    const isAsciiEnd = ch === "." || ch === "?" || ch === "!";
    if (isCjkEnd || isAsciiEnd) {
      let end = i;
      let dotRun = ch === "." ? 1 : 0;
      while (
        end + 1 < trimmed.length &&
        ".?!。？！\"'”’」』)".includes(trimmed[end + 1])
      ) {
        if (trimmed[end + 1] === ".") dotRun += 1;
        end += 1;
      }
      const next = end + 1 < trimmed.length ? trimmed[end + 1] : "";
      const prev = i > 0 ? trimmed[i - 1] : "";
      const isDecimal = ch === "." && /\d/.test(prev) && /\d/.test(next);
      const isEllipsis = ch === "." && dotRun >= 2;
      const needsSpace = isAsciiEnd && next !== "" && !/\s/.test(next);
      const segment = trimmed.slice(start, end + 1).trim();
      const lastToken = segment.split(/\s+/).at(-1)?.toLowerCase() ?? "";
      const isAbbrev =
        ch === "." &&
        (ABBREVIATIONS.has(lastToken) || /^[a-z]\.$/.test(lastToken));

      if (!isDecimal && !isEllipsis && !needsSpace && !isAbbrev && next !== "") {
        if (segment) parts.push(segment);
        let nextIdx = end + 1;
        while (nextIdx < trimmed.length && /\s/.test(trimmed[nextIdx])) {
          nextIdx += 1;
        }
        start = nextIdx;
        i = nextIdx;
        continue;
      }
      i = end + 1;
      continue;
    }
    i += 1;
  }
  if (start < trimmed.length) {
    const tail = trimmed.slice(start).trim();
    if (tail) parts.push(tail);
  }
  if (parts.length <= 1) return raw;

  const merged: string[] = [];
  for (const part of parts) {
    const prev = merged.at(-1);
    if (prev && (visualSentenceLen(part) < 14 || visualSentenceLen(prev) < 14)) {
      const asciiJoin = /[\x20-\x7e]$/.test(prev) && /^[\x20-\x7e]/.test(part);
      merged[merged.length - 1] = `${prev}${asciiJoin ? " " : ""}${part}`;
    } else {
      merged.push(part);
    }
  }
  return merged.length > 1 ? merged.join("\n") : raw;
}
