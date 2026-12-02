import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const scriptDirectory = dirname(fileURLToPath(import.meta.url));
const defaultRepositoryRoot = join(scriptDirectory, "..");

function readJson(path, errors) {
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch (error) {
    errors.push(`${path}: invalid JSON (${error.message})`);
    return null;
  }
}

function flattenStrings(value, prefix = "", output = new Map(), errors = [], file = "") {
  if (typeof value === "string") {
    output.set(prefix, value);
    return output;
  }
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    errors.push(`${file}:${prefix || "root"} must be an object or string`);
    return output;
  }
  for (const [key, child] of Object.entries(value)) {
    flattenStrings(child, prefix ? `${prefix}.${key}` : key, output, errors, file);
  }
  return output;
}

function placeholders(value) {
  return [...value.matchAll(/\{\{\s*([^},\s]+)[^}]*\}\}/g)]
    .map((match) => match[1])
    .sort();
}

function arraysEqual(left, right) {
  return left.length === right.length && left.every((value, index) => value === right[index]);
}

function properPrefixes(key) {
  const prefixes = [];
  let idx = key.indexOf(".");
  while (idx !== -1) {
    prefixes.push(key.slice(0, idx));
    idx = key.indexOf(".", idx + 1);
  }
  return prefixes;
}

export function findTranslationKeyCollisions(upstreamKeys, modKeys) {
  const upstreamSet = new Set(upstreamKeys);
  const upstreamBranches = new Set();
  for (const key of upstreamSet) {
    for (const prefix of properPrefixes(key)) {
      upstreamBranches.add(prefix);
    }
  }
  const collisions = [];
  for (const modKey of modKeys) {
    if (upstreamSet.has(modKey)) {
      collisions.push(`mod key ${modKey} collides with an upstream translation key`);
      continue;
    }
    if (upstreamBranches.has(modKey)) {
      collisions.push(`mod leaf key ${modKey} collides with an upstream object branch`);
      continue;
    }
    for (const prefix of properPrefixes(modKey)) {
      if (upstreamSet.has(prefix)) {
        collisions.push(`mod key ${modKey} nests under upstream leaf key ${prefix}`);
        break;
      }
    }
  }
  return collisions;
}

export function validateModLocalization(repositoryRoot = defaultRepositoryRoot) {
  const errors = [];
  const upstreamDir = join(repositoryRoot, "apps", "desktop", "src", "i18n", "locales");
  const modDir = join(repositoryRoot, "apps", "desktop", "src", "mod", "i18n", "locales");

  const upstreamFiles = readdirSync(upstreamDir)
    .filter((filename) => filename.endsWith(".json"))
    .sort();
  const modFiles = readdirSync(modDir)
    .filter((filename) => filename.endsWith(".json"))
    .sort();

  for (const filename of upstreamFiles) {
    if (!modFiles.includes(filename)) {
      errors.push(`apps/desktop/src/mod/i18n/locales/${filename}: missing mod locale file`);
    }
  }
  for (const filename of modFiles) {
    if (!upstreamFiles.includes(filename)) {
      errors.push(`apps/desktop/src/mod/i18n/locales/${filename}: unknown mod locale not in upstream locales`);
    }
  }

  const resources = [];
  for (const filename of modFiles) {
    const path = join(modDir, filename);
    const data = readJson(path, errors);
    if (!data || typeof data !== "object" || Array.isArray(data)) {
      if (data !== null) errors.push(`${relative(repositoryRoot, path).replaceAll("\\", "/")}: root must be an object`);
      continue;
    }
    const label = relative(repositoryRoot, path).replaceAll("\\", "/");
    const locale = filename.replace(/\.json$/, "");
    const strings = flattenStrings(data, "", new Map(), errors, label);
    resources.push({ label, locale, strings });

    // Ensure mod keys do not collide with upstream keys (exact or parent/child prefix)
    const upstreamPath = join(upstreamDir, filename);
    if (upstreamFiles.includes(filename)) {
      const upstream = readJson(upstreamPath, errors);
      if (upstream?.translation) {
        const upstreamStrings = flattenStrings(upstream.translation, "", new Map(), [], filename);
        for (const collision of findTranslationKeyCollisions(upstreamStrings.keys(), strings.keys())) {
          errors.push(`${label}: ${collision}`);
        }
      }
    }
  }

  const reference = resources.find((resource) => resource.locale === "en-US");
  if (!reference) {
    errors.push("The required en-US mod reference locale is missing");
    return errors;
  }

  const referenceKeys = [...reference.strings.keys()].sort();
  for (const resource of resources) {
    const keys = [...resource.strings.keys()].sort();
    const missing = referenceKeys.filter((key) => !resource.strings.has(key));
    const extra = keys.filter((key) => !reference.strings.has(key));
    for (const key of missing) errors.push(`${resource.label}: missing mod translation key ${key}`);
    for (const key of extra) errors.push(`${resource.label}: unknown mod translation key ${key}`);
    for (const key of referenceKeys) {
      const value = resource.strings.get(key);
      if (value !== undefined && !value.trim()) {
        errors.push(`${resource.label}: ${key} must not be empty`);
      }
      if (
        value !== undefined
        && !arraysEqual(placeholders(value), placeholders(reference.strings.get(key)))
      ) {
        errors.push(`${resource.label}: ${key} has different interpolation variables`);
      }
    }
  }

  return errors;
}

function run() {
  const errors = validateModLocalization();
  if (errors.length) {
    console.error(`Mod localization validation failed with ${errors.length} error(s):`);
    for (const error of errors) console.error(`- ${error}`);
    process.exitCode = 1;
    return;
  }
  const count = readdirSync(
    join(defaultRepositoryRoot, "apps", "desktop", "src", "mod", "i18n", "locales"),
  ).filter((filename) => filename.endsWith(".json")).length;
  console.log(`Mod localization validation passed for ${count} locale(s).`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) run();
