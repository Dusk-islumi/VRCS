import type { SettingsCategory } from "../../settings/settings-types";
import type { FeatureSettings } from "../../settings/types";

const STORAGE_KEY = "vrcs.settingsTabOrder";

export type ModSettingsCategory =
  | "audio"
  | "recognition"
  | "translation"
  | "vr_overlay"
  | "vision"
  | "connections"
  | "api"
  | "system";

export const DEFAULT_MOD_SETTINGS_TAB_ORDER: readonly ModSettingsCategory[] = [
  "audio",
  "recognition",
  "translation",
  "vr_overlay",
  "vision",
  "connections",
  "api",
  "system",
];

const VALID_MOD_SETTINGS_CATEGORIES = new Set<string>(DEFAULT_MOD_SETTINGS_TAB_ORDER);

export function isModSettingsCategory(value: unknown): value is ModSettingsCategory {
  return typeof value === "string" && VALID_MOD_SETTINGS_CATEGORIES.has(value);
}

export function parseModSettingsTabOrder(raw: string | null): ModSettingsCategory[] {
  try {
    const stored: unknown = JSON.parse(raw ?? "null");
    const saved = Array.isArray(stored)
      ? stored.filter((id): id is ModSettingsCategory => isModSettingsCategory(id))
      : [];
    return [...new Set([...saved, ...DEFAULT_MOD_SETTINGS_TAB_ORDER])];
  } catch {
    return [...DEFAULT_MOD_SETTINGS_TAB_ORDER];
  }
}

export function readModSettingsTabOrder(): ModSettingsCategory[] {
  try {
    return parseModSettingsTabOrder(window.localStorage.getItem(STORAGE_KEY));
  } catch {
    return [...DEFAULT_MOD_SETTINGS_TAB_ORDER];
  }
}

export function saveModSettingsTabOrder(order: readonly ModSettingsCategory[]): void {
  try {
    const sanitized = [...new Set([
      ...order.filter((id): id is ModSettingsCategory => isModSettingsCategory(id)),
      ...DEFAULT_MOD_SETTINGS_TAB_ORDER,
    ])];
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(sanitized));
  } catch {
    // Keep the current order when local storage is unavailable.
  }
}

export function moveModSettingsTab(
  order: ModSettingsCategory[],
  category: ModSettingsCategory,
  target: ModSettingsCategory,
): ModSettingsCategory[] {
  const from = order.indexOf(category);
  const to = order.indexOf(target);
  if (from < 0 || to < 0 || from === to) return order;
  const next = [...order];
  next.splice(from, 1);
  next.splice(to, 0, category);
  return next;
}

export function visibleModSettingsCategories(features: FeatureSettings): ModSettingsCategory[] {
  const categories: ModSettingsCategory[] = ["audio", "recognition", "translation"];
  if (features.vr_overlay) categories.push("vr_overlay");
  if (features.ocr || features.visual_question_answering) categories.push("vision");
  categories.push("connections", "api", "system");
  return categories;
}

export type ModSettingsNavigationResolution =
  | { kind: "category"; category: ModSettingsCategory; expandAbout?: boolean }
  | { kind: "redirect_glossary"; fallback: ModSettingsCategory }
  | { kind: "redirect_learning"; fallback: ModSettingsCategory };

export function resolveModSettingsTarget(
  requested: SettingsCategory | string | null | undefined,
  features: FeatureSettings,
): ModSettingsNavigationResolution {
  const visible = visibleModSettingsCategories(features);
  const fallback: ModSettingsCategory = visible.includes("system")
    ? "system"
    : (visible[0] ?? "system");

  if (requested === "glossary") {
    return { kind: "redirect_glossary", fallback };
  }
  if (requested === "learning") {
    return { kind: "redirect_learning", fallback };
  }
  if (requested === "about") {
    return { kind: "category", category: fallback, expandAbout: true };
  }

  const normalized = requested === "ocr" ? "vision" : requested;
  if (isModSettingsCategory(normalized) && visible.includes(normalized)) {
    return { kind: "category", category: normalized };
  }
  return { kind: "category", category: fallback };
}

export function resolveModSettingsCategory(
  requested: SettingsCategory | string | null | undefined,
  features: FeatureSettings,
): ModSettingsCategory {
  const resolved = resolveModSettingsTarget(requested, features);
  return resolved.kind === "category" ? resolved.category : resolved.fallback;
}
