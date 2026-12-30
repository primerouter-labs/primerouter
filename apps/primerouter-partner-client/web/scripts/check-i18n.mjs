import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import process from "node:process";

const root = process.cwd();
const dictionaryRoot = path.join(root, "src", "i18n", "dic");
const sourceRoot = path.join(root, "src");
const locales = ["en", "zh", "ru"];

const namespaceEntries = await readdir(dictionaryRoot, { withFileTypes: true });
const namespaces = namespaceEntries.filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort();
namespaces.push("apiErrors");
const dictionaries = new Map();
const failures = [];

for (const namespace of namespaces) {
  const localeKeys = new Map();
  for (const locale of locales) {
    const file = namespace === "apiErrors"
      ? path.join(root, "src/i18n/generated", `${locale}.json`)
      : path.join(dictionaryRoot, namespace, `${locale}.json`);
    try {
      const value = JSON.parse(await readFile(file, "utf8"));
      validateInterpolation(value, relative(file));
      localeKeys.set(locale, leafKeys(value));
    } catch (error) {
      failures.push(`${relative(file)}: ${error instanceof Error ? error.message : String(error)}`);
    }
  }
  dictionaries.set(namespace, localeKeys);
  const allKeys = new Set([...localeKeys.values()].flatMap((keys) => [...keys]));
  for (const [locale, keys] of localeKeys) {
    const missing = [...allKeys].filter((key) => !keys.has(key)).sort();
    if (missing.length) failures.push(`${namespace}/${locale}.json is missing: ${missing.join(", ")}`);
  }
}

function validateInterpolation(value, key) {
  if (typeof value === "string" && /(?<!\{)\{[A-Za-z_][A-Za-z0-9_]*\}(?!\})/.test(value)) {
    failures.push(`${key}: use i18next {{name}} interpolation, not {name}`);
  } else if (value && typeof value === "object") {
    for (const [name, child] of Object.entries(value)) validateInterpolation(child, `${key}.${name}`);
  }
}

const sourceFiles = await collectSourceFiles(sourceRoot);
// Serving decisions cross the Relay/client boundary as symbolic codes.
const servingContract = path.join(sourceRoot, "i18n/relay-serving-codes.json");
const errorPresentation = await readFile(path.join(sourceRoot, "domain/partner-web-errors.ts"), "utf8");
const mappedErrorCodes = new Set(
  [...errorPresentation.matchAll(/^\s+(?:\[ACCOUNT_SERVING_REASON_CODE\.([A-Z][A-Z0-9_]+)\]|([A-Z][A-Z0-9_]+)):\s*"/gm)]
    .map((match) => match[1] ?? match[2]),
);
for (const code of Object.keys(JSON.parse(await readFile(path.join(root, "src/i18n/generated/symbols.json"), "utf8")))) mappedErrorCodes.add(code);
const serving = JSON.parse(await readFile(servingContract, "utf8"));
for (const code of serving.codes) {
  if (!mappedErrorCodes.has(code)) failures.push(`Relay serving code ${code} has no client message mapping`);
}
// Runtime presence is independent from credential loading. Keep every Relay state
// and the absence-of-facts presentation translated in every supported locale.
const workerRuntimeSource = await readFile(path.join(sourceRoot, "domain/account-lifecycle.ts"), "utf8");
for (const state of ["ONLINE", "OFFLINE", "GENERATION_STALE"]) {
  if (
    !workerRuntimeSource.includes(`case "${state}":`)
    && !workerRuntimeSource.includes(`case WORKER_RUNTIME_STATE.${state}:`)
  ) {
    failures.push(`Worker runtime state ${state} has no explicit client presentation`);
  }
}
for (const locale of locales) {
  const keys = dictionaries.get("accounts")?.get(locale);
  for (const key of ["tableWorkerRuntimeStatus", "workerRuntimeOnline", "workerRuntimeOffline",
    "workerRuntimeGenerationStale", "workerRuntimeUnknown", "statusRefreshFailed", "workerLoadLoaded",
    "networkRouteCLOSED", "networkRouteOPEN", "networkRouteHALF_OPEN", "networkRouteUnobserved"]) {
    if (!keys?.has(key)) failures.push(`accounts/${locale}.json is missing status key: ${key}`);
  }
}
// Update phases are dynamic translation keys. Require every active/uncertain
// phase even if all dictionaries accidentally omit the same key.
const updateKeys = ["pendingConfirmationTitle", "pendingConfirmationDescription", "refreshPolicy",
  ...["DOWNLOADING", "VERIFYING", "READY_TO_INSTALL", "INSTALLING", "PENDING_CONFIRMATION"]
    .map(phase => `phase.${phase}`)];
for (const locale of locales) {
  const keys = dictionaries.get("update")?.get(locale);
  for (const key of updateKeys) {
    if (!keys?.has(key)) failures.push(`update/${locale}.json is missing update key: ${key}`);
  }
}
const namespacePattern = namespaces.map(escapeRegExp).join("|");
const oldNamespacePattern = new RegExp(`(["'\\x60])((?:${namespacePattern})\\.[A-Za-z][A-Za-z0-9_.]*)\\1`, "g");
const namespacedKeyPattern = new RegExp(`(["'\\x60])((?:${namespacePattern}):[A-Za-z][A-Za-z0-9_.]*)\\1`, "g");

for (const [namespace, localeKeys] of dictionaries) {
  const allKeys = new Set([...localeKeys.values()].flatMap((keys) => [...keys]));
  const pluralBases = new Set(
    [...allKeys]
      .map((key) => key.match(/^(.*)_(?:zero|one|two|few|many|other)$/)?.[1])
      .filter(Boolean)
  );
  for (const base of pluralBases) {
    for (const locale of locales) {
      const keys = localeKeys.get(locale);
      for (const suffix of ["one", "few", "many", "other"]) {
        if (!keys?.has(`${base}_${suffix}`)) {
          failures.push(`${namespace}/${locale}.json is missing plural form: ${base}_${suffix}`);
        }
      }
    }
  }
}

for (const file of sourceFiles) {
  const source = await readFile(file, "utf8");
  for (const match of source.matchAll(oldNamespacePattern)) {
    failures.push(`${relative(file)}:${lineNumber(source, match.index)} uses old namespace key ${match[2]}; use ':' after the namespace`);
  }
  for (const match of source.matchAll(namespacedKeyPattern)) {
    const translationKey = match[2];
    const separator = translationKey.indexOf(":");
    if (separator < 1) continue;
    const namespace = translationKey.slice(0, separator);
    const key = translationKey.slice(separator + 1);
    const localeKeys = dictionaries.get(namespace);
    if (!localeKeys) {
      failures.push(`${relative(file)}:${lineNumber(source, match.index)} uses unknown namespace ${namespace}`);
      continue;
    }
    for (const locale of locales) {
      const keys = localeKeys.get(locale);
      const hasKey = keys?.has(key) || [...keys ?? []].some((candidate) => candidate.startsWith(`${key}_`));
      if (!hasKey) {
        failures.push(`${relative(file)}:${lineNumber(source, match.index)} uses missing ${locale} key ${translationKey}`);
      }
    }
  }
}

if (failures.length) {
  console.error(`i18n validation failed (${failures.length}):`);
  failures.forEach((failure) => console.error(`- ${failure}`));
  process.exit(1);
}

console.log(`i18n validation passed: ${namespaces.length} namespaces, ${locales.length} locales`);

function leafKeys(value, prefix = "") {
  if (!value || typeof value !== "object" || Array.isArray(value)) return new Set([prefix]);
  const keys = new Set();
  for (const [key, child] of Object.entries(value)) {
    for (const leaf of leafKeys(child, prefix ? `${prefix}.${key}` : key)) keys.add(leaf);
  }
  return keys;
}

async function collectSourceFiles(directory) {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...await collectSourceFiles(file));
    else if (/\.(?:ts|tsx)$/.test(entry.name)) files.push(file);
  }
  return files;
}

function lineNumber(source, index = 0) {
  return source.slice(0, index).split("\n").length;
}

function relative(file) {
  return path.relative(root, file);
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}
