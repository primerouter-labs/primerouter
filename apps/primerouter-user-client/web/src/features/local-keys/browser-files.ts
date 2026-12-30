import {
  BROWSER_DIRECTORY_SUPPORT,
  BROWSER_FOLDER_SLOT,
  CLAUDE_DESKTOP_FOLDER_NAME,
  type BrowserDirectorySupport,
  type BrowserFolderSlot,
} from "../../shared/constants/domain";

export type Directory = FileSystemDirectoryHandle & {
  queryPermission(options: { mode: "readwrite" }): Promise<PermissionState>;
  requestPermission(options: { mode: "readwrite" }): Promise<PermissionState>;
};
type Picker = (options: { mode: "readwrite"; id: string }) => Promise<Directory>;
const picker = (window as Window & { showDirectoryPicker?: Picker }).showDirectoryPicker;
export const directorySupport: BrowserDirectorySupport = !window.isSecureContext
  ? BROWSER_DIRECTORY_SUPPORT.INSECURE
  : typeof picker === "function"
    ? BROWSER_DIRECTORY_SUPPORT.SUPPORTED
    : BROWSER_DIRECTORY_SUPPORT.UNSUPPORTED;
type Revision = { name: string | null; digest: string; applied: string };
type Backup = Revision & { companion?: Revision & { filename: string } };
export type FileChange = { filename: string; before: string | null; after: string | null };
type SavedFile = Revision & { filename: string };
export type Grant = { handle: Directory; backups: Record<string, Backup>; last?: { apiKeyId?: string; at: number; files: SavedFile[] } };
const access = { mode: "readwrite" } as const;

// Store handles and revisions only. Configurations and credentials stay in the chosen folder.
function grants(key: string, value?: Grant | null) {
  return new Promise<Grant | undefined>((resolve, reject) => {
    const open = indexedDB.open("primerouter-agent-folders", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("folders");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result;
      const tx = db.transaction("folders", value === undefined ? "readonly" : "readwrite");
      const store = tx.objectStore("folders");
      const req = value === undefined ? store.get(key) : value ? store.put(value, key) : store.delete(key);
      tx.oncomplete = () => resolve(value === undefined ? req.result : undefined);
      tx.onabort = () => reject(tx.error);
      db.close();
    };
  });
}

export async function savedGrant(key: string, legacy: string, apiKeyId: string) {
  // A browser grant belongs to the user's tool folder. Undo belongs to the key that wrote it.
  const shared = await grants(key);
  const grant = shared ?? await grants(legacy);
  if (!grant) return;
  if (!shared && grant.last) grant.last.apiKeyId = apiKeyId;
  if (grant.last && grant.last.apiKeyId !== apiKeyId) return { handle: grant.handle, backups: {} };
  if (!shared && !grant.last && grant.backups && (await permission(grant.handle)) === "granted") {
    // The previous browser editor stored its undo record under the primary filename.
    const primary = Object.keys(grant.backups)[0];
    if (primary) {
      const { companion, ...revision } = grant.backups[primary];
      const file = await grant.handle.getFileHandle(primary);
      grant.last = {
        apiKeyId,
        at: (await file.getFile()).lastModified,
        files: [...(companion ? [companion] : []), { filename: primary, ...revision }],
      };
    }
  }
  if (!shared && (grant.last || !Object.keys(grant.backups).length)) {
    await grants(key, grant);
    await grants(legacy, null);
  }
  return grant;
}
export const unlink = (key: string) => grants(key, null);
export const permission = (handle: Directory) => handle.queryPermission(access);
export const renew = (handle: Directory) => handle.requestPermission(access);
export class WrongDesktopFolder extends Error {}
export async function chooseFolder(key: string, tool: BrowserFolderSlot, other?: Directory) {
  const handle = await picker!.call(window, { id: tool, ...access });
  if (other && await handle.isSameEntry(other)) throw new WrongDesktopFolder();
  if (tool === BROWSER_FOLDER_SLOT.CLAUDE_DESKTOP && (handle.name === CLAUDE_DESKTOP_FOLDER_NAME.CONFIG_LIBRARY || handle.name === CLAUDE_DESKTOP_FOLDER_NAME.CLAUDE)) throw new WrongDesktopFolder();
  if (tool === BROWSER_FOLDER_SLOT.CLAUDE_APP && (handle.name === CLAUDE_DESKTOP_FOLDER_NAME.CONFIG_LIBRARY || handle.name === CLAUDE_DESKTOP_FOLDER_NAME.CLAUDE_3P)) throw new WrongDesktopFolder();
  const previous = await grants(key);
  const grant = previous && (await handle.isSameEntry(previous.handle)) ? previous : { handle, backups: {} };
  await grants(key, grant);
  return grant;
}

export async function readFile(handle: Directory, name: string) {
  try {
    const file = await (await handle.getFileHandle(name)).getFile();
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(await file.arrayBuffer());
  } catch (error) {
    if (error instanceof DOMException && error.name === "NotFoundError") return null;
    throw error;
  }
}

async function write(handle: Directory, name: string, text: string) {
  const file = await handle.getFileHandle(name, { create: true });
  const out = await file.createWritable();
  await out.write(text);
  await out.close();
}

export async function digest(text: string | null) {
  if (text === null) return "missing";
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(hash), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export class FileChanged extends Error {}
export type Locations = { grant: Grant; app?: Directory };

const CLAUDE_PREFIX = `${CLAUDE_DESKTOP_FOLDER_NAME.CLAUDE}/`;
const CONFIG_LIBRARY_PREFIX = `${CLAUDE_DESKTOP_FOLDER_NAME.CONFIG_LIBRARY}/`;

async function location(roots: Locations, filename: string, create = false) {
  if (filename.startsWith(CLAUDE_PREFIX)) return { handle: roots.app!, name: filename.slice(CLAUDE_PREFIX.length) };
  if (filename.startsWith(CONFIG_LIBRARY_PREFIX)) {
    const sub = await roots.grant.handle.getDirectoryHandle(CLAUDE_DESKTOP_FOLDER_NAME.CONFIG_LIBRARY, { create });
    return { handle: sub as Directory, name: filename.slice(CONFIG_LIBRARY_PREFIX.length) };
  }
  return { handle: roots.grant.handle, name: filename };
}

export async function readAt(roots: Locations, filename: string) {
  try {
    const { handle, name } = await location(roots, filename);
    return await readFile(handle, name);
  } catch (error) {
    if (error instanceof DOMException && error.name === "NotFoundError") return null;
    throw error;
  }
}

export async function restoreChanges(roots: Locations) {
  const files = roots.grant.last!.files;
  const changes: FileChange[] = [];
  for (const backup of [...files].reverse()) {
    const { filename } = backup;
    const before = await readAt(roots, filename);
    const { handle } = await location(roots, filename);
    const after = backup.name ? await readFile(handle, backup.name) : null;
    if ((await digest(before)) !== backup.applied || (await digest(after)) !== backup.digest) throw new FileChanged();
    changes.push({ filename, before, after });
  }
  return changes;
}

async function backupFile(handle: Directory, { filename, before, after }: FileChange): Promise<Revision> {
  const name = before === null ? null : filename + ".primerouter-" + crypto.randomUUID() + ".bak";
  if (name && before !== null) await write(handle, name, before);
  return { name, applied: await digest(after), digest: await digest(before) };
}

export async function applyFiles(key: string, apiKeyId: string, roots: Locations, changes: FileChange[], restoring: boolean) {
  for (const change of changes) {
    if ((await readAt(roots, change.filename)) !== change.before) throw new FileChanged();
  }
  const files: SavedFile[] = [];
  const writes = changes.filter((change) => change.before !== change.after);
  if (!restoring) {
    for (const change of writes) {
      const { handle, name } = await location(roots, change.filename, true);
      files.push({ filename: change.filename, ...(await backupFile(handle, { ...change, filename: name })) });
    }
  }
  const completed: FileChange[] = [];
  async function replace(filename: string, text: string | null) {
    const { handle, name } = await location(roots, filename, true);
    if (text === null) await handle.removeEntry(name);
    else await write(handle, name, text);
  }
  const updated = { handle: roots.grant.handle, backups: {}, last: restoring ? undefined : { apiKeyId, at: Date.now(), files } };
  try {
    for (const change of writes) {
      await replace(change.filename, change.after);
      completed.push(change);
    }
    await grants(key, updated);
  } catch (error) {
    for (const change of completed.reverse()) await replace(change.filename, change.before);
    throw error;
  }
  return updated;
}
