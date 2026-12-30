import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { FolderGuide, type Entry, type Slot, type FolderAction } from "./FolderGuide";
import { Button } from "../../components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "../../components/ui/dialog";
import type { ClientSession } from "../../shared/api/client";
import type { DesktopTool } from "../../shared/api/desktop-tool-config";
import {
  BROWSER_CONFIG_ERROR_CODE,
  BROWSER_DIRECTORY_SUPPORT,
  BROWSER_FOLDER_SLOT,
  DESKTOP_TOOL,
  FOLDER_ACTION,
} from "../../shared/constants/domain";
import type { CcSwitchApp } from "../../shared/lib/cc-switch";
import { clientErrorPresentation } from "../../shared/api/errors";
import { ConfigError, KeyChanged } from "./browser-config";
import {
  chooseFolder,
  directorySupport,
  FileChanged,
  WrongDesktopFolder,
  permission,
  renew,
  savedGrant,
  unlink,
} from "./browser-files";
import { browserTools, type Confirmation } from "./browser-tools";

export type ConnectionProps = { session: ClientSession; onImport: (app: CcSwitchApp) => void };

export function browserMessage(cause: unknown) {
  if (cause instanceof WrongDesktopFolder) return "webAgent.wrongDesktopFolder";
  if (cause instanceof FileChanged) return "webAgent.changed";
  if (cause instanceof KeyChanged) return "webAgent.keyChanged";
  if (cause instanceof DOMException && cause.name === "NotAllowedError") return "webAgent.denied";
  if (cause instanceof ConfigError) return cause.message === BROWSER_CONFIG_ERROR_CODE.NO_CODEX_MODELS ? "webAgent.noCodex" : "webAgent.invalid";
}

export function useAgentFolders(session: ClientSession, tool: DesktopTool, desktop: boolean) {
  const { t } = useTranslation("app");
  // Claude Desktop now grants the two app folders separately, not the old configLibrary subfolder.
  const storageKey = (slot: Slot, legacy = false) =>
    session.userId + ":" + (legacy ? session.apiKeyId + ":" : "") + slot + (slot === BROWSER_FOLDER_SLOT.CLAUDE_DESKTOP ? ":root" : "");
  const key = storageKey(tool);
  const slots: Slot[] = tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? [tool, BROWSER_FOLDER_SLOT.CLAUDE_APP] : [tool];
  const [entries, setEntries] = useState<Partial<Record<Slot, Entry>>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [confirmation, setConfirmation] = useState<Confirmation>();
  const primary = entries[tool];
  const app = entries[BROWSER_FOLDER_SLOT.CLAUDE_APP];
  const service = useMemo(
    () =>
      primary?.allowed
        ? browserTools(session, key, { grant: primary.grant, app: app?.allowed ? app.grant.handle : undefined }, setConfirmation)
        : null,
    [key, primary, tool, app, session.apiKeyId, session.apiKeyName],
  );

  function report(e: unknown) {
    const message = browserMessage(e);
    setError(
      e instanceof DOMException && e.name === "AbortError"
        ? t("webAgent.notSelected")
        : message
          ? t(message)
          : clientErrorPresentation(e).title,
    );
  }
  async function load(slot: Slot) {
    const grant = await savedGrant(storageKey(slot), storageKey(slot, true), session.apiKeyId);
    return grant ? { grant, allowed: (await permission(grant.handle)) === "granted" } : undefined;
  }
  async function loadEntries() {
    return Object.fromEntries(await Promise.all(slots.map(async (slot) => [slot, await load(slot)] as const)));
  }
  useEffect(() => {
    setError("");
    if (desktop || directorySupport !== BROWSER_DIRECTORY_SUPPORT.SUPPORTED) return;
    let alive = true;
    setBusy(true);
    void loadEntries()
      .then((values) => {
        if (alive) setEntries(values);
      })
      .catch((e) => {
        if (alive) report(e);
      })
      .finally(() => {
        if (alive) setBusy(false);
      });
    return () => {
      alive = false;
    };
  }, [key, desktop, session.apiKeyId]);

  async function update(slot: Slot, action: FolderAction) {
    setError("");
    setBusy(true);
    try {
      if (action === FOLDER_ACTION.UNLINK) await unlink(storageKey(slot));
      else if (action === FOLDER_ACTION.CHOOSE) {
        const other = slot === BROWSER_FOLDER_SLOT.CLAUDE_DESKTOP ? app : slot === BROWSER_FOLDER_SLOT.CLAUDE_APP ? primary : undefined;
        await chooseFolder(storageKey(slot), slot, other?.grant.handle);
      } else if ((await renew(entries[slot]!.grant.handle)) !== "granted") setError(t("webAgent.denied"));
      // The profile library owns the latest undo snapshot, including writes made since mount.
      setEntries(await loadEntries());
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  function answer(ok: boolean) {
    confirmation?.resolve(ok);
    setConfirmation(undefined);
  }
  function controls(disabled: boolean, onImport: ConnectionProps["onImport"], requestApp: boolean, cancel: () => void) {
    const showPicker = requestApp && !app?.allowed;
    const visibleSlots: Slot[] = tool === DESKTOP_TOOL.CLAUDE_DESKTOP && primary?.allowed && app?.allowed ? slots : [tool];
    return (
      <div className="space-y-2">
        <FolderGuide tool={tool} slots={visibleSlots} entries={entries} disabled={busy || disabled} update={update} onImport={onImport} />
        <Dialog open={showPicker} onOpenChange={open => {
          if (!open) {
            setError("");
            cancel();
          }
        }}>
          {showPicker && <DialogContent closeLabel={t("common.close")} className="max-w-xl">
            <DialogHeader>
              <DialogTitle>{t("webAgent.authorizeApp")}</DialogTitle>
              <DialogDescription>{t("webAgent.authorizeHint")}</DialogDescription>
            </DialogHeader>
            <div className="px-5 pb-4">
              <FolderGuide tool={DESKTOP_TOOL.CLAUDE_DESKTOP} slots={[BROWSER_FOLDER_SLOT.CLAUDE_APP]} entries={entries} disabled={busy}
                update={update} onImport={onImport} />
              {error && <p role="alert" className="mt-2 text-sm text-destructive">{error}</p>}
            </div>
            <DialogFooter>
              <Button variant="outline" onClick={() => { setError(""); cancel(); }}>{t("common.cancel")}</Button>
            </DialogFooter>
          </DialogContent>}
        </Dialog>
        {error && !showPicker && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}
        <Dialog
          open={!!confirmation}
          onOpenChange={(open) => {
            if (!open) answer(false);
          }}
        >
          {confirmation && (
            <DialogContent closeLabel={t("common.close")}>
              <DialogHeader>
                <DialogTitle>{t(confirmation.restore ? "agentProviders.restore" : "webAgent.preview")}</DialogTitle>
                <DialogDescription>
                  {t(confirmation.restore ? "webAgent.restoreHint" : "webAgent.applyHint")}
                </DialogDescription>
              </DialogHeader>
              <div className="max-h-[45vh] overflow-y-auto px-5 py-3 text-sm">
                {confirmation.files.map((file) => (
                  <p key={file} className="break-all font-mono">
                    {file}
                  </p>
                ))}
                {!!confirmation.fields.length && (
                  <div className="mt-2 rounded-md bg-muted p-3 font-mono text-xs">
                    {confirmation.fields.map((field, i) => (
                      <p key={i} className="break-all">
                        {field}
                      </p>
                    ))}
                  </div>
                )}
              </div>
              <DialogFooter>
                <Button variant="outline" onClick={() => answer(false)}>
                  {t("common.cancel")}
                </Button>
                <Button onClick={() => answer(true)}>
                  {t(confirmation.restore ? "webAgent.restore" : "webAgent.apply")}
                </Button>
              </DialogFooter>
            </DialogContent>
          )}
        </Dialog>
      </div>
    );
  }
  return { service, controls };
}
