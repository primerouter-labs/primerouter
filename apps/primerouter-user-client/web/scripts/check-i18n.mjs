import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import process from "node:process";

const root = process.cwd();
const dictionaryRoot = path.join(root, "src", "i18n", "dic");
const locales = ["en", "zh", "ru"];
const failures = [];
const namespaces = (await readdir(dictionaryRoot, { withFileTypes: true }))
  .filter((entry) => entry.isDirectory())
  .map((entry) => entry.name)
  .sort();
const dictionaries = new Map();

for (const namespace of namespaces) {
  const localeKeys = new Map();
  for (const locale of locales) {
    const file = path.join(dictionaryRoot, namespace, `${locale}.json`);
    try {
      localeKeys.set(locale, leafKeys(JSON.parse(await readFile(file, "utf8"))));
    } catch (error) {
      failures.push(`${path.relative(root, file)}: ${error instanceof Error ? error.message : String(error)}`);
    }
  }
  dictionaries.set(namespace, localeKeys);
  const allKeys = new Set([...localeKeys.values()].flatMap((keys) => [...keys]));
  for (const [locale, keys] of localeKeys) {
    const missing = [...allKeys].filter((key) => !keys.has(key));
    if (missing.length) failures.push(`${namespace}/${locale}.json is missing: ${missing.join(", ")}`);
  }
}

for (const file of await sourceFiles(path.join(root, "src"))) {
  const source = await readFile(file, "utf8");
  for (const match of source.matchAll(/(["'`])((?:app|common|content|usage|diagnostic):[A-Za-z][A-Za-z0-9_.]*)\1/g)) {
    const [namespace, key] = match[2].split(":", 2);
    for (const locale of locales) {
      if (!dictionaries.get(namespace)?.get(locale)?.has(key)) {
        failures.push(`${path.relative(root, file)} uses missing ${locale} key ${match[2]}`);
      }
    }
  }
}

// Update phases are dynamic translation keys; cross-locale parity alone cannot
// detect a key missing from every language.
const updateKeys = ["settings.pendingConfirmationTitle", "settings.pendingConfirmationDescription", "settings.refreshPolicy",
  "notices.updateInstalling", "notices.updateCompleted",
  ...["DOWNLOADING", "VERIFYING", "READY_TO_INSTALL", "INSTALLING", "PENDING_CONFIRMATION"]
    .map(phase => `settings.phase.${phase}`)];
for (const locale of locales) {
  const keys = dictionaries.get("app")?.get(locale);
  for (const key of updateKeys) {
    if (!keys?.has(key)) failures.push(`app/${locale}.json is missing update key: ${key}`);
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

async function sourceFiles(directory) {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...await sourceFiles(file));
    else if (/\.(?:ts|tsx)$/.test(entry.name)) files.push(file);
  }
  return files;
}
