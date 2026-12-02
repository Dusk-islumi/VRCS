export type TranslationDict = Record<string, unknown>;

export function deepMergeTranslations(
  base: TranslationDict,
  patch: TranslationDict,
): TranslationDict {
  const merged: TranslationDict = { ...base };
  for (const [key, value] of Object.entries(patch)) {
    const existing = merged[key];
    if (
      value !== null
      && typeof value === "object"
      && !Array.isArray(value)
      && existing !== null
      && typeof existing === "object"
      && !Array.isArray(existing)
    ) {
      merged[key] = deepMergeTranslations(
        existing as TranslationDict,
        value as TranslationDict,
      );
    } else {
      merged[key] = value;
    }
  }
  return merged;
}
