import type { ClientSession } from "../../shared/api/client";
import { currentClientSession } from "../../shared/api/client";
import type {
  ConfigDocument,
  ConfigEditResult,
  DesktopTool,
  EditorAction,
  ProviderAction,
  ProviderCatalog,
  ToolConfigPreview,
} from "../../shared/api/desktop-tool-config";
import { agentModels, catalogFilename, codexCatalog, KeyChanged, render } from "./browser-config";
import { applyFiles, FileChanged, type FileChange, type Locations, readAt, restoreChanges } from "./browser-files";

type Files = Record<string, string>;
type Write = Pick<FileChange, "filename" | "after">;
type Proposal = { preview: ToolConfigPreview; writes: Write[] };
export type Catalog = ProviderCatalog & { officialLogin?: boolean; currentKey?: boolean; outdated?: boolean; modeUnknown?: boolean; appliedProfile?: string; restoreNeedsApp?: boolean };
export type Confirmation = { files: string[]; fields: string[]; restore: boolean; resolve: (ok: boolean) => void };

async function snapshot(roots: Locations, tool: DesktopTool) {
  const files: Files = {};
  async function load(path: string) {
    const text = await readAt(roots, path);
    if (text !== null) files[path] = text;
  }
  if (tool === "CODEX") await Promise.all(["config.toml", catalogFilename].map(load));
  if (tool === "CLAUDE") await Promise.all(["settings.json", "primerouter-claude-connections.json"].map(load));
  if (tool === "CLAUDE_DESKTOP") {
    const paths = ["claude_desktop_config.json", "configLibrary/_meta.json"];
    if (roots.app) paths.push("Claude/claude_desktop_config.json");
    await Promise.all(paths.map(load));
    const meta = files["configLibrary/_meta.json"];
    if (meta) {
      const ids = await render<string[]>({ action: "profiles", meta });
      await Promise.all(ids.map((id) => load("configLibrary/" + id + ".json")));
    }
  }
  return files;
}

export function browserTools(
  session: ClientSession,
  key: string,
  roots: Locations,
  confirm: (value: Confirmation) => void,
) {
  const keyId = session.apiKeyId;
  const label = session.apiKeyName || session.apiKeyPreview;
  let planned: { preview: ToolConfigPreview; changes: FileChange[] } | undefined;
  let currentRoots = roots;
  const input = (tool: DesktopTool, credential: string, files: Files) => ({
    action: "manage",
    files,
    tool,
    credential,
    keyId,
    label,
    models: [],
    gatewayUrl: window.location.origin,
  });

  async function plan(
    credential: string,
    tool: DesktopTool,
    expectedRevision: string,
    action: ProviderAction,
    document: ConfigDocument = "PRIMARY",
    files?: Files,
  ) {
    const contents = files ?? (await snapshot(currentRoots, tool));
    const models =
      (action.kind === "CONNECT" || action.kind === "WRITE_MODEL_CATALOG") && tool !== "CODEX"
        ? await agentModels(keyId)
        : [];
    const request = { credential, tool, document, expectedRevision, action };
    const args = { ...input(tool, credential, contents), models, command: { kind: "plan", request } };
    const result = await render<Proposal & { needsCatalog?: boolean }>(args);
    const { preview, writes } = result.needsCatalog
      ? await render<Proposal>({ ...args, catalog: await codexCatalog(keyId) })
      : result;
    // Write the referenced catalog before the TOML file.
    const changes = writes
      .map((write) => ({ ...write, before: contents[write.filename] ?? null }))
      .sort((a, b) => Number(b.filename === catalogFilename) - Number(a.filename === catalogFilename));
    return { preview, changes };
  }

  async function providerCatalog(credential: string, tool: DesktopTool) {
    const files = await snapshot(currentRoots, tool);
    const catalog = await render<Catalog>({ ...input(tool, credential, files), command: { kind: "catalog" } });
    const backup = currentRoots.grant.last;
    catalog.backupAt = backup?.at ?? null;
    if (tool === "CLAUDE_DESKTOP" && !currentRoots.app) {
      // The library alone cannot tell us whether the app uses the selected profile.
      catalog.modeUnknown = true;
      for (const provider of catalog.providers) provider.active = false;
      const meta = files["configLibrary/_meta.json"];
      if (meta) catalog.appliedProfile = JSON.parse(meta).appliedId;
      catalog.restoreNeedsApp = backup?.files.some(file => file.filename.startsWith("Claude/"));
    }
    for (const item of catalog.providers) {
      const config = item.configuration;
      if (config && backup?.files.some((f) => f.filename === config.path)) config.backupAt = backup.at;
    }
    if (catalog.currentKey && catalog.writeModelCatalog && (tool !== "CODEX" || catalog.officialLogin)) {
      const sync = await plan(
        credential,
        tool,
        catalog.revision,
        { kind: "WRITE_MODEL_CATALOG", enabled: true },
        "PRIMARY",
        files,
      );
      catalog.outdated = sync.changes.some((c) => c.before !== c.after);
    }
    return catalog;
  }

  async function previewProvider(...args: Parameters<typeof plan>) {
    planned = await plan(...args);
    return planned.preview;
  }

  async function previewToolRestore(_credential: string, tool: DesktopTool, _document: ConfigDocument = "PRIMARY") {
    const changes = await restoreChanges(currentRoots);
    const preview: ToolConfigPreview = {
      token: crypto.randomUUID(),
      tool,
      operation: "RESTORE",
      path: changes[0].filename,
      hasChanges: true,
      changes: [],
      backupAt: currentRoots.grant.last!.at,
    };
    planned = { preview, changes };
    return preview;
  }

  async function applyToolConfig(_credential: string, token: string) {
    if (planned?.preview.token !== token) throw new FileChanged();
    const { preview, changes } = planned;
    planned = undefined;
    const restore = preview.operation === "RESTORE";
    const ok = await new Promise<boolean>((resolve) =>
      confirm({
        files: changes.filter((c) => c.before !== c.after).map((c) => c.filename),
        fields: preview.changes.map((c) => c.field),
        restore,
        resolve,
      }),
    );
    if (!ok) throw new DOMException("Cancelled", "AbortError");
    if ((await currentClientSession()).apiKeyId !== keyId) throw new KeyChanged();
    const grant = await applyFiles(key, keyId, currentRoots, changes, restore);
    currentRoots = { ...currentRoots, grant };
  }

  async function editNativeConfig(
    credential: string,
    tool: DesktopTool,
    document: ConfigDocument,
    expectedRevision: string,
    action: EditorAction,
    text: string | null = null,
  ) {
    const files = await snapshot(currentRoots, tool);
    return render<ConfigEditResult>({
      ...input(tool, credential, files),
      command: { kind: "editor", request: { credential, tool, document, expectedRevision, action, text } },
    });
  }
  return { providerCatalog, previewProvider, previewToolRestore, applyToolConfig, editNativeConfig };
}
