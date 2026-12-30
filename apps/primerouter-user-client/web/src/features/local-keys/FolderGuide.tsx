import { Check, CircleCheck, Copy, FolderOpen, Upload } from "lucide-react";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import type { DesktopTool } from "../../shared/api/desktop-tool-config";
import {
  BROWSER_DIRECTORY_SUPPORT,
  BROWSER_FOLDER_SLOT,
  CC_SWITCH_APP,
  CLAUDE_DESKTOP_FOLDER_NAME,
  CLIENT_PLATFORM_OS,
  DESKTOP_TOOL,
  FOLDER_ACTION,
  type BrowserFolderSlot,
  type ClientPlatformOs,
  type FolderAction,
} from "../../shared/constants/domain";
import type { CcSwitchApp } from "../../shared/lib/cc-switch";
import { directorySupport, type Grant } from "./browser-files";

export type Slot = BrowserFolderSlot;
export type Entry = { grant: Grant; allowed: boolean };
export { FOLDER_ACTION, type FolderAction };
const tools: Record<DesktopTool, string> = {
  [DESKTOP_TOOL.CODEX]: "Codex",
  [DESKTOP_TOOL.CLAUDE]: "Claude Code",
  [DESKTOP_TOOL.CLAUDE_DESKTOP]: "Claude Desktop",
};
const platform = (navigator as Navigator & { userAgentData?: { platform: string } }).userAgentData?.platform || navigator.platform;
const os: ClientPlatformOs = /Win/i.test(platform)
  ? CLIENT_PLATFORM_OS.WINDOWS
  : /Mac/i.test(platform)
    ? CLIENT_PLATFORM_OS.MAC
    : /Linux/i.test(platform)
      ? CLIENT_PLATFORM_OS.LINUX
      : CLIENT_PLATFORM_OS.OTHER;

function defaultPath(slot: Slot) {
  if (slot === BROWSER_FOLDER_SLOT.CODEX || slot === BROWSER_FOLDER_SLOT.CLAUDE) {
    const folder = slot === BROWSER_FOLDER_SLOT.CODEX ? ".codex" : ".claude";
    return os === CLIENT_PLATFORM_OS.WINDOWS ? `%USERPROFILE%\\${folder}` : `~/${folder}`;
  }
  const folder = slot === BROWSER_FOLDER_SLOT.CLAUDE_DESKTOP ? CLAUDE_DESKTOP_FOLDER_NAME.CLAUDE_3P : CLAUDE_DESKTOP_FOLDER_NAME.CLAUDE;
  if (os === CLIENT_PLATFORM_OS.WINDOWS) return `%LOCALAPPDATA%\\${folder}`;
  if (os === CLIENT_PLATFORM_OS.MAC) return `~/Library/Application Support/${folder}`;
  return os === CLIENT_PLATFORM_OS.LINUX ? `~/.config/${folder}` : folder;
}

export function ImportSwitch({ tool, onImport }: { tool: DesktopTool; onImport: (app: CcSwitchApp) => void }) {
  const { t } = useTranslation("app");
  if (tool === DESKTOP_TOOL.CLAUDE_DESKTOP) return null;
  return <Button size="sm" variant="outline" onClick={() => onImport(tool === DESKTOP_TOOL.CODEX ? CC_SWITCH_APP.CODEX : CC_SWITCH_APP.CLAUDE)}>
    <Upload />{t("localKeys.importCcSwitch")}
  </Button>;
}

export function FolderGuide({ tool, slots, entries, disabled, update, onImport }: {
  tool: DesktopTool;
  slots: Slot[];
  entries: Partial<Record<Slot, Entry>>;
  disabled: boolean;
  update: (slot: Slot, action: FolderAction) => Promise<void>;
  onImport: (app: CcSwitchApp) => void;
}) {
  const { t } = useTranslation("app");
  const claudeDesktop = tool === DESKTOP_TOOL.CLAUDE_DESKTOP;
  const ready = slots.every(slot => entries[slot]?.allowed);
  const supported = directorySupport === BROWSER_DIRECTORY_SUPPORT.SUPPORTED;
  const needsFolder = slots.some(slot => !entries[slot]);
  async function copy(path: string) {
    try {
      await navigator.clipboard.writeText(path);
      toast.success(t("common.copied"));
    } catch {
      toast.error(t("webAgent.copyFailed"));
    }
  }
  function folder(slot: Slot) {
    const entry = entries[slot];
    const path = defaultPath(slot);
    const renew = entry && !entry.allowed;
    const label = slot === BROWSER_FOLDER_SLOT.CLAUDE_DESKTOP ? t("webAgent.thirdParty") : slot === BROWSER_FOLDER_SLOT.CLAUDE_APP ? t("webAgent.official") : t("webAgent.folder");
    return <div key={slot} className="grid grid-cols-1 items-center gap-x-4 gap-y-2 py-3 sm:grid-cols-[minmax(0,1fr)_auto]">
      <div className="min-w-0 space-y-1">
        <div className="flex flex-wrap items-center gap-2 text-sm font-medium">
          {entry?.allowed ? <CircleCheck className="size-4 text-emerald-600" /> : <FolderOpen className="size-4 text-muted-foreground" />}
          {label}
          {entry && <code className="break-all text-xs">{entry.grant.handle.name}</code>}
          {entry && <span className="text-xs font-normal text-muted-foreground">{t(entry.allowed ? "webAgent.connected" : "webAgent.expired")}</span>}
        </div>
        {!entry && <div className="flex items-center gap-1">
          <code className="select-all break-all text-sm">{path}</code>
          <Button size="icon" variant="ghost" className="size-7 shrink-0" title={t("webAgent.copyPath")}
            aria-label={t("webAgent.copyPath") + " " + path} onClick={() => void copy(path)}><Copy /></Button>
        </div>}
        {slot === BROWSER_FOLDER_SLOT.CLAUDE_DESKTOP && !ready && <p className="text-xs text-muted-foreground">{t("webAgent.thirdPartyHint")}</p>}
      </div>
      <div className="flex flex-wrap items-center gap-2 sm:max-w-60 sm:justify-end">
        {entry && <Button variant="ghost" size="sm" disabled={disabled} onClick={() => void update(slot, FOLDER_ACTION.UNLINK)}>{t("webAgent.unlink")}</Button>}
        {renew && <Button size="sm" disabled={disabled} onClick={() => void update(slot, FOLDER_ACTION.RENEW)}>{t("webAgent.renew")}</Button>}
        <Button size="sm" variant={entry ? "outline" : "default"} disabled={disabled}
          aria-label={t(entry ? "webAgent.replace" : "webAgent.select") + " " + label} onClick={() => void update(slot, FOLDER_ACTION.CHOOSE)}>
          {t(entry ? "webAgent.replace" : "webAgent.select")}
        </Button>
      </div>
    </div>;
  }
  if (ready) return <div className="divide-y border-b">{slots.map(folder)}</div>;
  if (slots[0] === BROWSER_FOLDER_SLOT.CLAUDE_APP) {
    return <>
      <div className="rounded-lg border bg-background px-3">{folder(BROWSER_FOLDER_SLOT.CLAUDE_APP)}</div>
      {needsFolder && <p className="mt-3 text-sm leading-relaxed text-muted-foreground">{t("webAgent.openPath." + os)}</p>}
    </>;
  }
  return <section className="mx-auto my-6 w-full max-w-2xl rounded-xl border bg-card p-4 shadow-sm sm:my-10 sm:p-6">
    <div className="flex items-start gap-3">
      <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-primary/10 text-primary"><FolderOpen className="size-5" /></span>
      <div className="min-w-0 flex-1">
        <h2 className="text-base font-semibold">{t("webAgent.connect", { tool: tools[tool] })}</h2>
        <p className="mt-1 text-sm leading-relaxed text-muted-foreground">
          {supported ? t(claudeDesktop ? "webAgent.desktopHint" : "webAgent.intro") : t("webAgent." + directorySupport)}
        </p>
      </div>
    </div>
    {supported && <>
      <div className="my-4 divide-y rounded-lg border bg-background px-3 sm:px-4">{slots.map(folder)}</div>
      {needsFolder && <>
        <h3 className="mb-2 text-sm font-semibold">{t("webAgent.how")}</h3>
        <ol className="space-y-2 text-sm leading-relaxed text-muted-foreground">
          {[t("webAgent.stepChoose"), t("webAgent.openPath." + os), t("webAgent.stepAllow")].map((text, index) => (
            <li className="flex items-baseline gap-2.5" key={index}>
              <span className="grid size-5 shrink-0 place-items-center rounded-full bg-muted text-xs font-medium text-foreground">{index + 1}</span>
              <span>{text}</span>
            </li>
          ))}
        </ol>
      </>}
      <p className="mt-4 flex items-start gap-2 border-t pt-4 text-xs leading-relaxed text-muted-foreground">
        <Check className="mt-0.5 size-4 shrink-0 text-emerald-600" />{t("webAgent.next")}
      </p>
    </>}
    {!claudeDesktop && <div className="mt-4"><ImportSwitch tool={tool} onImport={onImport} /></div>}
  </section>;
}
