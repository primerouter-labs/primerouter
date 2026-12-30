import { useEffect, useMemo, useState } from "react";
import { Activity, ArrowDownUp, Ban, CheckCircle2, ChevronLeft, ChevronRight, Clock3, Copy, Download, FileUp, MoreHorizontal, RotateCcw, Network, Pencil, Play, Plus, Search, ShieldCheck, SlidersHorizontal, Trash2, Users, XCircle } from "lucide-react";
import { partnerProxyPage, type PartnerLlmAccountLifecycleView, type PartnerProxyListQuery, type PartnerProxyView } from "../../api";
import {
  ACCOUNT_EGRESS_SOURCE,
  EFFECTIVE_PROXY_KIND,
  PARTNER_PROXY_FALLBACK_MODE,
  PARTNER_PROXY_PROBE_STATUS,
  PARTNER_PROXY_PROTOCOL,
  PARTNER_PROXY_QUALITY_STATUS,
  PROXY_LIST_SORT_BY,
  PROXY_LIST_SORT_ORDER,
  PROXY_LIST_STATUS,
} from "../../constants/domain";
import { currentConnectionMetrics } from "../../domain/connection-metrics";
import { desktopMihomoAvailable, isManagedMihomoProxy } from "../../api/desktop-mihomo";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../../components/ui/dropdown-menu";
import { Input } from "../../components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { Switch } from "../../components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import type { Translate } from "../../domain/llm-provider";
import { isProxyExpiringSoon, resolveEffectiveProxy } from "../../domain/proxy-runtime";
import { formatLocaleDateTime } from "../../i18n/format";

type Props = {
  accounts: PartnerLlmAccountLifecycleView[];
  proxies: PartnerProxyView[]; busy: boolean; t: Translate;
  onAdd: () => void; onMihomo: () => void; onDataImport: () => void; onDataExport: (proxies: PartnerProxyView[]) => void;
  onCopy: (proxy: PartnerProxyView) => void; onProbeAll: (ids: string[]) => void;
  onQualityAll: (ids: string[]) => void; onBatchUpdate: (ids: string[]) => void;
  onDeleteAll: (proxies: PartnerProxyView[]) => void; onEdit: (proxy: PartnerProxyView) => void;
  onDelete: (proxy: PartnerProxyView) => void; onProbe: (proxy: PartnerProxyView) => void;
  onQualityCheck: (proxy: PartnerProxyView) => void; onStatusChange: (proxy: PartnerProxyView, enabled: boolean) => void;
  onAccounts: (proxy: PartnerProxyView) => void; onError: (error: unknown) => void;
};

const PAGE_SIZE = 10;
const PROXY_PROTOCOLS = Object.values(PARTNER_PROXY_PROTOCOL);

export function ProxyManagementView(props: Props) {
  const { proxies, busy, t } = props;
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [protocol, setProtocol] = useState("all");
  const [status, setStatus] = useState("all");
  const [sortBy, setSortBy] = useState<PartnerProxyListQuery["sortBy"]>(PROXY_LIST_SORT_BY.NAME);
  const [sortOrder, setSortOrder] = useState<PartnerProxyListQuery["sortOrder"]>(PROXY_LIST_SORT_ORDER.ASC);
  const [page, setPage] = useState(1);
  const [items, setItems] = useState<PartnerProxyView[]>([]);
  const [total, setTotal] = useState(0);
  const [pages, setPages] = useState(1);
  const [loading, setLoading] = useState(true);
  const filtered = !!searchInput || protocol !== "all" || status !== "all";
  function resetFilters() {
    setSearchInput("");
    setSearch("");
    setProtocol("all");
    setStatus("all");
    setPage(1);
  }
  const [selected, setSelected] = useState<Set<string>>(new Set());

  useEffect(() => { const timer = window.setTimeout(() => { setSearch(searchInput.trim()); setPage(1); }, 250); return () => window.clearTimeout(timer); }, [searchInput]);
  useEffect(() => {
    let active = true; setLoading(true);
    void partnerProxyPage({ page, pageSize: PAGE_SIZE, search: search || undefined, protocol: protocol === "all" ? undefined : protocol as PartnerProxyListQuery["protocol"], status: status === "all" ? undefined : status as PartnerProxyListQuery["status"], sortBy, sortOrder })
      .then((result) => { if (!active) return; setItems(result.items); setTotal(result.total); setPages(Math.max(1, result.pages)); if (page > Math.max(1, result.pages)) setPage(Math.max(1, result.pages)); })
      .catch((error) => { if (active) props.onError(error); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [page, protocol, proxies, search, sortBy, sortOrder, status]);

  const selectedItems = useMemo(() => proxies.filter((proxy) => selected.has(proxy.proxyId)), [proxies, selected]);
  const allVisibleSelected = items.length > 0 && items.every((proxy) => selected.has(proxy.proxyId));
  function changeFilter(setter: (value: string) => void, value: string) { setter(value); setPage(1); }
  function toggleVisible(checked: boolean) { setSelected((current) => { const next = new Set(current); items.forEach((proxy) => checked ? next.add(proxy.proxyId) : next.delete(proxy.proxyId)); return next; }); }
  const selectedIds = Array.from(selected);

  return <section className="partner-proxy-surface flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border/70 bg-card shadow-sm">
    <div className="partner-list-controls shrink-0">
    <div className="flex flex-col gap-3 border-b px-4 py-3 xl:flex-row xl:items-center xl:justify-between"><div className="min-w-0"><h2 className="text-sm font-semibold">{t("proxies:title")}</h2><p className="mt-0.5 text-xs text-muted-foreground">{t("proxies:description")}</p>
      {!desktopMihomoAvailable() && <p className="mt-1 text-xs text-muted-foreground">{t("proxies:webHint")}</p>}</div><div className="flex flex-wrap gap-1.5 sm:gap-2">{desktopMihomoAvailable() ? <Button size="sm" variant="outline" disabled={busy} onClick={props.onMihomo}><Network />{t("proxies:mihomo.toolbar")}</Button> : null}<Button size="sm" variant="outline" onClick={props.onDataImport}><FileUp />{t("proxies:dataImport")}</Button><Button size="sm" variant="outline" onClick={() => props.onDataExport(selectedItems)}><Download />{selectedItems.length ? t("proxies:dataExportSelected") : t("proxies:dataExport")}</Button><Button size="sm" onClick={props.onAdd}><Plus />{t("proxies:add")}</Button></div></div>
    <div className="flex flex-wrap items-center gap-2 border-b bg-muted/10 px-4 py-2.5"><div className="relative min-w-0 basis-full sm:flex-1 sm:basis-56 sm:max-w-sm"><Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"/><Input type="search" className="pl-9" aria-label={t("proxies:searchPlaceholder")} value={searchInput} placeholder={t("proxies:searchPlaceholder")} onChange={(event) => setSearchInput(event.currentTarget.value)} /></div><div className="contents">
      <Select value={protocol} onValueChange={(value) => changeFilter(setProtocol, value)}><SelectTrigger aria-label={t("proxies:allProtocols")} className="min-w-0 flex-1 basis-[42%] sm:flex-none sm:w-[132px]"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="all">{t("proxies:allProtocols")}</SelectItem>{PROXY_PROTOCOLS.map((value) => <SelectItem key={value} value={value}>{value.toUpperCase()}</SelectItem>)}</SelectContent></Select>
      <Select value={status} onValueChange={(value) => changeFilter(setStatus, value)}><SelectTrigger aria-label={t("proxies:allStatuses")} className="min-w-0 flex-1 basis-[42%] sm:flex-none sm:w-[124px]"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="all">{t("proxies:allStatuses")}</SelectItem><SelectItem value={PROXY_LIST_STATUS.ACTIVE}>{t("proxies:active")}</SelectItem><SelectItem value={PROXY_LIST_STATUS.INACTIVE}>{t("proxies:inactive")}</SelectItem><SelectItem value={PROXY_LIST_STATUS.EXPIRED}>{t("proxies:expired")}</SelectItem></SelectContent></Select>
      <Select value={sortBy} onValueChange={(value) => { setSortBy(value as PartnerProxyListQuery["sortBy"]); setPage(1); }}><SelectTrigger aria-label={t("proxies:sortField")} className="min-w-0 flex-1 basis-[42%] sm:flex-none sm:w-[145px]"><ArrowDownUp/><SelectValue /></SelectTrigger><SelectContent><SelectItem value={PROXY_LIST_SORT_BY.NAME}>{t("proxies:sortName")}</SelectItem><SelectItem value={PROXY_LIST_SORT_BY.LATENCY}>{t("proxies:sortLatency")}</SelectItem><SelectItem value={PROXY_LIST_SORT_BY.CREATED}>{t("proxies:sortCreated")}</SelectItem><SelectItem value={PROXY_LIST_SORT_BY.EXPIRES}>{t("proxies:sortExpires")}</SelectItem></SelectContent></Select>
      <Button size="icon" variant="outline" aria-label={t("proxies:toggleSortOrder")} title={t("proxies:toggleSortOrder")} onClick={() => setSortOrder((value) => value === PROXY_LIST_SORT_ORDER.ASC ? PROXY_LIST_SORT_ORDER.DESC : PROXY_LIST_SORT_ORDER.ASC)}><ArrowDownUp className={sortOrder === PROXY_LIST_SORT_ORDER.DESC ? "rotate-180" : ""}/></Button>
      {filtered && <Button size="sm" variant="ghost" onClick={resetFilters}><RotateCcw />{t("proxies:resetFilters")}</Button>}
      <span className="ml-auto shrink-0 whitespace-nowrap text-xs text-muted-foreground">{t("proxies:resultCount", { count: total })}</span>
    </div></div>
    {selected.size ? <div className="flex flex-wrap items-center gap-2 border-b bg-primary/5 px-4 py-2"><span className="mr-1 text-xs font-medium">{t("proxies:selectedCount", { count: selected.size })}</span><Button size="sm" variant="outline" disabled={busy} onClick={() => props.onBatchUpdate(selectedIds)}><SlidersHorizontal />{t("proxies:batchUpdate")}</Button><Button size="sm" variant="outline" disabled={busy} onClick={() => props.onProbeAll(selectedIds)}><Play />{t("proxies:batchProbe")}</Button><Button size="sm" variant="outline" disabled={busy} onClick={() => props.onQualityAll(selectedIds)}><ShieldCheck />{t("proxies:batchQuality")}</Button><Button size="sm" variant="outline" className="text-destructive" disabled={busy || selectedItems.every((proxy) => proxy.accountCount > 0)} onClick={() => props.onDeleteAll(selectedItems)}><Trash2 />{t("proxies:batchDelete")}</Button></div> : null}
    </div>
    {loading && !items.length ? <div className="min-h-0 flex-1 divide-y overflow-hidden" aria-busy="true">
      {Array.from({ length: 6 }, (_, index) => (
        <div className="grid grid-cols-3 items-center gap-6 px-4 py-5 sm:grid-cols-5" key={index}>
          <div className="space-y-2"><div className="h-4 w-4/5 animate-pulse rounded bg-muted" /><div className="h-3 w-1/2 animate-pulse rounded bg-muted" /></div>
          <div className="h-4 animate-pulse rounded bg-muted" />
          <div className="hidden h-4 w-2/3 animate-pulse rounded bg-muted sm:block" />
          <div className="hidden h-5 w-1/2 animate-pulse rounded bg-muted sm:block" />
          <div className="ml-auto h-7 w-16 animate-pulse rounded bg-muted" />
        </div>
      ))}
    </div> : items.length ? <><div className="min-h-0 flex-1 overflow-auto"><Table><TableHeader><TableRow><TableHead><Checkbox checked={allVisibleSelected} onCheckedChange={(checked) => toggleVisible(checked === true)} /></TableHead><TableHead>{t("proxies:name")}</TableHead><TableHead>{t("proxies:endpoint")}</TableHead><TableHead>{t("proxies:exit")}</TableHead><TableHead>{t("proxies:health")}</TableHead><TableHead>{t("proxies:qualityCheck")}</TableHead><TableHead>{t("proxies:expiry")}</TableHead><TableHead>{t("proxies:accounts")}</TableHead><TableHead>{t("proxies:createdAt")}</TableHead><TableHead className="dashboard-actions-head">{t("proxies:actions")}</TableHead></TableRow></TableHeader><TableBody>{items.map((proxy) => <TableRow key={proxy.proxyId} className={selected.has(proxy.proxyId) ? "bg-primary/5" : undefined}>
      <TableCell><Checkbox checked={selected.has(proxy.proxyId)} onCheckedChange={(checked) => setSelected((current) => { const next = new Set(current); checked ? next.add(proxy.proxyId) : next.delete(proxy.proxyId); return next; })} /></TableCell>
      <TableCell><div className="flex items-center gap-2"><Switch checked={proxy.enabled} disabled={busy || (proxy.enabled && proxy.accountCount > 0)} onCheckedChange={(enabled) => props.onStatusChange(proxy, enabled)} /><div className="min-w-0"><div className="truncate font-medium">{proxy.displayName}</div><div className="mt-1 flex flex-wrap gap-1"><Badge tone="neutral">{proxy.protocol.toUpperCase()}</Badge>{isManagedMihomoProxy(proxy) ? <Badge tone="neutral">{t("proxies:mihomo.managed")}</Badge> : proxy.username ? <Badge tone="neutral">{t("proxies:authenticated")}</Badge> : null}</div></div></div></TableCell>
      <TableCell><div className="flex items-center gap-1.5 whitespace-nowrap"><span className="font-mono text-xs">{proxy.host}:{proxy.port}</span><Button size="icon" variant="ghost" className="size-7" onClick={() => props.onCopy(proxy)}><Copy className="size-3.5" /></Button></div></TableCell>
      <TableCell><ExitCell proxy={proxy} t={t}/><div className="mt-2"><HealthCell proxy={proxy} t={t}/></div></TableCell><TableCell><EntryConnectCell proxy={proxy} proxies={proxies} accounts={props.accounts} t={t}/></TableCell><TableCell><QualityCell proxy={proxy} t={t} onOpen={() => props.onQualityCheck(proxy)}/></TableCell><TableCell><ExpiryCell proxy={proxy} t={t}/></TableCell>
      <TableCell><button className="inline-flex items-center gap-1.5 text-sm font-medium text-primary hover:underline" onClick={() => props.onAccounts(proxy)}><Users className="size-4"/>{t("proxies:accountCount", { count: proxy.accountCount })}</button></TableCell><TableCell className="whitespace-nowrap text-xs text-muted-foreground">{formatTime(proxy.createdAtUnix)}</TableCell>
      <TableCell className="dashboard-actions-cell"><DropdownMenu modal={false}><DropdownMenuTrigger asChild><Button size="sm" variant="ghost"><MoreHorizontal />{t("proxies:actions")}</Button></DropdownMenuTrigger><DropdownMenuContent align="end"><DropdownMenuItem onSelect={() => props.onCopy(proxy)}><Copy />{t("proxies:copyProxyUrl")}</DropdownMenuItem><DropdownMenuItem onSelect={() => props.onProbe(proxy)}><Play />{t("proxies:testConnection")}</DropdownMenuItem><DropdownMenuItem onSelect={() => props.onQualityCheck(proxy)}><ShieldCheck />{t("proxies:qualityCheck")}</DropdownMenuItem><DropdownMenuItem onSelect={() => props.onEdit(proxy)}><Pencil />{t("proxies:edit")}</DropdownMenuItem><DropdownMenuItem disabled={busy || (proxy.enabled && proxy.accountCount > 0)} onSelect={() => props.onStatusChange(proxy, !proxy.enabled)}>{proxy.enabled ? <Ban /> : <CheckCircle2 />}{proxy.enabled ? t("proxies:disable") : t("proxies:enable")}</DropdownMenuItem><DropdownMenuItem className="text-destructive" disabled={busy || proxy.accountCount > 0} onSelect={() => props.onDelete(proxy)}><Trash2 />{t("common:delete")}</DropdownMenuItem></DropdownMenuContent></DropdownMenu></TableCell>
    </TableRow>)}</TableBody></Table></div><div className="flex shrink-0 items-center justify-between border-t px-4 py-3"><span className="text-xs text-muted-foreground">{t("proxies:pageSummary", { page, pages })}</span><div className="flex gap-1"><Button size="icon" variant="outline" aria-label={t("proxies:previousPage")} disabled={page <= 1 || loading} onClick={() => setPage(page - 1)}><ChevronLeft /></Button><Button size="icon" variant="outline" aria-label={t("proxies:nextPage")} disabled={page >= pages || loading} onClick={() => setPage(page + 1)}><ChevronRight /></Button></div></div></> : <div className="grid place-items-center px-6 py-16 text-center"><Network className="mb-3 size-8 text-muted-foreground"/><div className="text-sm font-medium">{filtered ? t("proxies:noResults") : t("proxies:empty")}</div>
      {filtered ? <Button className="mt-3" size="sm" variant="outline" onClick={resetFilters}>{t("proxies:resetFilters")}</Button>
        : <p className="mt-1 text-xs text-muted-foreground">{t("proxies:emptyDescription")}</p>}
      </div>}
  </section>;
}

function ExitCell({ proxy, t }: { proxy: PartnerProxyView; t: Translate }) { if (!proxy.observedExitIp) return <span className="text-sm text-muted-foreground">{t("proxies:notObserved")}</span>; const location = Array.from(new Set([proxy.countryCode, proxy.region, proxy.city].filter(Boolean))).join(" · "); return <div><div className="font-mono text-xs whitespace-nowrap">{proxy.observedExitIp}</div>{location ? <div className="mt-1 max-w-48 truncate text-xs text-muted-foreground">{location}</div> : null}</div>; }
function EntryConnectCell({ proxy, proxies, accounts, t }: { proxy: PartnerProxyView; proxies: PartnerProxyView[]; accounts: PartnerLlmAccountLifecycleView[]; t: Translate }) {
  const managed = isManagedMihomoProxy(proxy);
  const partnerBound = accounts.some((row) => {
    if ((row.local?.egressSource ?? row.remote?.configuredEgressSource) !== ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY) return false;
    const effective = resolveEffectiveProxy(row.local?.proxy?.proxyId, proxies);
    return row.local?.proxy?.proxyId === proxy.proxyId
      || (effective.kind === EFFECTIVE_PROXY_KIND.PROXY && effective.proxy.proxyId === proxy.proxyId)
      || (!row.local && currentConnectionMetrics(row)?.proxyId === proxy.proxyId);
  });
  const native = managed ? proxy.nodeConnectSample : null;
  const worker = managed || !proxy.enabled ? null : accounts.flatMap((row) => {
    const sample = currentConnectionMetrics(row);
    if (row.remote?.configuredEgressSource !== ACCOUNT_EGRESS_SOURCE.PROXY || sample?.proxyId !== proxy.proxyId
      || sample.proxyConnectMillis == null || sample.connectMeasuredAtUnixMillis < proxy.updatedAtUnix * 1000) return [];
    return [sample];
  }).sort((a, b) => b.connectMeasuredAtUnixMillis - a.connectMeasuredAtUnixMillis)[0];
  const millis = native?.connectMillis ?? worker?.proxyConnectMillis;
  const measuredAt = native?.measuredAtUnixMillis ?? worker?.connectMeasuredAtUnixMillis;
  return <div className="space-y-1">
    <div className="text-sm tabular-nums">{millis == null ? t("proxies:untested") : `${millis.toLocaleString(undefined, { maximumFractionDigits: 2 })} ms`}</div>
    <div className="text-xs text-muted-foreground">{t(managed ? "proxies:entrySourceDesktop" : worker ? "proxies:entrySourceWorker" : partnerBound ? "proxies:entrySourcePartner" : "proxies:entrySourceWorker")}</div>
    {measuredAt != null ? <div className="text-xs text-muted-foreground">{formatTime(measuredAt / 1000)}</div> : null}
  </div>;
}

function HealthCell({ proxy, t }: { proxy: PartnerProxyView; t: Translate }) {
  if (isManagedMihomoProxy(proxy) && proxy.accountCount === 0) return <div className="text-sm text-muted-foreground" title={t("proxies:mihomo.bindingStartsEngine")}>{t("proxies:mihomo.dormant")}</div>;
  if (proxy.probeStatus === PARTNER_PROXY_PROBE_STATUS.UNTESTED) return <div className="flex items-center gap-1.5 text-sm text-muted-foreground"><Activity className="size-4" />{t("proxies:untested")}</div>;
  const ok = proxy.probeStatus === PARTNER_PROXY_PROBE_STATUS.SUCCESS;
  return <div>
    <div className={ok ? "flex items-center gap-1.5 text-sm text-emerald-700" : "flex items-center gap-1.5 text-sm text-destructive"}>{ok ? <CheckCircle2 className="size-4"/> : <XCircle className="size-4"/>}{t(ok ? "proxies:probeReachable" : "proxies:probeFailed")}</div>
    {ok && proxy.latencyMs != null ? <div className="mt-1 text-xs text-muted-foreground">{t("proxies:exitHttpTime", { latency: proxy.latencyMs })}</div> : null}
    <div className="mt-1 text-xs text-muted-foreground">{t("proxies:exitProbeSource")}</div>
    {proxy.lastProbedAtUnix ? <div className="mt-1 text-xs text-muted-foreground">{formatTime(proxy.lastProbedAtUnix)}</div> : null}
  </div>;
}
function QualityCell({ proxy, t, onOpen }: { proxy: PartnerProxyView; t: Translate; onOpen: () => void }) { if (!proxy.qualityStatus) return <button className="text-sm text-primary hover:underline" onClick={onOpen}>{t("proxies:notChecked")}</button>; return <button className="text-left" onClick={onOpen}><Badge tone={proxy.qualityStatus === PARTNER_PROXY_QUALITY_STATUS.HEALTHY ? "success" : proxy.qualityStatus === PARTNER_PROXY_QUALITY_STATUS.WARNING ? "warning" : "danger"}>{t(`proxies:qualityStatus.${proxy.qualityStatus}`)}</Badge>{proxy.qualityCheckedAtUnix ? <div className="mt-1 text-xs text-muted-foreground">{formatTime(proxy.qualityCheckedAtUnix)}</div> : null}</button>; }
function ExpiryCell({ proxy, t }: { proxy: PartnerProxyView; t: Translate }) { if (!proxy.expiresAtUnix) return <span className="text-sm text-muted-foreground">{t("proxies:neverExpires")}</span>; const expired = proxy.expiresAtUnix <= Date.now() / 1000; const soon = isProxyExpiringSoon(proxy); const fallback = proxy.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.DIRECT ? t("proxies:fallbackDirect") : proxy.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.PROXY ? proxy.fallbackProxyName ?? t("proxies:fallbackProxy") : t("proxies:fallbackNone"); return <div><div className={expired ? "flex items-center gap-1 text-sm text-destructive" : soon ? "flex items-center gap-1 text-sm text-amber-700" : "flex items-center gap-1 text-sm"}><Clock3 className="size-4"/>{expired ? t("proxies:expired") : formatTime(proxy.expiresAtUnix)}</div><div className="mt-1 max-w-44 truncate text-xs text-muted-foreground">{fallback}</div></div>; }
function formatTime(value: number) { return formatLocaleDateTime(value * 1000, { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" }); }
