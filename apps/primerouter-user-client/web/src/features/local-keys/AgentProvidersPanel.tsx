import { clientErrorPresentation, type ClientErrorPresentation } from "../../shared/api/errors";
import { isFailureRecord } from "../../i18n/generated/resolve-error";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { ArrowLeft, ArrowRightLeft, BadgeCheck, Bot, Check, ChevronDown, Copy, FileCode2, Globe, Loader2, Monitor, Plug, RefreshCw, RotateCcw, Server, TerminalSquare, Trash2, TriangleAlert, type LucideIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "../../components/ui/dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../../components/ui/dropdown-menu";
import { Label } from "../../components/ui/label";
import { Switch } from "../../components/ui/switch";
import { cn } from "../../lib/utils";
import { getAgentGatewayCredential } from "../../shared/api/client";
import { KeyChanged } from "./browser-config";
import * as native from "../../shared/api/desktop-tool-config";
import { useAgentFolders, browserMessage, type ConnectionProps } from "./BrowserAgentPanel";
import { ImportSwitch } from "./FolderGuide";
import type { Catalog } from "./browser-tools";
import { launchIsolatedAgent, type CodexSettings, type ConfigDocument, type DesktopTool, type LaunchAgent, type NativeProvider, type NativeSetting, type ProviderAction } from "../../shared/api/desktop-tool-config";
import {
  DESKTOP_TOOL,
  DESKTOP_TOOL_ACTION_KIND,
  DESKTOP_TOOL_DOCUMENT,
  DESKTOP_TOOL_ENDPOINT_KIND,
  DESKTOP_TOOL_LAUNCH_AGENT,
  DESKTOP_TOOL_LAUNCH_STATUS,
  DESKTOP_TOOL_SETTING_LABEL,
  PROVIDER_CODE,
} from "../../shared/constants/domain";
import { ApiErrorCode } from "../../shared/constants/error-codes";
import { NativeConfigEditor } from "./NativeConfigEditor";

const TOOLS = [
  { id: DESKTOP_TOOL.CODEX, name: "Codex", icon: TerminalSquare },
  { id: DESKTOP_TOOL.CLAUDE, name: "Claude", icon: Bot },
] as const;

export function AgentProvidersPanel({ session, onImport }: ConnectionProps) {
  const { t } = useTranslation("app");
  const [tool, setTool] = useState<DesktopTool>(DESKTOP_TOOL.CODEX);
  const [claudeTool, setClaudeTool] = useState<typeof DESKTOP_TOOL.CLAUDE | typeof DESKTOP_TOOL.CLAUDE_DESKTOP>(DESKTOP_TOOL.CLAUDE);
  const selectedAgent = tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? DESKTOP_TOOL.CLAUDE : tool;
  const [auth, setAuth] = useState<{ credential: string }>();
  const desktop = native.desktopToolConfigAvailable();
  const browser = useAgentFolders(session,tool,desktop);
  const service = desktop ? native : browser.service;
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  function report(cause: unknown) {
    if (cause instanceof DOMException && cause.name === "AbortError") return;
    const message = browserMessage(cause);
    setError(message ? {title:t(message),details:[]} : clientErrorPresentation(cause));
  }
  const [appAction, setAppAction] = useState<{ action: ProviderAction | "restore"; revision: string }>();
  const [pending, setPending] = useState(true);
  const [error, setError] = useState<ClientErrorPresentation | null>(null);
  const [view, setView] = useState<"list" | "edit">("list");
  const [text, setText] = useState("");
  const [configValid, setConfigValid] = useState(false);
  const [adding, setAdding] = useState(false);
  const [deleting, setDeleting] = useState<NativeProvider | null>(null);
  const [preserveOfficialLogin, setPreserveOfficialLogin] = useState(false);
  const [searchOnImport, setSearchOnImport] = useState(true);
  const [writeCatalogOnImport, setWriteCatalogOnImport] = useState(true);
  const [historyConfirm, setHistoryConfirm] = useState(false);
  const [migrateHistory, setMigrateHistory] = useState(false);
  const [document, setDocument] = useState<ConfigDocument>(DESKTOP_TOOL_DOCUMENT.PRIMARY);
  const [officialConfirm, setOfficialConfirm] = useState(false);
  const [notInstalledAgent, setNotInstalledAgent] = useState<{ agent: LaunchAgent; name: string } | null>(null);
  const [lastFailedLaunch, setLastFailedLaunch] = useState<{ agent: LaunchAgent; name: string } | null>(null);
  const epoch = useRef(0);
  const officialLoginId = useId();
  const standaloneWebSearchId = useId();
  const writeModelCatalogId = useId();
  const unifiedHistoryId = useId();
  const migrateHistoryId = useId();
  const activeStandaloneWebSearch = catalog?.codexSettings?.standaloneWebSearch;
  const standaloneWebSearch = activeStandaloneWebSearch ?? searchOnImport;
  const activeWriteModelCatalog = catalog?.currentKey === false ? null : catalog?.writeModelCatalog;
  const writeModelCatalog = activeWriteModelCatalog ?? writeCatalogOnImport;
  const activeDesktopProfile = catalog?.providers.find(provider => provider.active && provider.configuration);
  const fileFor = (target: ConfigDocument) => typeof target === "object"
    ? catalog?.providers.find(provider => provider.id === target.DESKTOP_PROFILE)?.configuration
    : catalog;
  const editorFile = fileFor(document);
  const filename = tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? "profile.json" : tool === DESKTOP_TOOL.CODEX ? "config.toml" : "settings.json";
  const catalogHintKey = tool === DESKTOP_TOOL.CODEX
    ? desktop ? "agentProviders.writeModelCatalogCodexHint" : "webAgent.localCatalog"
    : tool === DESKTOP_TOOL.CLAUDE_DESKTOP
      ? "agentProviders.writeModelCatalogClaudeDesktopHint"
      : "agentProviders.writeModelCatalogClaudeHint";

  useEffect(() => {
    let alive = true;
    async function load() {
      try {
        const connection = await getAgentGatewayCredential();
        if (connection.apiKeyId !== session.apiKeyId) throw new KeyChanged();
        if (alive) setAuth(connection);
      } catch (cause) { if (alive) { report(cause); setPending(false); } }
    }
    void load();
    return () => { alive = false; epoch.current++; };
  }, []);

  const refresh = useCallback(async () => {
    const sequence = ++epoch.current;
    if (!auth) return;
    if (!service) { setCatalog(null); setPending(false); return; }
    setPending(true); setError(null); setLastFailedLaunch(null);
    try { const next = await service.providerCatalog(auth.credential, tool); if (sequence === epoch.current) setCatalog(next); }
    catch (cause) { if (sequence === epoch.current) { setAppAction(undefined); report(cause); } }
    finally { if (sequence === epoch.current) setPending(false); }
  }, [auth?.credential, tool, service]);

  useEffect(() => { setCatalog(null); setView("list"); setDocument(DESKTOP_TOOL_DOCUMENT.PRIMARY); setAdding(false); setDeleting(null); setOfficialConfirm(false); setHistoryConfirm(false); setNotInstalledAgent(null); setLastFailedLaunch(null); void refresh(); return () => { epoch.current++; }; }, [refresh]);
  useEffect(() => {
    if (!catalog || tool !== DESKTOP_TOOL.CODEX) return;
    if (catalog.officialLogin != null) { setPreserveOfficialLogin(catalog.officialLogin); return; }
    try { setPreserveOfficialLogin(localStorage.getItem(`primerouter.codex.official-login.v1.${catalog.path}`) === "true"); }
    catch { setPreserveOfficialLogin(false); }
  }, [catalog?.path, catalog?.officialLogin, tool]);

  useEffect(() => {
    if (!catalog || tool !== DESKTOP_TOOL.CODEX) return;
    try { setSearchOnImport(localStorage.getItem(`primerouter.codex.standalone-web-search.${catalog.path}`) !== "false"); }
    catch { setSearchOnImport(true); }
  }, [catalog?.path, tool]);

  useEffect(() => {
    if (!catalog) return;
    try { setWriteCatalogOnImport(localStorage.getItem(`primerouter.${tool.toLowerCase()}.write-model-catalog.${catalog.path}`) !== "false"); }
    catch { setWriteCatalogOnImport(true); }
  }, [catalog?.path, tool]);

  useEffect(() => {
    if (desktop || !service || !catalog || view !== "list" || pending || adding || deleting || historyConfirm || officialConfirm || appAction) return;
    const onFocus = () => { void refresh(); };
    window.addEventListener("focus",onFocus);
    return () => window.removeEventListener("focus",onFocus);
  }, [desktop,service,catalog,view,pending,adding,deleting,historyConfirm,officialConfirm,appAction,refresh]);

  async function changeStandaloneWebSearch(enabled: boolean) {
    if (!catalog && !desktop) { setSearchOnImport(enabled); return; }
    if (!catalog || !auth || pending || !service) return;
    setPending(true);
    setError(null);
    setLastFailedLaunch(null);
    try {
      if (activeStandaloneWebSearch != null) {
        const change = await service.previewProvider(auth.credential, DESKTOP_TOOL.CODEX, catalog.revision, { kind: DESKTOP_TOOL_ACTION_KIND.STANDALONE_WEB_SEARCH, enabled });
        if (change.hasChanges) await service.applyToolConfig(auth.credential, change.token);
        setCatalog(await service.providerCatalog(auth.credential, DESKTOP_TOOL.CODEX));
      }
      setSearchOnImport(enabled);
      try { localStorage.setItem(`primerouter.codex.standalone-web-search.${catalog.path}`, String(enabled)); }
      catch { /* The selected preference remains usable in this session. */ }
    } catch (cause) { report(cause); }
    finally { setPending(false); }
  }

  async function changeWriteModelCatalog(enabled: boolean) {
    if (!catalog && !desktop) { setWriteCatalogOnImport(enabled); return; }
    if (!catalog || !auth || pending || !service) return;
    setPending(true);
    setError(null);
    setLastFailedLaunch(null);
    try {
      if (activeWriteModelCatalog != null) {
        const change = await service.previewProvider(auth.credential, tool, catalog.revision, { kind: DESKTOP_TOOL_ACTION_KIND.WRITE_MODEL_CATALOG, enabled });
        if (change.hasChanges) await service.applyToolConfig(auth.credential, change.token);
        setCatalog(await service.providerCatalog(auth.credential, tool));
      }
      setWriteCatalogOnImport(enabled);
      try { localStorage.setItem(`primerouter.${tool.toLowerCase()}.write-model-catalog.${catalog.path}`, String(enabled)); }
      catch { /* The selected preference remains usable in this session. */ }
    } catch (cause) { report(cause); }
    finally { setPending(false); }
  }

  async function changeOfficialLogin(enabled: boolean) {
    if (!catalog && !desktop) { setPreserveOfficialLogin(enabled); return; }
    if (!catalog || !auth || pending || !service) return;
    setPending(true); setError(null); setLastFailedLaunch(null);
    try {
      if (catalog.providers.some(provider => provider.active && provider.id !== PROVIDER_CODE.OPENAI)) {
        const change = await service.previewProvider(auth.credential, DESKTOP_TOOL.CODEX, catalog.revision, { kind: DESKTOP_TOOL_ACTION_KIND.OFFICIAL_LOGIN, enabled });
        if (change.hasChanges) await service.applyToolConfig(auth.credential, change.token);
        setCatalog(await service.providerCatalog(auth.credential, DESKTOP_TOOL.CODEX));
      }
      setPreserveOfficialLogin(enabled);
      try { localStorage.setItem(`primerouter.codex.official-login.v1.${catalog.path}`, String(enabled)); }
      catch { /* The selected mode remains usable in this session. */ }
    } catch (cause) { report(cause); }
    finally { setPending(false); }
  }

  async function writeConfig(action: ProviderAction, key = auth, target: ConfigDocument = DESKTOP_TOOL_DOCUMENT.PRIMARY) {
    if (!key || !catalog || pending || !service) return;
    const revision = fileFor(target)?.revision;
    if (!revision) return;
    if (catalog.modeUnknown && (action.kind === DESKTOP_TOOL_ACTION_KIND.SWITCH || action.kind === DESKTOP_TOOL_ACTION_KIND.OFFICIAL)) {
      setOfficialConfirm(false);
      setAppAction({ action, revision });
      return;
    }
    setPending(true); setError(null); setLastFailedLaunch(null);
    try {
      setAdding(false); setDeleting(null); setOfficialConfirm(false); setHistoryConfirm(false);
      const change = await service.previewProvider(key.credential, tool, revision, action, target);
      if (change.hasChanges) await service.applyToolConfig(key.credential, change.token);
      setAdding(false); setDeleting(null); setOfficialConfirm(false); setHistoryConfirm(false); setView("list");
      setCatalog(await service.providerCatalog((auth ?? key).credential, tool));
      toast.success(t(change.hasChanges ? "agentProviders.applied" : "desktopTools.noChanges"));
    } catch (cause) { report(cause); setAdding(false); setDeleting(null); setOfficialConfirm(false); setHistoryConfirm(false); }
    finally { setPending(false); }
  }

  // The folder grant rebuilds the browser service. Resume only after reading the real mode.
  useEffect(() => {
    if (!appAction || pending || !catalog || catalog.modeUnknown) return;
    setAppAction(undefined);
    if (tool !== DESKTOP_TOOL.CLAUDE_DESKTOP || appAction.revision !== catalog.revision) {
      setError({ title: t("webAgent.changed"), details: [] });
      return;
    }
    if (appAction.action === "restore") void restore();
    else void writeConfig(appAction.action);
  }, [appAction, pending, catalog, tool]);

  async function restore(target: ConfigDocument = DESKTOP_TOOL_DOCUMENT.PRIMARY) {
    if (!auth || pending || !service) return;
    if (catalog?.restoreNeedsApp) {
      setAppAction({ action: "restore", revision: catalog.revision });
      return;
    }
    setPending(true); setError(null); setLastFailedLaunch(null);
    try {
      const change = await service.previewToolRestore(auth.credential, tool, target);
      if (change.hasChanges) await service.applyToolConfig(auth.credential, change.token);
      setView("list");
      setCatalog(await service.providerCatalog(auth.credential, tool));
      toast.success(t(change.hasChanges ? "agentProviders.applied" : "desktopTools.noChanges"));
    } catch (cause) { report(cause); }
    finally { setPending(false); }
  }

  function back() { setView("list"); setError(null); setLastFailedLaunch(null); }
  function closeNotInstalledDialog() { setNotInstalledAgent(null); setError(null); setLastFailedLaunch(null); }
  async function launchAgent(agent: LaunchAgent, name: string, pickIfMissing = false, forcePick = false) {
    if (!auth || pending) return;
    setPending(true); setError(null); setLastFailedLaunch(null);
    try {
      const result = await launchIsolatedAgent(auth.credential, agent, t("agentProviders.launchProgram", { agent: name }), pickIfMissing, forcePick);
      if (result?.status === DESKTOP_TOOL_LAUNCH_STATUS.NOT_INSTALLED) {
        setNotInstalledAgent({ agent, name });
      } else if (result?.status === DESKTOP_TOOL_LAUNCH_STATUS.LAUNCHED) {
        setNotInstalledAgent(null);
        toast.success(t("agentProviders.launchRequested", { agent: name }));
      }
    } catch (cause) {
      report(cause);
      const code = isFailureRecord(cause) ? cause.identity.errorCode : undefined;
      if (code !== ApiErrorCode.USER_DESKTOP_TOOL_CONFIG_NO_CLAUDE_MODELS && code !== ApiErrorCode.USER_DESKTOP_TOOL_CONFIG_SOURCE_UNAVAILABLE) {
        setLastFailedLaunch({ agent, name });
      }
    }
    finally { setPending(false); }
  }
  function edit(target: ConfigDocument = DESKTOP_TOOL_DOCUMENT.PRIMARY) { setDocument(target); setConfigValid(false); setView("edit"); }

  return <div className="tool-config-surface client-scroll-layout w-full">
    <div className="client-page-tabs border-b border-border">
      <div role="tablist" aria-label={t("agentProviders.title")} className="flex gap-1">{TOOLS.map(item => <button key={item.id} role="tab" aria-selected={selectedAgent === item.id} disabled={pending || view !== "list"} className={cn("flex h-12 shrink-0 items-center gap-2 whitespace-nowrap border-b-2 px-3 text-sm font-medium disabled:opacity-60", selectedAgent === item.id ? "border-primary text-primary" : "border-transparent text-muted-foreground hover:text-foreground")} onClick={() => setTool(item.id === DESKTOP_TOOL.CLAUDE ? claudeTool : item.id)}><item.icon className="size-4 shrink-0" />{item.name}</button>)}</div>
    </div>
    <div className="client-scroll-body">
    {selectedAgent === DESKTOP_TOOL.CLAUDE ? <div className="border-b py-3">
      <div role="group" aria-label="Claude" className="inline-flex gap-1 rounded-lg border bg-muted/40 p-1">
        {([{ id: DESKTOP_TOOL.CLAUDE, name: "Claude Code", icon: TerminalSquare }, { id: DESKTOP_TOOL.CLAUDE_DESKTOP, name: "Claude Desktop", icon: Monitor }] as const).map(item => <Button key={item.id} size="sm" variant="ghost" aria-pressed={tool === item.id} disabled={pending || view !== "list"} className={cn("h-8 rounded-md px-3 text-xs", tool === item.id ? "bg-background text-foreground shadow-sm hover:bg-background" : "text-muted-foreground")} onClick={() => { setClaudeTool(item.id); setTool(item.id); }}><item.icon className="size-3.5" />{item.name}</Button>)}
      </div>
    </div> : null}
    {error && !notInstalledAgent ? (
      <div role="alert" className="my-4 flex flex-wrap items-center justify-between gap-2 rounded-md border border-destructive/20 bg-destructive/5 px-3 py-2 text-sm text-destructive">
        <div className="flex min-w-0 items-start gap-2">
          <TriangleAlert className="mt-0.5 size-4 shrink-0" />
          <span className="min-w-0 break-words">{error.title}</span>
        </div>
        {lastFailedLaunch ? (
          <Button
            size="sm"
            variant="outline"
            className="h-7 border-destructive/30 bg-background text-xs text-foreground hover:bg-accent"
            disabled={pending || !auth}
            onClick={() => void launchAgent(lastFailedLaunch.agent, lastFailedLaunch.name, true, true)}
          >
            {t("agentProviders.launchReselectProgram")}
          </Button>
        ) : null}
      </div>
    ) : null}
    {view === "list" ? <>
      {!desktop && browser.controls(pending, onImport, !!appAction, () => setAppAction(undefined))}
      {service && <>
      {catalog?.currentKey === false && catalog.writeModelCatalog != null &&
        <p className="border-b py-2 text-xs text-muted-foreground">{t("webAgent.otherKey")}</p>}
      {catalog?.outdated && <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-primary/5 p-3 text-sm">
        {t("webAgent.outdated")}<Button disabled={pending} size="sm" onClick={()=>void changeWriteModelCatalog(true)}>{t("webAgent.sync")}</Button>
      </div>}
      <div className="flex flex-wrap items-center justify-between gap-2 py-4"><span className="min-w-0 break-all font-mono text-xs text-muted-foreground empty:hidden">{tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? activeDesktopProfile?.configuration?.path ?? catalog?.path : catalog?.path}</span><div className="flex min-w-0 flex-wrap items-center gap-1">
        {!desktop && <ImportSwitch tool={tool} onImport={onImport} />}
        {desktop && <>
        {tool === DESKTOP_TOOL.CODEX ? <>
          <LaunchSplitButton icon={Monitor} label={t("agentProviders.launchCodex")} hint={t("agentProviders.launchHint")} reselectLabel={t("agentProviders.launchReselectProgram")} disabled={pending || !auth} onLaunch={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CODEX_APP, "Codex App")} onReselect={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CODEX_APP, "Codex App", true, true)} />
          <LaunchSplitButton icon={TerminalSquare} label={t("agentProviders.launchCodexCli")} hint={t("agentProviders.launchHint")} reselectLabel={t("agentProviders.launchReselectProgram")} disabled={pending || !auth} onLaunch={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CODEX_CLI, "Codex CLI")} onReselect={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CODEX_CLI, "Codex CLI", true, true)} />
        </> : null}
        {tool === DESKTOP_TOOL.CLAUDE ? <LaunchSplitButton icon={TerminalSquare} label={t("agentProviders.launchClaude")} hint={t("agentProviders.launchHint")} reselectLabel={t("agentProviders.launchReselectProgram")} disabled={pending || !auth} onLaunch={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CLAUDE_CODE, "Claude Code")} onReselect={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CLAUDE_CODE, "Claude Code", true, true)} /> : null}
        {tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? <LaunchSplitButton icon={Monitor} label={t("agentProviders.launchClaudeDesktop")} hint={t("agentProviders.launchHint")} reselectLabel={t("agentProviders.launchReselectProgram")} disabled={pending || !auth} onLaunch={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CLAUDE_DESKTOP, "Claude Desktop")} onReselect={() => void launchAgent(DESKTOP_TOOL_LAUNCH_AGENT.CLAUDE_DESKTOP, "Claude Desktop", true, true)} /> : null}
        </>}
        {catalog && <>
        <Button size="sm" variant="outline" disabled={pending || !catalog || (tool === DESKTOP_TOOL.CLAUDE_DESKTOP && !activeDesktopProfile)} onClick={() => edit(tool === DESKTOP_TOOL.CLAUDE_DESKTOP && activeDesktopProfile ? { DESKTOP_PROFILE: activeDesktopProfile.id } : DESKTOP_TOOL_DOCUMENT.PRIMARY)}><FileCode2 className="size-4" />{t(tool === DESKTOP_TOOL.CODEX ? "agentProviders.editToml" : "agentProviders.editConfig")}</Button>
        <Button size="icon" variant="ghost" disabled={pending || !catalog?.backupAt} title={t("agentProviders.restore")} aria-label={t("agentProviders.restore")} onClick={() => void restore()}><RotateCcw className="size-4" /></Button>
        <Button size="icon" variant="ghost" disabled={pending || !auth} title={t("desktopTools.reload")} aria-label={t("desktopTools.reload")} onClick={() => void refresh()}><RefreshCw className={cn("size-4", pending && "animate-spin")} /></Button>
        <Button className="max-sm:order-first" size="sm" disabled={pending || !catalog} onClick={() => setAdding(true)}><Plug className="size-4" />{t("agentProviders.connectCurrentKey")}</Button>
        </>}
      </div></div>
      {tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? <p className="border-t px-3 py-3 text-xs text-muted-foreground">{t(catalog?.modeUnknown ? "webAgent.awaitSwitch" : "agentProviders.desktopRestartHint")}</p> : null}
      {catalog ? <div className="grid grid-cols-1 gap-x-6 gap-y-3 border-t px-3 py-3 sm:grid-cols-2 lg:flex lg:flex-wrap lg:items-center">
        {tool === DESKTOP_TOOL.CODEX ? <>
          <div className="flex items-center gap-3"><Switch id={officialLoginId} checked={preserveOfficialLogin} disabled={pending} onCheckedChange={value => void changeOfficialLogin(value)} aria-describedby={`${officialLoginId}-hint`} /><Label htmlFor={officialLoginId} className="cursor-pointer text-xs" title={t("agentProviders.officialLoginHint")}>{t("agentProviders.preserveOfficialLogin")}</Label><span id={`${officialLoginId}-hint`} className="sr-only">{t("agentProviders.officialLoginHint")}</span></div>
          <div className="flex items-center gap-3">
            <Switch id={standaloneWebSearchId} checked={standaloneWebSearch} disabled={pending} onCheckedChange={value => void changeStandaloneWebSearch(value)} aria-describedby={`${standaloneWebSearchId}-hint`} />
            <Label htmlFor={standaloneWebSearchId} className="cursor-pointer text-xs" title={t("agentProviders.standaloneWebSearchHint")}>{t("agentProviders.standaloneWebSearch")}</Label>
            <span id={`${standaloneWebSearchId}-hint`} className="sr-only">{t("agentProviders.standaloneWebSearchHint")}</span>
          </div>
        </> : null}
        <div className="flex items-center gap-3">
          <Switch id={writeModelCatalogId} checked={writeModelCatalog} disabled={pending} onCheckedChange={value => void changeWriteModelCatalog(value)} aria-describedby={`${writeModelCatalogId}-hint`} />
          <Label htmlFor={writeModelCatalogId} className="cursor-pointer text-xs" title={t(catalogHintKey)}>{t("agentProviders.writeModelCatalog")}</Label>
          <span id={`${writeModelCatalogId}-hint`} className="sr-only">{t(catalogHintKey)}</span>
        </div>
        {tool === DESKTOP_TOOL.CODEX && catalog ? <>
          <div className="flex items-center gap-3">
            <Switch id={unifiedHistoryId} checked={catalog.codexSettings?.unifiedHistory ?? false} disabled={pending} onCheckedChange={enabled => {
              if (enabled) { setMigrateHistory(false); setHistoryConfirm(true); }
              else void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.UNIFIED_HISTORY, enabled: false, migrateExisting: false });
            }} />
            <Label htmlFor={unifiedHistoryId} className="cursor-pointer text-xs">{t("agentProviders.unifiedCodexHistory")}</Label>
          </div>
        </> : null}
      </div> : null}
      {catalog?.codexSettings ? <CodexSettingsSummary settings={catalog.codexSettings} /> : null}
      {catalog && catalog.settings.length > 0 ? <ClaudeSettingsSummary settings={catalog.settings} /> : null}
      {pending && !catalog ? <div className="grid min-h-40 place-items-center"><Loader2 className="size-5 animate-spin" /></div> : null}
      {catalog ? <div className="overflow-x-auto">
        <table className="agent-providers w-full min-w-[720px] table-fixed text-left">
          <colgroup><col className="w-[190px]" /><col /><col className="w-[120px]" /><col className={tool === DESKTOP_TOOL.CODEX ? "w-[156px]" : "w-[240px]"} /></colgroup>
          <thead><tr className="border-y bg-muted/30 text-xs text-muted-foreground"><th className="px-3 py-2.5 font-medium">{t("agentProviders.columns.provider")}</th><th className="px-3 py-2.5 font-medium">{t("agentProviders.columns.address")}</th><th className="px-3 py-2.5 font-medium">{t("agentProviders.columns.protocol")}</th><th className="px-3 py-2.5 text-right font-medium">{t("common.actions")}</th></tr></thead>
          <tbody>{catalog.providers.map(provider => <tr key={provider.id} className={cn("border-b", provider.active && "bg-primary/[0.025]")}>
            <td className={cn("border-l-2 px-3 py-4 align-middle", provider.active ? "border-l-primary" : "border-l-transparent")}>
              <div className="flex items-start gap-2.5">
                <div className="pt-0.5"><ProviderIcon provider={provider} /></div>
                <div className="min-w-0">
                  <p className="break-words text-sm font-semibold leading-5" title={provider.id}>{provider.name}</p>
                  <p className={cn("mt-1 text-xs", provider.endpointKind === DESKTOP_TOOL_ENDPOINT_KIND.OFFICIAL || provider.endpointKind === DESKTOP_TOOL_ENDPOINT_KIND.OFFICIAL_DEFAULT ? "text-emerald-700 dark:text-emerald-400" : "text-muted-foreground")}>{t(`agentProviders.endpointKinds.${provider.endpointKind}`)}</p>
                </div>
              </div>
            </td>
            <td className="px-3 py-4 align-middle"><ProviderAddresses provider={provider} /></td>
            <td className="px-3 py-4 align-middle text-xs text-muted-foreground">{provider.protocol ? PROTOCOL_NAMES[provider.protocol] ?? provider.protocol : t("agentProviders.protocolUnknown")}</td>
            <td className="px-3 py-4 align-middle"><div className="flex flex-wrap items-center justify-end gap-1.5">
              {tool === DESKTOP_TOOL.CODEX || provider.saved ? <>{provider.active ? <span className="inline-flex h-8 min-w-[76px] items-center justify-center gap-1.5 text-xs font-medium"><Check className="size-3.5 text-emerald-600" />{t(tool === DESKTOP_TOOL.CODEX ? "agentProviders.current" : "agentProviders.connectionApplied")}</span> : <Button size="sm" variant="outline" className="h-8 min-w-[76px] shadow-none" disabled={pending} onClick={() => void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.SWITCH, id: provider.id, preserveOfficialLogin, ...(tool === DESKTOP_TOOL.CODEX ? { standaloneWebSearch: searchOnImport, writeModelCatalog: writeCatalogOnImport } : {}) })}><ArrowRightLeft className="size-3.5" />{t("agentProviders.switch")}</Button>}{provider.id !== PROVIDER_CODE.OPENAI ? <Button size="icon" variant="ghost" className="size-8 text-muted-foreground hover:text-destructive" disabled={pending || provider.active || provider.id === catalog.appliedProfile} title={t("agentProviders.delete")} aria-label={t("agentProviders.delete")} onClick={() => setDeleting(provider)}><Trash2 className="size-3.5" /></Button> : <span className="size-8" aria-hidden />}</> : provider.active ? <span className="inline-flex h-8 items-center gap-1.5 text-xs"><Check className="size-3.5 text-emerald-600" />{t("agentProviders.current")}</span> : <Button size="sm" variant="outline" className="h-8 shadow-none" disabled={pending} onClick={() => setOfficialConfirm(true)}><BadgeCheck className="size-3.5" />{t("agentProviders.official")}</Button>}
            </div></td>
          </tr>)}{!catalog.providers.length ? <tr><td colSpan={4} className="py-12 text-center text-sm text-muted-foreground">{t("agentProviders.noProviders")}</td></tr> : null}</tbody>
        </table>
      </div> : null}
      </>}
    </> : <>
      <div className="flex flex-wrap items-center justify-between gap-3 py-4"><Button size="sm" variant="ghost" disabled={pending} onClick={back}><ArrowLeft className="size-4" />{t("agentProviders.back")}</Button><span className="text-sm font-medium">{t(tool === DESKTOP_TOOL.CODEX ? "agentProviders.editToml" : "agentProviders.editConfig")}</span></div>
      {editorFile && auth && service ? <div className="min-w-0 w-full space-y-4"><p className="break-all font-mono text-xs text-muted-foreground">{editorFile.path}</p><NativeConfigEditor editor={service.editNativeConfig} credential={auth.credential} tool={tool} document={document} filename={filename} revision={editorFile.revision} update={setText} pending={pending} onValidityChange={setConfigValid} /><div className="flex justify-end border-t pt-4"><Button disabled={pending || !configValid} onClick={() => void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.EDIT, text }, auth, document)}>{pending ? <Loader2 className="size-4 animate-spin" /> : <Check className="size-4" />}{t("agentProviders.confirm")}</Button></div></div> : null}
    </>}
    </div>
    <Dialog open={historyConfirm} onOpenChange={open => { if (!pending) setHistoryConfirm(open); }}>
      <DialogContent className="tool-config-surface max-w-[440px] gap-0" closeLabel={t("common.close")}>
        <DialogHeader>
          <DialogTitle className="text-sm">{t("agentProviders.unifiedCodexHistory")}</DialogTitle>
          <DialogDescription>{t("agentProviders.unifiedCodexHistoryHint")}</DialogDescription>
        </DialogHeader>
        {desktop && <div className="flex items-center gap-3 px-5 py-4">
          <Switch id={migrateHistoryId} checked={migrateHistory} disabled={pending} onCheckedChange={setMigrateHistory} />
          <Label htmlFor={migrateHistoryId} className="text-xs">{t("agentProviders.migrateCodexHistory")}</Label>
        </div>}
        {desktop && migrateHistory ? <p className="px-5 pb-4 text-xs text-muted-foreground">{t("agentProviders.migrateCodexHistoryHint")}</p> : null}
        <DialogFooter className="py-3">
          <Button size="sm" variant="outline" disabled={pending} onClick={() => setHistoryConfirm(false)}>{t("common.cancel")}</Button>
          <Button size="sm" disabled={pending} onClick={() => void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.UNIFIED_HISTORY, enabled: true, migrateExisting: migrateHistory })}>{t("agentProviders.confirm")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
    {catalog ? <Dialog open={adding} onOpenChange={open => { if (!pending) setAdding(open); }}>
      <DialogContent className="tool-config-surface max-w-[400px] gap-0" closeLabel={t("common.close")}>
        <DialogHeader className="py-4">
          <DialogTitle className="break-words text-sm">{catalog.connectionName}</DialogTitle>
          <DialogDescription>{t("agentProviders.connectCurrentKeyDescription")}</DialogDescription>
        </DialogHeader>
        <DialogFooter className="py-3"><Button size="sm" variant="ghost" className="h-8" disabled={pending} onClick={() => setAdding(false)}>{t("common.cancel")}</Button><Button size="sm" className="h-8" disabled={pending || !auth} onClick={() => void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.CONNECT, preserveOfficialLogin, standaloneWebSearch: tool === DESKTOP_TOOL.CODEX ? searchOnImport : undefined, writeModelCatalog: writeCatalogOnImport }, auth)}>{pending ? <Loader2 className="size-3.5 animate-spin" /> : <ArrowRightLeft className="size-3.5" />}{t("agentProviders.confirm")}</Button></DialogFooter>
      </DialogContent>
    </Dialog> : null}
    <Dialog open={Boolean(deleting)} onOpenChange={open => { if (!open && !pending) setDeleting(null); }}><DialogContent className="tool-config-surface max-w-[400px] gap-0" closeLabel={t("common.close")}><DialogHeader><DialogTitle className="text-sm">{t("agentProviders.delete")}</DialogTitle><DialogDescription>{t("agentProviders.deleteConfirm", { name: deleting?.name })}</DialogDescription></DialogHeader><DialogFooter><Button variant="outline" disabled={pending} onClick={() => setDeleting(null)}>{t("common.close")}</Button><Button variant="destructive" disabled={pending} onClick={() => deleting && void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.DELETE, id: deleting.id })}>{t("agentProviders.confirm")}</Button></DialogFooter></DialogContent></Dialog>
    <Dialog open={officialConfirm} onOpenChange={open => { if (!pending) setOfficialConfirm(open); }}><DialogContent className="tool-config-surface max-w-[440px] gap-0" closeLabel={t("common.close")}><DialogHeader><DialogTitle className="text-sm">{t("agentProviders.official")}</DialogTitle><DialogDescription>{t(tool === DESKTOP_TOOL.CLAUDE_DESKTOP ? "agentProviders.desktopOfficialConfirm" : "agentProviders.officialConfirm")}</DialogDescription></DialogHeader><DialogFooter><Button size="sm" variant="outline" disabled={pending} onClick={() => setOfficialConfirm(false)}>{t("common.cancel")}</Button><Button size="sm" disabled={pending} onClick={() => void writeConfig({ kind: DESKTOP_TOOL_ACTION_KIND.OFFICIAL })}>{t("agentProviders.confirm")}</Button></DialogFooter></DialogContent></Dialog>
    <Dialog open={Boolean(notInstalledAgent)} onOpenChange={open => { if (!open && !pending) closeNotInstalledDialog(); }}>
      <DialogContent className="tool-config-surface max-w-[440px] gap-0" closeLabel={t("common.close")}>
        <DialogHeader className="py-4">
          <DialogTitle className="text-sm">{t("agentProviders.launchNotInstalledTitle", { agent: notInstalledAgent?.name })}</DialogTitle>
          <DialogDescription>{t("agentProviders.launchNotInstalledBody", { agent: notInstalledAgent?.name })}</DialogDescription>
        </DialogHeader>
        {notInstalledAgent ? (
          <div className="space-y-3 px-5 py-4">
            <div className="rounded-md border bg-muted/40 px-3 py-2.5 text-xs text-muted-foreground">
              <div className="font-medium text-foreground">{t("agentProviders.launchInstallGuideLabel")}</div>
              <p className="mt-1 break-words font-mono text-[11px] leading-5">{t(`agentProviders.launchInstallGuides.${notInstalledAgent.agent}`)}</p>
            </div>
            {error ? (
              <div role="alert" className="flex items-start gap-2 rounded-md border border-destructive/20 bg-destructive/5 px-3 py-2 text-xs text-destructive">
                <TriangleAlert className="mt-0.5 size-4 shrink-0" />
                <div className="min-w-0 space-y-1">
                  <div className="break-words font-medium">{error.title}</div>
                  <p className="break-words text-destructive/80">{t("agentProviders.launchInvalidExecutableHint")}</p>
                </div>
              </div>
            ) : null}
          </div>
        ) : null}
        <DialogFooter className="py-3">
          <Button size="sm" variant="outline" disabled={pending} onClick={closeNotInstalledDialog}>{t("common.close")}</Button>
          <Button size="sm" disabled={pending || !notInstalledAgent} onClick={() => notInstalledAgent && void launchAgent(notInstalledAgent.agent, notInstalledAgent.name, true, true)}>
            {t("agentProviders.launchLocateManually")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </div>;
}

function LaunchSplitButton({
  icon: Icon,
  label,
  hint,
  reselectLabel,
  disabled,
  onLaunch,
  onReselect,
}: {
  icon: LucideIcon;
  label: string;
  hint: string;
  reselectLabel: string;
  disabled: boolean;
  onLaunch: () => void;
  onReselect: () => void;
}) {
  return (
    <div className="inline-flex items-center">
      <Button
        size="sm"
        variant="outline"
        className="rounded-r-none border-r-0 focus-visible:z-10"
        disabled={disabled}
        title={hint}
        onClick={onLaunch}
      >
        <Icon className="size-4" />
        {label}
      </Button>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            size="sm"
            variant="outline"
            className="rounded-l-none px-1.5 focus-visible:z-10"
            disabled={disabled}
            title={reselectLabel}
            aria-label={reselectLabel}
          >
            <ChevronDown className="size-3.5" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem onSelect={onReselect}>
            {reselectLabel}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

function ProviderIcon({ provider }: { provider: NativeProvider }) {
  const official = provider.endpointKind === DESKTOP_TOOL_ENDPOINT_KIND.OFFICIAL || provider.endpointKind === DESKTOP_TOOL_ENDPOINT_KIND.OFFICIAL_DEFAULT;
  const Icon = official ? BadgeCheck : provider.endpointKind === DESKTOP_TOOL_ENDPOINT_KIND.LOCAL ? Server : Globe;
  return <Icon className={cn("size-5 shrink-0", official ? "text-emerald-600" : "text-muted-foreground")} />;
}

function CodexSettingsSummary({ settings }: { settings: CodexSettings }) {
  const { t, i18n } = useTranslation("app");
  const fields = [
    { label: DESKTOP_TOOL_SETTING_LABEL.CONTEXT_WINDOW, key: "model_context_window", value: settings.contextWindow, tokens: true },
    { label: DESKTOP_TOOL_SETTING_LABEL.COMPACT_THRESHOLD, key: "model_auto_compact_token_limit", value: settings.compactThreshold, tokens: true },
    { label: DESKTOP_TOOL_SETTING_LABEL.MODEL, key: "model", value: settings.model, tokens: false },
    { label: DESKTOP_TOOL_SETTING_LABEL.REASONING_EFFORT, key: "model_reasoning_effort", value: settings.reasoningEffort, tokens: false },
  ];
  return <dl className="grid grid-cols-2 gap-x-6 gap-y-4 border-t px-3 py-4 lg:grid-cols-4">
    {fields.map(field => <div key={field.key} className="min-w-0"><dt className="text-xs text-muted-foreground" title={field.key}>{t(`agentProviders.settings.${field.label}`)}</dt><dd className={cn("mt-1.5 break-all", field.value === null ? "text-xs text-muted-foreground" : "font-mono text-sm font-medium")}>
      {field.value === null ? t("agentProviders.settings.defaultValue") : field.tokens && /^-?\d+$/.test(field.value) ? <>{new Intl.NumberFormat(i18n.resolvedLanguage ?? "zh").format(BigInt(field.value))}<span className="ml-1.5 font-sans text-[11px] font-normal text-muted-foreground">tokens</span></> : field.value}
    </dd></div>)}
  </dl>;
}

const PROTOCOL_NAMES: Record<string, string> = {
  responses: "Responses", "openai-responses": "Responses",
  chat: "Chat Completions", "openai-completions": "Chat Completions",
  "anthropic-messages": "Messages", "google-generative-ai": "Gemini",
};

function ClaudeSettingsSummary({ settings }: { settings: NativeSetting[] }) {
  const { t, i18n } = useTranslation("app");
  const primary = settings.filter(s => ([
    DESKTOP_TOOL_SETTING_LABEL.CONTEXT_WINDOW,
    DESKTOP_TOOL_SETTING_LABEL.COMPACT_THRESHOLD,
    DESKTOP_TOOL_SETTING_LABEL.MODEL,
  ] as readonly string[]).includes(s.label));
  const extra = settings.filter(s => !primary.includes(s) && s.value !== null);
  const numbers = new Intl.NumberFormat(i18n.resolvedLanguage);

  function display({ label, value }: NativeSetting) {
    if (value === null) return t("agentProviders.settings.claudeDefault");
    if ((label === DESKTOP_TOOL_SETTING_LABEL.CONTEXT_WINDOW || label === DESKTOP_TOOL_SETTING_LABEL.COMPACT_THRESHOLD) && /^\d+$/.test(value)) {
      return <>{numbers.format(BigInt(value))}<span className="ml-1.5 font-sans text-[11px] font-normal text-muted-foreground">tokens</span></>;
    }
    if (label === DESKTOP_TOOL_SETTING_LABEL.DISABLE_1M) {
      if (value === "true" || value === "1") return t("agentProviders.on");
      if (value === "false" || value === "0") return t("agentProviders.off");
    }
    return value;
  }

  function field(setting: NativeSetting) {
    const configured = setting.value !== null;
    return (
      <div key={setting.field} className="min-w-0">
        <dt className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground" title={setting.field}>
          {t(`agentProviders.settings.${setting.label}`)}
          {configured && setting.field.startsWith("env.") && primary.includes(setting) && (
            <span className="rounded bg-muted px-1.5 py-0.5 text-[11px]">{t("agentProviders.settings.envSource")}</span>
          )}
        </dt>
        <dd className={cn("mt-1.5", configured ? "break-all font-mono text-sm font-medium" : "text-xs text-muted-foreground")}>
          {display(setting)}
        </dd>
      </div>
    );
  }

  return (
    <div className="border-t">
      <dl className="grid gap-x-6 gap-y-4 px-3 py-4 sm:grid-cols-3">{primary.map(field)}</dl>
      {extra.length > 0 && (
        <details className="group border-t">
          <summary className="flex cursor-pointer items-center gap-1.5 px-3 py-2.5 text-xs text-muted-foreground hover:text-foreground">
            <ChevronDown className="size-3.5 -rotate-90 group-open:rotate-0" />
            {t("agentProviders.moreSettings")}
          </summary>
          <dl className="grid gap-x-6 gap-y-4 px-3 pb-4 sm:grid-cols-3">{extra.map(field)}</dl>
        </details>
      )}
    </div>
  );
}

function ProviderAddresses({ provider }: { provider: NativeProvider }) {
  const { t } = useTranslation("app");
  const hasLoginModes = provider.endpointKind === DESKTOP_TOOL_ENDPOINT_KIND.OFFICIAL_DEFAULT && provider.addresses.length > 1;
  return <div className="space-y-2">
    {provider.addresses.length ? provider.addresses.map(address => <div key={address} className={cn("grid items-start justify-start gap-x-2", hasLoginModes ? "grid-cols-[52px_minmax(0,max-content)_24px]" : "grid-cols-[minmax(0,max-content)_24px]")}>
      {hasLoginModes ? <span className="text-[11px] leading-6 text-muted-foreground">{address.startsWith("https://chatgpt.com/") ? "ChatGPT" : "API Key"}</span> : null}
      <span className="break-all font-mono text-xs leading-6 text-foreground/75">{address}</span>
      <Button size="icon" variant="ghost" className="size-6 text-muted-foreground" title={t("agentProviders.copyAddress")} aria-label={t("agentProviders.copyAddress")} onClick={() => void navigator.clipboard.writeText(address).then(() => toast.success(t("agentProviders.addressCopied"))).catch(() => toast.error(t("agentProviders.copyFailed")))}><Copy className="size-3" /></Button>
    </div>) : <p className="text-xs text-muted-foreground">{t("agentProviders.addressUnknown")}</p>}
  </div>;
}
