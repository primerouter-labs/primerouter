import { browserError } from "../../api";
import {
  MIHOMO_NODE_PROBE_STATUS,
  MIHOMO_PROBE_KIND,
  type MihomoProbeKind,
} from "../../constants/domain";
import { PartnerWebErrorCode } from "../../constants/error-codes";
import { OperationFailureHistory } from "../operations/operation-failure-history";
import { failureMessage } from "../../i18n/generated/resolve-error";
import i18n from "../../i18n";
import { useEffect, useRef, useState } from "react";
import { AlertTriangle, Check, CircleDot, FolderOpen, Gauge, Globe, Info, Loader2, Network, Plus, RefreshCw, Search, Trash2 } from "lucide-react";
import { deletePartnerProxy, partnerProxies, savePartnerProxy, type PartnerProxyView } from "../../api";
import {
  desktopMihomoFailure, importDesktopMihomo, loadDesktopMihomo, pickDesktopMihomoConfig, probeDesktopMihomoDelay, probeDesktopMihomoNode,
  type DesktopMihomoConfig, type DesktopMihomoNodeProbe, type DesktopMihomoProxy
} from "../../api/desktop-mihomo";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "../../components/ui/tooltip";
import type { Translate } from "../../domain/llm-provider";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { currentIntlLocale } from "../../i18n/format";

type Props = { t: Translate; onSaved: () => Promise<void> };
type Node = DesktopMihomoConfig["nodes"][number];
type RemovalTarget = { nodeId: string; name: string; proxy: PartnerProxyView };
type RemovalResult = { removed: number; total: number; errors: Array<{ name: string; message: string }> };
const PROBE_CONCURRENCY = 20;
type ProbeKind = MihomoProbeKind;
type ProbeProgress = { completed: number; total: number };
type NodeProbeResult = Omit<DesktopMihomoNodeProbe, "connectedIp"> & { connectedIp?: string | null };
type ProbeTarget = { nodeId: string; revision: string | null; identity: string };
const LOCAL_NODE_PROBE_STATUS = {
  QUEUED: "queued",
  RUNNING: "running",
} as const;

type NodeProbeState = {
  target: ProbeTarget;
  status: DesktopMihomoNodeProbe["status"] | (typeof LOCAL_NODE_PROBE_STATUS)[keyof typeof LOCAL_NODE_PROBE_STATUS];
  elapsedMillis: number | null;
  connectedIp?: string | null;
  checkedAtUnix: number | null;
};

function mergeProbeStates(current: Record<string, NodeProbeState>, targets: Map<string, ProbeTarget>, results: NodeProbeResult[]) {
  const next = Object.fromEntries(Object.entries(current).filter(([id, state]) => targets.get(id) === state.target));
  for (const result of results) {
    const target = targets.get(result.nodeId);
    if (!target || result.revision !== target.revision) continue;
    const local = next[result.nodeId];
    if (local?.status === LOCAL_NODE_PROBE_STATUS.QUEUED || local?.status === LOCAL_NODE_PROBE_STATUS.RUNNING) continue;
    if (local?.checkedAtUnix != null && local.checkedAtUnix >= result.checkedAtUnix) continue;
    next[result.nodeId] = { target, status: result.status, elapsedMillis: result.elapsedMillis, connectedIp: result.connectedIp, checkedAtUnix: result.checkedAtUnix };
  }
  return next;
}

export function ClashNodesPage({ t, onSaved }: Props) {
  const [config, setConfig] = useState<DesktopMihomoConfig | null>(null);
  const [proxies, setProxies] = useState<PartnerProxyView[]>([]);
  const [inventoryReady, setInventoryReady] = useState(false);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [removeTargets, setRemoveTargets] = useState<RemovalTarget[] | null>(null);
  const [removeResult, setRemoveResult] = useState<RemovalResult | null>(null);
  const [loadError, setLoadError] = useState<unknown>(null);
  const [importError, setImportError] = useState<unknown>(null);
  const loadFailure = desktopMihomoFailure(loadError);
  const importFailure = desktopMihomoFailure(importError);
  const [apiError, setApiError] = useState<string | null>(null);
  const [failures, setFailures] = useState<Array<{ name: string; message: string }>>([]);
  const [pending, setPending] = useState<DesktopMihomoProxy[]>([]);
  const [importedCount, setImportedCount] = useState<number | null>(null);
  const [refreshFailed, setRefreshFailed] = useState(false);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [probeStates, setProbeStates] = useState<Record<string, NodeProbeState>>({});
  const [delayStates, setDelayStates] = useState<Record<string, NodeProbeState>>({});
  const [testingKind, setTestingKind] = useState<ProbeKind | null>(null);
  const testing = testingKind !== null;
  const [probeProgress, setProbeProgress] = useState<Record<ProbeKind, ProbeProgress | null>>({
    [MIHOMO_PROBE_KIND.TCP]: null,
    [MIHOMO_PROBE_KIND.DELAY]: null,
  });
  const probeTargets = useRef(new Map<string, ProbeTarget>());
  const probeRun = useRef<object | null>(null);
  const operation = useRef(false);
  const mounted = useRef(false);
  const refreshRef = useRef<(quiet?: boolean) => Promise<void>>(async () => {});
  const callbacks = useRef({ t, onSaved });
  callbacks.current = { t, onSaved };

  async function readSnapshot(configPath?: string) {
    const [source, inventory] = await Promise.allSettled([loadDesktopMihomo(configPath), partnerProxies()]);
    if (!mounted.current) return;
    if (source.status === "fulfilled") {
      const targets = new Map<string, ProbeTarget>();
      for (const node of source.value.nodes) {
        if (source.value.entries.some((entry) => entry.nodeId === node.id && !entry.available)) continue;
        const identity = JSON.stringify([source.value.configPath, node.id, node.probeRevision, node.name, node.kind, node.provider]);
        const previous = probeTargets.current.get(node.id);
        targets.set(node.id, previous?.identity === identity ? previous : { nodeId: node.id, revision: node.probeRevision, identity });
      }
      probeTargets.current = targets;
      setProbeStates((current) => mergeProbeStates(current, targets, source.value.nodeProbes));
      setDelayStates((current) => mergeProbeStates(current, targets, source.value.nodeDelays ?? []));
      setConfig(source.value);
      setLoadError(null);
      const ids = new Set([...source.value.nodes.map((node) => node.id), ...source.value.entries.map((entry) => entry.nodeId)]);
      setSelected((current) => new Set(Array.from(current).filter((id) => ids.has(id))));
    } else {
      probeTargets.current = new Map();
      setProbeStates({});
      setDelayStates({});
      setLoadError(source.reason ?? true);
    }
    if (inventory.status === "fulfilled") {
      setProxies(inventory.value);
      setInventoryReady(true);
      setApiError(null);
    } else {
      setInventoryReady(false);
      setApiError(displayApiErrorMessage(inventory.reason));
    }
  }

  async function refresh(choose = false, quiet = false) {
    if (operation.current || (!quiet && (probeRun.current || locked))) return;
    operation.current = true;
    if (!quiet) setLoading(true);
    try {
      const path = choose ? await pickDesktopMihomoConfig() : undefined;
      if (path === null || !mounted.current) return;
      await readSnapshot(path);
    } catch (error) {
      if (mounted.current) setLoadError(error ?? true);
    } finally {
      operation.current = false;
      if (mounted.current && !quiet) setLoading(false);
    }
  }
  refreshRef.current = (quiet = false) => refresh(false, quiet);

  useEffect(() => {
    mounted.current = true;
    void refreshRef.current();
    const refreshVisible = () => { if (!document.hidden) void refreshRef.current(true); };
    const timer = window.setInterval(refreshVisible, 5_000);
    document.addEventListener("visibilitychange", refreshVisible);
    return () => {
      mounted.current = false;
      probeRun.current = null;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", refreshVisible);
    };
  }, []);

  const entries = new Map(config?.entries.map((entry) => [entry.nodeId, entry]));
  const savedFor = (id: string) => {
    const entry = entries.get(id);
    return entry ? proxies.find((proxy) => proxy.host === "127.0.0.1" && proxy.port === entry.port && proxy.username === entry.username) : undefined;
  };
  const rows: Node[] = [...(config?.nodes ?? [])];
  const knownIds = new Set(rows.map((node) => node.id));
  config?.entries.forEach((entry) => {
    if (!knownIds.has(entry.nodeId) && savedFor(entry.nodeId)) rows.push({ id: entry.nodeId, name: entry.nodeName, kind: "-", provider: null, sourceName: null, serverAddress: null, probeRevision: null });
  });
  const filtered = rows.filter((node) => `${node.name} ${node.sourceName ?? ""} ${node.provider ?? ""} ${node.kind} ${node.serverAddress ?? ""}`.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()));
  const eligible = (node: Node) => knownIds.has(node.id) && entries.get(node.id)?.available !== false;
  const selectableIds = new Set(rows.filter((node) => eligible(node) || savedFor(node.id)).map((node) => node.id));
  const eligibleIds = new Set(rows.filter(eligible).map((node) => node.id));
  const selectedIds = Array.from(selected).filter((id) => selectableIds.has(id));
  const unsavedSelectedIds = selectedIds.filter((id) => eligibleIds.has(id) && !savedFor(id));
  const savedSelectedIds = selectedIds.filter((id) => savedFor(id));
  const testIds = selectedIds.length ? selectedIds.filter((id) => eligibleIds.has(id)) : filtered.filter(eligible).map((node) => node.id);
  const locked = saving || removing || removeTargets !== null || pending.length > 0 || refreshFailed || testing;

  function confirmRemoval(ids: string[]) {
    if (operation.current || probeRun.current || locked || loading || !inventoryReady) return;
    const targets = ids.flatMap((nodeId) => {
      const proxy = savedFor(nodeId);
      const node = rows.find((row) => row.id === nodeId);
      return proxy && node ? [{ nodeId, name: node.name, proxy }] : [];
    });
    if (targets.length) setRemoveTargets(targets);
  }

  async function removeSelected() {
    if (!removeTargets?.length || operation.current || probeRun.current) return;
    operation.current = true;
    setRemoving(true);
    setImportedCount(null);
    setImportError(null);
    setRemoveResult(null);
    const result: RemovalResult = { removed: 0, total: removeTargets.length, errors: [] };
    const removedIds = new Set<string>();
    try {
      const inventory = await partnerProxies();
      for (const target of removeTargets) {
        try {
          const proxy = inventory.find((item) => item.proxyId === target.proxy.proxyId);
          if (proxy) {
            if (proxy.host !== target.proxy.host || proxy.port !== target.proxy.port || proxy.username !== target.proxy.username) {
              result.errors.push({ name: target.name, message: callbacks.current.t("proxies:mihomo.removeChanged") });
              continue;
            }
            if (proxy.accountCount > 0) {
              result.errors.push({ name: target.name, message: callbacks.current.t("proxies:mihomo.unbindBeforeRemove") });
              continue;
            }
            await deletePartnerProxy(proxy.proxyId);
          }
          removedIds.add(target.nodeId);
          result.removed += 1;
        } catch (error) {
          result.errors.push({ name: target.name, message: displayApiErrorMessage(error) });
        }
      }
    } catch (error) {
      result.errors.push({ name: "", message: displayApiErrorMessage(error) });
    } finally {
      await readSnapshot();
      try {
        await callbacks.current.onSaved();
      } catch (error) {
        result.errors.push({ name: "", message: displayApiErrorMessage(error) });
      }
      operation.current = false;
      if (mounted.current) {
        setSelected((current) => new Set(Array.from(current).filter((id) => !removedIds.has(id))));
        setRemoveResult(result);
        setRemoveTargets(null);
        setRemoving(false);
      }
    }
  }

  async function probeNodes(ids: string[], kind: ProbeKind) {
    if (!mounted.current || operation.current || probeRun.current || locked || loading || loadError) return;
    const targets = ids.flatMap((id) => {
      const target = probeTargets.current.get(id);
      return target ? [target] : [];
    });
    if (!targets.length) return;
    const run = {};
    probeRun.current = run;
    const isCurrent = () => mounted.current && probeRun.current === run;
    const setStates = kind === MIHOMO_PROBE_KIND.TCP ? setProbeStates : setDelayStates;
    const updateProgress = (completed: number) => setProbeProgress((current) => ({ ...current, [kind]: { completed, total: targets.length } }));
    setTestingKind(kind);
    updateProgress(0);
    setStates((current) => {
      const next = { ...current };
      for (const target of targets) next[target.nodeId] = { target, status: LOCAL_NODE_PROBE_STATUS.QUEUED, elapsedMillis: null, connectedIp: null, checkedAtUnix: current[target.nodeId]?.checkedAtUnix ?? null };
      return next;
    });
    let cursor = 0;
    let completed = 0;
    async function worker() {
      while (isCurrent() && cursor < targets.length) {
        const target = targets[cursor++];
        if (probeTargets.current.get(target.nodeId) === target) {
          setStates((current) => ({ ...current, [target.nodeId]: { ...current[target.nodeId], target, status: LOCAL_NODE_PROBE_STATUS.RUNNING, elapsedMillis: null } }));
          let result: NodeProbeResult;
          try {
            result = kind === MIHOMO_PROBE_KIND.TCP ? await probeDesktopMihomoNode(target.nodeId) : await probeDesktopMihomoDelay(target.nodeId);
          } catch (error) {
            console.error(`Desktop Mihomo ${kind} probe failed for node ${target.nodeId}`, error);
            result = { nodeId: target.nodeId, status: MIHOMO_NODE_PROBE_STATUS.FAILED, elapsedMillis: null, connectedIp: null, checkedAtUnix: Math.floor(Date.now() / 1_000), revision: target.revision };
          }
          if (!isCurrent()) return;
          if (probeTargets.current.get(target.nodeId) === target) {
            setStates((current) => {
              const next = { ...current };
              // Native may have observed a new source revision before the next snapshot.
              if (result.nodeId !== target.nodeId || result.revision !== target.revision) delete next[target.nodeId];
              else next[target.nodeId] = { target, status: result.status, elapsedMillis: result.elapsedMillis, connectedIp: result.connectedIp, checkedAtUnix: result.checkedAtUnix };
              return next;
            });
          }
        }
        if (!isCurrent()) return;
        updateProgress(++completed);
      }
    }
    // Only these workers invoke native probes; queued nodes never create promises upfront.
    await Promise.all(Array.from({ length: Math.min(PROBE_CONCURRENCY, targets.length) }, () => worker()));
    if (isCurrent()) {
      probeRun.current = null;
      setTestingKind(null);
    }
  }

  function probeLabel(state: NodeProbeState | undefined, kind: ProbeKind = MIHOMO_PROBE_KIND.TCP) {
    if (!state) return t("proxies:mihomo.probe.untested");
    if (state.status === MIHOMO_NODE_PROBE_STATUS.SUCCESS && state.elapsedMillis !== null) return state.elapsedMillis < 1 ? "<1 ms" : `${Math.round(state.elapsedMillis)} ms`;
    switch (state.status) {
      case LOCAL_NODE_PROBE_STATUS.QUEUED: return t("proxies:mihomo.probe.queued");
      case LOCAL_NODE_PROBE_STATUS.RUNNING: return t("proxies:mihomo.probe.running");
      case MIHOMO_NODE_PROBE_STATUS.TIMEOUT: return t("proxies:mihomo.probe.timeout");
      case MIHOMO_NODE_PROBE_STATUS.DNS_FAILED: return t("proxies:mihomo.probe.dnsFailed");
      case MIHOMO_NODE_PROBE_STATUS.UNAVAILABLE: return t(kind === MIHOMO_PROBE_KIND.TCP ? "proxies:mihomo.probe.unavailable" : "proxies:mihomo.delay.unavailable");
      case MIHOMO_NODE_PROBE_STATUS.UNSUPPORTED: return t(kind === MIHOMO_PROBE_KIND.TCP ? "proxies:mihomo.probe.unsupported" : "proxies:mihomo.delay.unsupported");
      default: return t("proxies:mihomo.probe.failed");
    }
  }

  async function importSelected() {
    if (operation.current || probeRun.current || (!pending.length && !refreshFailed && (!unsavedSelectedIds.length || loadError || !inventoryReady))) return;
    operation.current = true;
    setSaving(true);
    setImportError(null);
    setRemoveResult(null);
    setFailures([]);
    if (!pending.length && !refreshFailed) setImportedCount(null);
    try {
      if (!refreshFailed || pending.length) {
        const items = pending.length ? pending : await importDesktopMihomo(unsavedSelectedIds);
        if (!items.length) throw browserError(PartnerWebErrorCode.PARTNER_WEB_PROXY_VERIFICATION_FAILED);
        if (!pending.length && mounted.current) setImportedCount(items.length);
        if (mounted.current) setPending(items);
        const remaining: DesktopMihomoProxy[] = [];
        const errors: Array<{ name: string; message: string }> = [];
        try {
          // Refresh inventory for retries whose earlier save response may have been lost.
          const existing = await partnerProxies();
          for (const item of items) {
            try {
              const match = existing.find((proxy) => proxy.host === item.host && proxy.port === item.port && proxy.username === item.username);
              const saved = await savePartnerProxy({ ...item, ...(match ? { proxyId: match.proxyId } : {}) });
              existing.push(saved);
            } catch (error) {
              remaining.push(item);
              errors.push({ name: item.displayName, message: displayApiErrorMessage(error) });
            }
          }
        } catch (error) {
          remaining.push(...items);
          errors.push({ name: "", message: displayApiErrorMessage(error) });
        }
        if (mounted.current) {
          setPending(remaining);
          setFailures(errors);
          if (!remaining.length) setSelected(new Set());
        }
      }
      try {
        await callbacks.current.onSaved();
        if (mounted.current) {
          setRefreshFailed(false);
          setRefreshError(null);
        }
      } catch (error) {
        console.error("Failed to refresh proxies after Mihomo import", error);
        if (mounted.current) {
          setRefreshFailed(true);
          setRefreshError(displayApiErrorMessage(error));
        }
      }
      await readSnapshot();
    } catch (error) {
      if (mounted.current) setImportError(error ?? true);
    } finally {
      operation.current = false;
      if (mounted.current) setSaving(false);
    }
  }

  const tcpProgress = probeProgress[MIHOMO_PROBE_KIND.TCP];
  const delayProgress = probeProgress[MIHOMO_PROBE_KIND.DELAY];

  return <TooltipProvider><section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border/70 bg-card shadow-sm">
    <div className="partner-list-controls shrink-0">
    <div className="shrink-0 space-y-3 border-b px-4 py-3">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0"><h2 className="text-sm font-semibold">{t("proxies:mihomo.title")}</h2><p className="mt-1 text-xs text-muted-foreground">{t("proxies:mihomo.description")}</p></div>
        <div className="flex shrink-0 gap-1">
          <Button size="icon" variant="outline" disabled={loading || locked} title={t("proxies:chooseFile")} aria-label={t("proxies:chooseFile")} onClick={() => void refresh(true)}><FolderOpen /></Button>
          <Button size="icon" variant="outline" disabled={loading || locked} title={t("proxies:mihomo.detect")} aria-label={t("proxies:mihomo.detect")} onClick={() => void refresh()}>{loading ? <Loader2 className="animate-spin" /> : <RefreshCw />}</Button>
        </div>
      </div>
      {config ? <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground"><Badge tone={config.engineRunning ? "success" : "neutral"}>{t(config.engineRunning ? "proxies:mihomo.running" : "proxies:mihomo.onDemand")}</Badge><span>{config.version}</span><span className="break-all">{config.controllerUrl}</span><code className="w-full truncate" title={config.configPath}>{config.configPath}</code></div> : null}
      {config ? <OperationFailureHistory history={config.operationHistory} /> : null}
      {loadError || importError || apiError ? <div role="alert" className="space-y-1 text-xs text-destructive">{loadError ? <p>{failureMessage(i18n.resolvedLanguage, loadFailure)}</p> : null}{importError ? <p>{failureMessage(i18n.resolvedLanguage, importFailure)}</p> : null}{apiError ? <p>{apiError}</p> : null}</div> : null}
    </div>
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-b bg-muted/10 px-4 py-2.5">
      <div className="relative min-w-0 flex-1 sm:max-w-sm"><Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" /><Input className="pl-9" value={search} placeholder={t("proxies:mihomo.search")} aria-label={t("proxies:mihomo.search")} onChange={(event) => setSearch(event.currentTarget.value)} /></div>
      <span className="text-xs text-muted-foreground">{t("proxies:selectedCount", { count: selectedIds.length })}</span>
      <Tooltip><TooltipTrigger asChild><span className="ml-auto inline-flex max-w-full"><Button size="sm" variant="outline" className="h-auto min-h-9 max-w-full whitespace-normal" disabled={locked || loading || Boolean(loadError) || !testIds.length} onClick={() => void probeNodes(testIds, MIHOMO_PROBE_KIND.TCP)}>{testingKind === MIHOMO_PROBE_KIND.TCP ? <Loader2 className="animate-spin" /> : <Gauge />}{t("proxies:mihomo.probe.test")}</Button></span></TooltipTrigger><TooltipContent>{t("proxies:mihomo.probe.batchDetails")}</TooltipContent></Tooltip>
      {tcpProgress ? <span role="status" aria-label={t("proxies:mihomo.probe.test")} className="text-xs tabular-nums text-muted-foreground">{t("proxies:mihomo.probe.progress", tcpProgress)}</span> : null}
      <Tooltip><TooltipTrigger asChild><span className="inline-flex max-w-full"><Button size="sm" variant="outline" className="h-auto min-h-9 max-w-full whitespace-normal" disabled={locked || loading || Boolean(loadError) || !testIds.length} onClick={() => void probeNodes(testIds, MIHOMO_PROBE_KIND.DELAY)}>{testingKind === MIHOMO_PROBE_KIND.DELAY ? <Loader2 className="animate-spin" /> : <Globe />}{t("proxies:mihomo.delay.test")}</Button></span></TooltipTrigger><TooltipContent><p>{t("proxies:mihomo.delay.details")}</p><p>{t("proxies:mihomo.probe.batchDetails")}</p></TooltipContent></Tooltip>
      {delayProgress ? <span role="status" aria-label={t("proxies:mihomo.delay.test")} className="text-xs tabular-nums text-muted-foreground">{t("proxies:mihomo.delay.progress", delayProgress)}</span> : null}
      <Button size="sm" variant="outline" className="h-auto min-h-9 max-w-full whitespace-normal text-destructive" disabled={locked || loading || !inventoryReady || !savedSelectedIds.length} onClick={() => confirmRemoval(savedSelectedIds)}><Trash2 />{t("proxies:mihomo.removeSelected")}</Button>
      <Button size="sm" className="h-auto min-h-9 max-w-full whitespace-normal" disabled={saving || loading || testing || removing || removeTargets !== null || (!pending.length && !refreshFailed && (!unsavedSelectedIds.length || Boolean(loadError) || !inventoryReady))} onClick={() => void importSelected()}>{saving ? <Loader2 className="animate-spin" /> : pending.length || refreshFailed ? <RefreshCw /> : <Plus />}{t(saving ? "proxies:mihomo.saving" : pending.length ? "proxies:mihomo.retrySave" : refreshFailed ? "common:refresh" : "proxies:mihomo.addSelected")}</Button>
    </div>
    {importedCount !== null ? <div role="status" className="shrink-0 space-y-1 border-b px-4 py-2 text-xs"><p className={pending.length ? "text-destructive" : "text-muted-foreground"}>{t(pending.length ? "proxies:mihomo.partialSave" : "proxies:mihomo.allSaved", { saved: importedCount - pending.length, total: importedCount })}</p>{failures.map((failure, index) => <p className="break-words text-destructive" key={index}>{failure.name ? `${failure.name}: ` : ""}{failure.message}</p>)}{refreshFailed ? <p className="text-destructive">{t("proxies:mihomo.refreshFailed")}{refreshError ? ` (${refreshError})` : ""}</p> : null}</div> : null}
    {removeResult ? <div role="status" className="shrink-0 space-y-1 border-b px-4 py-2 text-xs"><p>{t("proxies:mihomo.removeResult", { removed: removeResult.removed, total: removeResult.total })}</p>{removeResult.errors.map((error, index) => <p className="break-words text-destructive" key={index}>{error.name ? `${error.name}: ` : ""}{error.message}</p>)}</div> : null}
    </div>
    <div className="min-h-0 flex-1 overflow-auto">
      {filtered.length ? <Table><TableHeader><TableRow>
        <TableHead className="w-10" /><TableHead>{t("proxies:name")}</TableHead><TableHead>{t("proxies:mihomo.provider")}</TableHead><TableHead>{t("proxies:protocol")}</TableHead><TableHead>{t("proxies:endpoint")}</TableHead><TableHead>{t("proxies:mihomo.status")}</TableHead>
        <TableHead><div className="flex items-center gap-1.5">{t("proxies:mihomo.probe.column")}<Tooltip><TooltipTrigger asChild><button type="button" className="inline-flex size-6 shrink-0 items-center justify-center rounded-sm focus-visible:outline focus-visible:outline-2" aria-label={t("proxies:mihomo.probe.details")}><Info className="size-3.5" /></button></TooltipTrigger><TooltipContent>{t("proxies:mihomo.probe.details")}</TooltipContent></Tooltip></div></TableHead>
        <TableHead><div className="flex items-center gap-1.5">{t("proxies:mihomo.delay.column")}<Tooltip><TooltipTrigger asChild><button type="button" className="inline-flex size-6 shrink-0 items-center justify-center rounded-sm focus-visible:outline focus-visible:outline-2" aria-label={t("proxies:mihomo.delay.details")}><Info className="size-3.5" /></button></TooltipTrigger><TooltipContent>{t("proxies:mihomo.delay.details")}</TooltipContent></Tooltip></div></TableHead>
        <TableHead className="w-14">{t("proxies:actions")}</TableHead>
      </TableRow></TableHeader><TableBody>{filtered.map((node) => {
        const entry = entries.get(node.id);
        const saved = savedFor(node.id);
        const missing = !knownIds.has(node.id) || entry?.available === false;
        const active = Boolean(saved && entry?.active && config?.engineRunning && !missing);
        const status = missing ? "proxies:mihomo.missing" : active ? "proxies:mihomo.active" : saved ? "proxies:mihomo.added" : "proxies:mihomo.notAdded";
        const probe = probeStates[node.id];
        const delay = delayStates[node.id];
        return <TableRow key={node.id}>
          <TableCell><Checkbox aria-label={t("proxies:selectProxy", { name: node.name })} checked={selectedIds.includes(node.id)} disabled={locked || loading || !selectableIds.has(node.id)} onCheckedChange={(checked) => setSelected((current) => { const next = new Set(Array.from(current).filter((id) => selectableIds.has(id))); if (checked === true) next.add(node.id); else next.delete(node.id); return next; })} /></TableCell>
          <TableCell className="max-w-80 break-words font-medium">{node.name}</TableCell><TableCell className="max-w-48 break-words text-xs text-muted-foreground">{node.sourceName ?? node.provider ?? "-"}</TableCell><TableCell className="text-xs">{node.kind.toUpperCase()}</TableCell>
          <TableCell className="min-w-48 max-w-80 text-xs">
            <div className="text-muted-foreground">{t("proxies:mihomo.serverAddress")}</div>
            <div className="break-all font-mono">{node.serverAddress ?? "-"}</div>
            {saved && entry ? <><div className="mt-1 text-muted-foreground">{t("proxies:mihomo.localEndpoint")}</div><div className="font-mono">{`127.0.0.1:${entry.port}`}</div></> : null}
          </TableCell>
          <TableCell>
            <span className={`inline-flex min-h-6 items-center gap-1.5 whitespace-nowrap text-xs ${missing ? "font-medium text-amber-700" : saved ? "font-medium text-emerald-700" : "text-muted-foreground"}`}>
              <span className="inline-flex size-3.5 shrink-0" aria-hidden="true">{missing ? <AlertTriangle className="size-3.5" /> : active ? <CircleDot className="size-3.5" /> : saved ? <Check className="size-3.5" /> : null}</span>
              {t(status)}
            </span>
          </TableCell>
          <TableCell className="min-w-52">
            <div className="flex items-center gap-2 text-xs">
              <div className="flex min-w-12 items-center gap-1.5 tabular-nums">{probe?.status === LOCAL_NODE_PROBE_STATUS.RUNNING ? <Loader2 className="size-3 animate-spin" /> : null}{probeLabel(probe)}</div>
              <Tooltip>
                <TooltipTrigger asChild><span className="inline-flex shrink-0"><Button size="sm" variant="ghost" className="h-7 whitespace-nowrap px-1.5" disabled={locked || loading || Boolean(loadError) || missing} aria-label={t("proxies:mihomo.probe.retest", { name: node.name })} onClick={() => void probeNodes([node.id], MIHOMO_PROBE_KIND.TCP)}><Gauge className="size-4" />{t("proxies:mihomo.probe.testOne")}</Button></span></TooltipTrigger>
                <TooltipContent>{t("proxies:mihomo.probe.retest", { name: node.name })}</TooltipContent>
              </Tooltip>
            </div>
            {probe?.status === MIHOMO_NODE_PROBE_STATUS.SUCCESS && probe.connectedIp ? <div className="mt-1 break-all text-[11px] text-muted-foreground">{t("proxies:mihomo.probe.connectedIp")}: <span className="font-mono">{probe.connectedIp}</span></div> : null}
            {probe?.checkedAtUnix != null ? <time className="mt-1 block whitespace-nowrap text-[11px] text-muted-foreground" dateTime={new Date(probe.checkedAtUnix * 1_000).toISOString()}>{t("proxies:mihomo.probe.lastChecked", { time: new Date(probe.checkedAtUnix * 1_000).toLocaleString(currentIntlLocale()) })}</time> : null}
          </TableCell>
          <TableCell className="min-w-52">
            <div className="flex items-center gap-2 text-xs">
              <div className="flex min-w-12 items-center gap-1.5 tabular-nums">{delay?.status === LOCAL_NODE_PROBE_STATUS.RUNNING ? <Loader2 className="size-3 animate-spin" /> : null}{probeLabel(delay, MIHOMO_PROBE_KIND.DELAY)}</div>
              <Tooltip>
                <TooltipTrigger asChild><span className="inline-flex shrink-0"><Button size="sm" variant="ghost" className="h-7 whitespace-nowrap px-1.5" disabled={locked || loading || Boolean(loadError) || missing} aria-label={t("proxies:mihomo.delay.retest", { name: node.name })} onClick={() => void probeNodes([node.id], MIHOMO_PROBE_KIND.DELAY)}><Globe className="size-4" />{t("proxies:mihomo.delay.testOne")}</Button></span></TooltipTrigger>
                <TooltipContent><p>{t("proxies:mihomo.delay.retest", { name: node.name })}</p><p>{t("proxies:mihomo.delay.details")}</p></TooltipContent>
              </Tooltip>
            </div>
            {delay?.checkedAtUnix != null ? <time className="mt-1 block whitespace-nowrap text-[11px] text-muted-foreground" dateTime={new Date(delay.checkedAtUnix * 1_000).toISOString()}>{t("proxies:mihomo.probe.lastChecked", { time: new Date(delay.checkedAtUnix * 1_000).toLocaleString(currentIntlLocale()) })}</time> : null}
          </TableCell>
          <TableCell className="whitespace-nowrap">{saved ? <Tooltip><TooltipTrigger asChild><span className="inline-flex"><Button size="sm" variant="ghost" className="h-8 whitespace-nowrap px-2 text-destructive" disabled={locked || loading || !inventoryReady || saved.accountCount > 0} aria-label={t("proxies:mihomo.removeNode", { name: node.name })} onClick={() => confirmRemoval([node.id])}><Trash2 className="size-4" />{t("proxies:mihomo.remove")}</Button></span></TooltipTrigger><TooltipContent>{saved.accountCount > 0 ? t("proxies:mihomo.unbindBeforeRemove") : t("proxies:mihomo.removeNode", { name: node.name })}</TooltipContent></Tooltip> : null}</TableCell>
        </TableRow>;
      })}</TableBody></Table> : <div className="grid place-items-center px-4 py-16 text-center text-sm text-muted-foreground">{loading && !config ? <Loader2 className="size-6 animate-spin" /> : <><Network className="mb-3 size-7" /><p>{t(rows.length ? "proxies:noResults" : "proxies:mihomo.noNodes")}</p></>}</div>}
    </div>
    <Dialog open={removeTargets !== null} onOpenChange={(open) => { if (!open && !removing) setRemoveTargets(null); }}>
      <DialogContent className="max-w-md gap-4 p-5" showCloseButton={false} onEscapeKeyDown={(event) => { if (removing) event.preventDefault(); }} onPointerDownOutside={(event) => { if (removing) event.preventDefault(); }}>
        <DialogTitle className="text-sm">{t("proxies:mihomo.removeTitle", { count: removeTargets?.length ?? 0 })}</DialogTitle>
        <DialogDescription className="text-xs">{t("proxies:mihomo.removeDescription")}</DialogDescription>
        <ul className="max-h-48 space-y-1 overflow-y-auto text-xs">{removeTargets?.map((target) => <li className="break-words" key={target.nodeId}>{target.name}{target.proxy.accountCount > 0 ? <span className="ml-2 text-destructive">{t("proxies:mihomo.unbindBeforeRemove")}</span> : null}</li>)}</ul>
        <DialogFooter><Button variant="outline" disabled={removing} onClick={() => setRemoveTargets(null)}>{t("common:cancel")}</Button><Button variant="destructive" disabled={removing} onClick={() => void removeSelected()}>{removing ? <Loader2 className="animate-spin" /> : <Trash2 />}{t("proxies:mihomo.confirmRemove")}</Button></DialogFooter>
      </DialogContent>
    </Dialog>
  </section></TooltipProvider>;
}
