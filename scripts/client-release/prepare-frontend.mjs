#!/usr/bin/env node
import { createHash } from "node:crypto";
import {
  existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, realpathSync,
  renameSync, rmSync, statSync, writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const helper = fileURLToPath(import.meta.url);
const workspace = realpathSync(path.resolve(path.dirname(helper), "../.."));
const [product, mode = "build", ...extra] = process.argv.slice(2);
const clients = { USER_CLIENT: "primerouter-user-client", PARTNER_CLIENT: "primerouter-partner-client" };
if (!Object.hasOwn(clients, product) || !["build", "build:debug"].includes(mode) || extra.length) {
  throw new Error("usage: node prepare-frontend.mjs <USER_CLIENT|PARTNER_CLIENT> [build|build:debug]");
}
const web = realpathSync(path.join(workspace, "apps", clients[product], "web"));
const modules = path.join(web, "node_modules");
const dist = path.join(web, "dist");
const stateFile = path.join(modules, ".cache/primerouter-client-release.json");
const lock = path.join(workspace, ".dev/client-release", `${product}.lock`);
const digest = (value) => createHash("sha256").update(value).digest("hex");
const log = (message) => console.log(`[prepare-frontend:${product}] ${message}`);

function npm(args, capture = false) {
  // Only fixed arguments reach the Windows command shell; paths use cwd.
  const result = spawnSync(process.platform === "win32" ? "npm.cmd" : "npm", args, {
    cwd: web, shell: process.platform === "win32", encoding: "utf8",
    stdio: capture ? ["ignore", "pipe", "pipe"] : "inherit",
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`npm ${args.join(" ")} failed (${result.status})${capture ? `: ${result.stderr}` : ""}`);
  return capture ? result.stdout.trim() : undefined;
}

function readState() {
  try {
    const state = JSON.parse(readFileSync(stateFile, "utf8"));
    return state && typeof state === "object" && !Array.isArray(state) ? state : {};
  } catch (error) {
    if (error.code === "ENOENT" || error instanceof SyntaxError) return {};
    throw error;
  }
}

function saveState(state) {
  mkdirSync(path.dirname(stateFile), { recursive: true });
  const temporary = `${stateFile}.${process.pid}.tmp`;
  writeFileSync(temporary, JSON.stringify(state));
  renameSync(temporary, stateFile);
}

function fileHash(file) {
  return existsSync(file) ? digest(readFileSync(file)) : null;
}

function treeHash(root, excluded = new Set()) {
  const hash = createHash("sha256");
  function visit(file, relative, ancestors) {
    const real = realpathSync(file);
    const info = statSync(file);
    hash.update(JSON.stringify([relative, info.isDirectory() ? "directory" : "file"]));
    if (info.isDirectory()) {
      if (ancestors.has(real)) throw new Error(`Cyclic frontend input: ${file}`);
      const parents = new Set([...ancestors, real]);
      for (const name of readdirSync(file).sort()) {
        if (!excluded.has(name)) visit(path.join(file, name), `${relative}/${name}`, parents);
      }
    } else if (info.isFile()) {
      hash.update(digest(readFileSync(file)));
    } else {
      throw new Error(`Unsupported frontend input: ${file}`);
    }
  }
  visit(root, ".", new Set());
  return hash.digest("hex");
}

mkdirSync(path.dirname(lock), { recursive: true });
const lockDeadline = performance.now() + 10 * 60 * 1000;
const lockWait = new Int32Array(new SharedArrayBuffer(4));
let waitingLogged = false;
for (;;) {
  try {
    mkdirSync(lock);
    break;
  } catch (error) {
    if (error.code !== "EEXIST") throw error;
    if (!waitingLogged) {
      log(`Waiting up to 10 minutes for frontend preparation: ${lock}`);
      waitingLogged = true;
    }
    const remaining = lockDeadline - performance.now();
    if (remaining <= 0) {
      throw new Error(`Timed out waiting for frontend lock: ${lock}; it may be stale. The lock was not removed. Inspect ${path.join(lock, "owner.json")} and remove only after confirming no build is running`);
    }
    Atomics.wait(lockWait, 0, 0, Math.min(1000, remaining));
  }
}
try {
  writeFileSync(path.join(lock, "owner.json"), JSON.stringify({ pid: process.pid, host: os.hostname() }));
  if (existsSync(modules) && lstatSync(modules).isSymbolicLink()) {
    throw new Error("Shared/symlinked node_modules is unsupported; use dependencies local to this frontend");
  }
  const runtime = {
    workspace, web, platform: process.platform, arch: process.arch, os: os.release(),
    node: process.version, abi: process.versions.modules, executable: realpathSync(process.execPath),
    libc: process.platform === "linux" ? process.report.getReport().header.glibcVersionRuntime ?? "non-glibc" : null,
    npm: npm(["--version"], true), helper: fileHash(helper),
    // Hash configuration only: registry credentials never enter the saved state.
    config: digest(npm(["config", "list", "--json", "--include=dev"], true)),
    installEnvironment: {
      nodeOptions: process.env.NODE_OPTIONS ?? null,
      // esbuild's postinstall embeds this override in its installed JS files.
      esbuildBinaryPath: process.env.ESBUILD_BINARY_PATH ?? null,
      esbuildBinary: process.env.ESBUILD_BINARY_PATH ? fileHash(path.resolve(web, process.env.ESBUILD_BINARY_PATH)) : null,
    },
  };
  function dependenciesHash() {
    return digest(JSON.stringify({
      runtime, package: fileHash(path.join(web, "package.json")),
      lock: digest(readFileSync(path.join(web, "package-lock.json"))),
    }));
  }
  let state = readState();
  const dependencies = dependenciesHash();
  const installedLock = () => fileHash(path.join(modules, ".package-lock.json"));
  const toolsPresent = () => ["vite/bin/vite.js", "typescript/bin/tsc"].every((file) => existsSync(path.join(modules, file)));
  if (state.dependencies !== dependencies || !installedLock() || state.installedLock !== installedLock() || !toolsPresent()) {
    rmSync(stateFile, { force: true });
    log("Preparing dependencies with npm ci.");
    npm(["ci", "--include=dev"]);
    if (dependenciesHash() !== dependencies || !installedLock() || !toolsPresent()) {
      throw new Error("Dependency inputs changed or npm ci did not prepare the required build tools");
    }
    state = { dependencies, installedLock: installedLock() };
    saveState(state);
  } else {
    log("Dependencies match this workspace and host.");
  }
  const environment = Object.fromEntries(Object.entries(process.env)
    .filter(([name]) => /^(VITE_|TAURI_|NODE_|NPM_CONFIG_|npm_config_|BROWSERSLIST_)/.test(name) || ["NODE_ENV", "BROWSERSLIST", "SOURCE_DATE_EPOCH", "TZ", "LANG", "LC_ALL"].includes(name))
    .sort(([left], [right]) => left.localeCompare(right)));
  function inputsHash() {
    return digest(JSON.stringify({
      dependencies, mode, environment,
      sources: treeHash(web, new Set(["node_modules", "dist", ".git", "gen"])),
      // The browser renderer is compiled from the same Rust sources as Desktop.
      agentConfig: product === "USER_CLIENT" ? [
        treeHash(path.join(workspace, "apps/primerouter-user-desktop/web-config"), new Set(["target"])),
        fileHash(path.join(workspace, "apps/primerouter-user-desktop/src/browser_config.rs")),
        fileHash(path.join(workspace, "apps/primerouter-user-desktop/src/browser_files.rs")),
        fileHash(path.join(workspace, "apps/primerouter-user-desktop/src/application/tool_config.rs")),
        treeHash(path.join(workspace, "apps/primerouter-user-desktop/src/application/tool_config")),
        fileHash(path.join(workspace, "apps/primerouter-user-desktop/src/ports/tool_config.rs")),
        fileHash(path.join(workspace, "apps/primerouter-user-desktop/src/domain/tool_config.rs")),
        treeHash(path.join(workspace, "apps/primerouter-user-desktop/src/domain/tool_config")),
        treeHash(path.join(workspace, "crates/primerouter-error-contract")),
        treeHash(path.join(workspace, "crates/primerouter-error-derive")),
      ] : null,
      // The versioned public serving-code export is part of this product input.
      servingEvaluator: product === "PARTNER_CLIENT" ? fileHash(path.join(web, "src/i18n/relay-serving-codes.json")) : null,
    }));
  }
  const inputs = inputsHash();
  if (state.inputs === inputs && existsSync(path.join(dist, "index.html")) && state.output === treeHash(dist)) {
    log("Frontend inputs and output match; reusing validated build.");
  } else {
    delete state.inputs;
    delete state.output;
    saveState(state);
    log(`Running npm run ${mode} (including i18n and TypeScript checks).`);
    npm(["run", mode]);
    if (inputsHash() !== inputs || dependenciesHash() !== dependencies || state.installedLock !== installedLock()) {
      throw new Error("Frontend inputs changed during build; retry with stable inputs");
    }
    if (!existsSync(path.join(dist, "index.html"))) throw new Error("Frontend build did not produce dist/index.html");
    saveState({ ...state, inputs, output: treeHash(dist) });
  }
} finally {
  rmSync(lock, { recursive: true, force: true });
}
