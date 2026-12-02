import { deepMergeTranslations, type TranslationDict } from "./merge";

export { deepMergeTranslations, type TranslationDict };

const modLocaleLoaders = import.meta.glob("./locales/*.json", {
  import: "default",
}) as Record<string, () => Promise<TranslationDict>>;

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
