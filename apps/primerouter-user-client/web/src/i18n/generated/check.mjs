// Generated standalone artifact validation; no private repository/source dependency.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
const directory = path.dirname(fileURLToPath(import.meta.url));
const read = name => JSON.parse(fs.readFileSync(path.join(directory, name), "utf8"));
const manifest = read("manifest.json");
if (manifest.schemaVersion !== 1 || manifest.locales.join(",") !== "en,zh,ru" || !manifest.inputs.length) throw new Error("Invalid error artifact provenance");
for (const input of manifest.inputs) if (!/^[a-f0-9]{40}$/.test(input.revision) || !/^[a-f0-9]{64}$/.test(input.sha256)) throw new Error("Unpinned error manifest");
const expectedFiles = ["catalog.json", "biz-codes.ts", "symbols.json", "web-statuses.json", "resolve-error.ts", "check.mjs", "en.json", "zh.json", "ru.json"];
if (Object.keys(manifest.hashes).sort().join(",") !== expectedFiles.sort().join(",")) throw new Error("Error artifact inventory mismatch");
for (const [name, expected] of Object.entries(manifest.hashes)) {
  const actual = createHash("sha256").update(fs.readFileSync(path.join(directory, name))).digest("hex");
  if (actual !== expected) throw new Error(name + ": stale/modified generated error artifact");
}
const expectedExternal = [
  "../dic/diagnostic/en.json",
  "../dic/diagnostic/ru.json",
  "../dic/diagnostic/zh.json"
];
if (Object.keys(manifest.externalHashes ?? {}).sort().join(",") !== expectedExternal.join(",")) throw new Error("External error resource inventory mismatch");
for (const [name, expected] of Object.entries(manifest.externalHashes ?? {})) {
  const actual = createHash("sha256").update(fs.readFileSync(path.resolve(directory, name))).digest("hex");
  if (actual !== expected) throw new Error(name + ": stale/modified generated presentation resource");
}
const catalog = read("catalog.json"), codes = new Set(catalog.map(error => String(error.bizCode)));
if (codes.size !== catalog.length || manifest.errorCount !== catalog.length) throw new Error("Duplicate/incomplete error catalog");
const verification = manifest.sourceVerification;
if (!verification?.files || !verification.roots || verification.normalization !== "lf") throw new Error("Product declaration provenance is missing");
const sourceRoot = path.resolve(directory, verification.root);
const declarationMarker = function isDeclarationSource(source, file) {
  if (file.endsWith(".kt")) return source.includes("ApiStatus") && source.includes("enum class") || /@\s*(?:[\w.]+\.)?ErrorCatalogParameters\b/.test(source);
  if (!file.endsWith(".rs")) return false;
  return /#\s*\[\s*(?:api_status|error_contract)\b|macro_rules!\s+define_\w*(?:statuses|error_codes)|impl\s+ApiStatus\s+for|const\s+REFERENCES\s*:|const\s+[A-Z][A-Z0-9_]*\s*:\s*&(?:\s*'static)?\s*\[\s*(?:[\w]+::)*ErrorParameterDefinition\s*\]/.test(source);
};
const skip = new Set(["vendor", "target", "node_modules", "generated", "evidence", "tests", "examples", ".git", "dist"]);
function walk(folder) {
  return fs.readdirSync(folder, { withFileTypes: true }).filter(entry => !skip.has(entry.name)).flatMap(entry => entry.isDirectory() ? walk(path.join(folder, entry.name)) : [path.join(folder, entry.name)]);
}
const currentSources = new Map(), symbols = read("symbols.json");
for (const root of verification.roots) for (const file of walk(path.resolve(sourceRoot, root))) {
  const relative = path.relative(sourceRoot, file).split(path.sep).join("/");
  if (["error_codes.rs", "error_messages.rs"].includes(path.basename(file)) || verification.declarationExcludes.some(prefix => relative.startsWith(prefix))) continue;
  if (!/\.(?:rs|kt|ts|tsx|html)$/.test(file) && !verification.browserDeclarations.includes(relative)) continue;
  const content = fs.readFileSync(file, "utf8");
  if (declarationMarker(content, relative) || verification.browserDeclarations.includes(relative) || verification.additionalFiles.includes(relative)) currentSources.set(relative, createHash("sha256").update(content.replace(/\r\n/g, "\n")).digest("hex"));
  if (/\.(?:ts|tsx|html)$/.test(file)) for (const match of content.matchAll(/["']((?:WEB_ERROR_|USER_CLIENT_WEB_|PARTNER_WEB_)[A-Z0-9_]+)["']/g)) {
    if (!Object.hasOwn(symbols, match[1])) throw new Error(relative + ": unregistered browser error " + match[1]);
  }
}
if (currentSources.size !== verification.files.length) throw new Error("Product error declaration inventory changed; export its fixed-revision manifest and regenerate");
for (const source of verification.files) if (currentSources.get(source.path) !== source.sha256) throw new Error(source.path + ": product error declaration changed; export its fixed-revision manifest and regenerate");
for (const locale of manifest.locales) {
  const dictionary = read(locale + ".json");
  if (Object.keys(dictionary).length !== codes.size || Object.keys(dictionary).some(code => !codes.has(code))) throw new Error(locale + ": error coverage mismatch");
  for (const code of codes) if (typeof dictionary[code] !== "string" || !dictionary[code].trim()) throw new Error(locale + ": missing translation " + code);
}
console.log("Generated error artifacts valid: " + codes.size + " errors, " + manifest.locales.length + " languages");
