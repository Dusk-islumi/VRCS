type TranslationDict = Record<string, unknown>;

const modLocaleLoaders = typeof import.meta.glob === "function"
  ? (import.meta.glob("./locales/*.json", {
      import: "default",
    }) as Record<string, () => Promise<TranslationDict>>)
  : {};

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

export async function loadModLocaleTranslation(
  locale: string,
): Promise<TranslationDict | null> {
  const loader = modLocaleLoaders[`./locales/${locale}.json`];
  if (!loader) return null;
  return loader();
}

export async function mergeModLocaleTranslation(
  locale: string,
  base: TranslationDict,
): Promise<TranslationDict> {
  const patch = await loadModLocaleTranslation(locale);
  if (!patch) return base;
  return deepMergeTranslations(base, patch);
}
