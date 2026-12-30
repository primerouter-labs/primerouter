import { useCallback, useEffect, useRef, useState } from "react";
import { Check, ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight, Copy, Eye, FileSearch, Pause, Play, RefreshCw, RotateCcw, Search, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { getDiagnosticOptions, listRequestRecords } from "../../shared/api/client";
import { clientErrorPresentation } from "../../shared/api/errors";
import type { ClientRequestRecord, DiagnosticOptions, DiagnosticPage, DiagnosticQuery } from "../../shared/api/types";
import {
  CLIENT_REQUEST_STATUS,
  FILTER_ALL_VALUE,
  USAGE_TIME_RANGE,
  type UsageTimeRange,
} from "../../shared/constants/domain";
import { useActiveWindow } from "../../shared/lib/use-active-window";
import { Button } from "../../components/ui/button";
import { RecordRowsSkeleton } from "./RecordRowsSkeleton";
import { Badge } from "../../components/ui/badge";
import { Input } from "../../components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import { ClientSurface } from "../../shared/ui/Workspace";
import { diagnosticProtocol, diagnosticProvider, diagnosticTitle } from "./diagnostic-display";
import { RequestDiagnosticDialog } from "./RequestDiagnosticDialog";
import { usageNumber, usageTime } from "./usage-display";

const DIAGNOSTIC_COLUMNS = ["status", "failureReason", "requestId", "model", "protocol", "provider", "duration", "started", "actions"].map(key => ({ key }));

export function RequestRecordsPage({ onUsage, providerNames }: { onUsage: (id: string) => Promise<void>; providerNames: ReadonlyMap<string, string> }) {
  const { t, i18n } = useTranslation("diagnostic");
  const locale = i18n.resolvedLanguage ?? "zh";
  const active = useActiveWindow();
  const [query, setQuery] = useState<DiagnosticQuery>({ pageNo: 1, pageSize: 20, status: CLIENT_REQUEST_STATUS.FAILED });
  const [keyword, setKeyword] = useState("");
  const [range, setRange] = useState<UsageTimeRange>(USAGE_TIME_RANGE.HOURS_24);
  const [from, setFrom] = useState(() => localTime(Date.now() - 86400000));
  const [to, setTo] = useState(() => localTime(Date.now()));
  const invalidDates = range === USAGE_TIME_RANGE.CUSTOM && (!from || !to || !Number.isFinite(new Date(from).getTime()) || !Number.isFinite(new Date(to).getTime()) || new Date(from).getTime() > new Date(to).getTime());
  const [data, setData] = useState<DiagnosticPage | null>(null);
  const [options, setOptions] = useState<DiagnosticOptions>({ endpoints: [] });
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [auto, setAuto] = useState(true);
  const [updated, setUpdated] = useState<number | null>(null);
  const [selected, setSelected] = useState<ClientRequestRecord | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const epoch = useRef(0);
  const loadedQuery = useRef<string | null>(null);
  const inFlight = useRef<{ query: string; epoch: number } | null>(null);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; epoch.current++; }; }, []);
  const load = useCallback(async () => {
    if (invalidDates) return;
    const queryKey = JSON.stringify([query, range, from, to]);
    if (inFlight.current?.query === queryKey && inFlight.current.epoch === epoch.current) return;
    const current = ++epoch.current;
    inFlight.current = { query: queryKey, epoch: current };
    const filters = { ...query };
    if (range === USAGE_TIME_RANGE.CUSTOM) { filters.startedFrom = new Date(from).getTime(); filters.startedTo = new Date(to).getTime(); }
    else if (range !== USAGE_TIME_RANGE.ALL) {
      filters.startedTo = Date.now();
      filters.startedFrom = range === USAGE_TIME_RANGE.TODAY ? new Date().setHours(0, 0, 0, 0) : filters.startedTo - Number(range) * 3600000;
    }
    setLoading(loadedQuery.current !== queryKey);
    setRefreshing(true);
    try {
      const next = await listRequestRecords(filters);
      if (alive.current && current === epoch.current) { loadedQuery.current = queryKey; setData(next); setError(null); setUpdated(Date.now()); }
    } catch (cause) { if (alive.current && current === epoch.current) setError(clientErrorPresentation(cause).title); }
    finally {
      if (inFlight.current?.epoch === current) inFlight.current = null;
      if (alive.current && current === epoch.current) { setLoading(false); setRefreshing(false); }
    }
  }, [query, range, from, to, invalidDates]);
  async function loadOptions() {
    try { const next = await getDiagnosticOptions(); if (alive.current) setOptions(next); }
    catch (cause) { if (alive.current) setError(clientErrorPresentation(cause).title); }
  }
  useEffect(() => { void loadOptions(); }, []);
  useEffect(() => {
    if (!active) return;
    void load();
    if (!auto) return;
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [load, active, auto]);
  useEffect(() => {
    if (keyword.trim() === (query.keyword ?? "")) return;
    const timer = setTimeout(() => setQuery(current => ({ ...current, keyword: keyword.trim() || undefined, pageNo: 1 })), 250);
    return () => clearTimeout(timer);
  }, [keyword, query.keyword]);
  function filter(key: "endpoint", value: string) { setQuery(current => ({ ...current, [key]: value === FILTER_ALL_VALUE ? undefined : value, pageNo: 1 })); }
  function reset() { setKeyword(""); setRange(USAGE_TIME_RANGE.HOURS_24); setQuery({ pageNo: 1, pageSize: query.pageSize }); }
  const pageNo = data?.pageNo ?? query.pageNo;
  const pages = data?.totalPages ?? 1;
  const first = data?.items.length ? (pageNo - 1) * query.pageSize + 1 : 0;
  const last = first ? first + (data?.items.length ?? 0) - 1 : 0;
  return <ClientSurface className="usage-records-surface client-scroll-layout">
    <div className="client-controls">
    <div className="flex flex-wrap items-center justify-between gap-3 border-b px-4 py-3">
      <div className="flex flex-wrap items-center gap-1" role="group" aria-label={t("statusFilter")}>
        {([FILTER_ALL_VALUE, CLIENT_REQUEST_STATUS.FAILED, CLIENT_REQUEST_STATUS.SUCCEEDED, CLIENT_REQUEST_STATUS.CANCELED, CLIENT_REQUEST_STATUS.IN_PROGRESS] as const).map(status => {
          const count = status === FILTER_ALL_VALUE ? data?.summary.total : status === CLIENT_REQUEST_STATUS.IN_PROGRESS ? data?.summary.inProgress : data?.summary[status];
          const current = (query.status ?? FILTER_ALL_VALUE) === status;
          return <Button key={status} size="sm" variant={current ? "secondary" : "ghost"} className="h-8 gap-2 px-2.5 text-xs" aria-pressed={current} onClick={() => setQuery(q => ({ ...q, status: status === FILTER_ALL_VALUE ? undefined : status, pageNo: 1 }))}>
            {status === CLIENT_REQUEST_STATUS.FAILED ? <TriangleAlert className="size-3.5" /> : null}{t(`statuses.${status}`)}<span className="font-mono tabular-nums text-muted-foreground">{usageNumber(count, locale)}</span>
          </Button>;
        })}
      </div>
      <div className="flex items-center gap-1">
        {updated ? <span className="mr-2 hidden text-[11px] text-muted-foreground sm:inline">{usageTime(updated, locale)}</span> : null}
        <Button size="icon" variant={auto ? "ghost" : "secondary"} className="size-8" title={t(auto ? "pause" : "resume")} aria-label={t(auto ? "pause" : "resume")} aria-pressed={!auto} onClick={() => setAuto(value => !value)}>{auto ? <Pause className="size-4" /> : <Play className="size-4" />}</Button>
        <Button size="icon" variant="outline" className="size-8" disabled={refreshing} title={t("refresh")} aria-label={t("refresh")} onClick={() => { void load(); void loadOptions(); }}><RefreshCw className={`size-4 ${refreshing ? "animate-spin" : ""}`} /></Button>
      </div>
    </div>
    <div className="flex flex-wrap items-center gap-2 border-b px-4 py-3" data-diagnostic-filters>
      <div className="flex w-full min-w-0 items-center gap-2 rounded-md border bg-background px-3 sm:w-80"><Search className="size-4 shrink-0 text-muted-foreground" /><Input className="h-9 border-0 px-0 shadow-none focus-visible:ring-0" placeholder={t("search")} aria-label={t("search")} value={keyword} onChange={event => setKeyword(event.target.value)} /></div>
      <Filter label={t("timeRange")} value={range} onChange={value => { setRange(value as UsageTimeRange); setQuery(q => ({ ...q, pageNo: 1 })); }} items={[USAGE_TIME_RANGE.HOURS_24, USAGE_TIME_RANGE.TODAY, USAGE_TIME_RANGE.DAYS_7, USAGE_TIME_RANGE.DAYS_30, USAGE_TIME_RANGE.ALL, USAGE_TIME_RANGE.CUSTOM].map(id => ({ id, label: t(`ranges.${id}`) }))} />
      <Filter label={t("protocol")} value={query.endpoint ?? FILTER_ALL_VALUE} onChange={value => filter("endpoint", value)} items={[{ id: FILTER_ALL_VALUE, label: t("allProtocols") }, ...options.endpoints.map(id => ({ id, label: diagnosticProtocol(id) }))]} />
      <Button variant="ghost" size="sm" className="h-9" onClick={reset}><RotateCcw className="size-3.5" />{t("reset")}</Button>
      {range === USAGE_TIME_RANGE.CUSTOM ? <div className="grid w-full max-w-xl gap-2 sm:grid-cols-2">
        <label className="grid min-w-0 gap-1 text-xs text-muted-foreground">{t("from")}<Input type="datetime-local" aria-label={t("from")} value={from} onChange={e => { setFrom(e.target.value); setQuery(q => ({ ...q, pageNo: 1 })); }} /></label>
        <label className="grid min-w-0 gap-1 text-xs text-muted-foreground">{t("to")}<Input type="datetime-local" aria-label={t("to")} value={to} onChange={e => { setTo(e.target.value); setQuery(q => ({ ...q, pageNo: 1 })); }} /></label>
        {invalidDates ? <p role="alert" className="text-xs text-destructive sm:col-span-2">{t("invalidDates")}</p> : null}
      </div> : null}
    </div>
    {error ? <div role="alert" className="flex items-center gap-2 border-b bg-destructive/5 px-4 py-3 text-xs text-destructive"><TriangleAlert className="size-4 shrink-0" /><span className="min-w-0 flex-1 break-words">{error}</span><Button size="sm" variant="ghost" onClick={() => void load()}>{t("retry")}</Button></div> : null}
    </div>
    <div className="usage-table-region relative min-h-0 flex-1" aria-busy={refreshing}>
      {loading && data?.items.length ? <div className="absolute inset-x-0 top-0 z-20 h-0.5 bg-primary/65 motion-safe:animate-pulse" /> : null}
      <Table className="usage-records-table [&_td]:text-xs" containerClassName="diagnostic-table-viewport min-h-0 h-full overflow-auto" aria-label={t("title")}>
        <TableHeader><TableRow>{DIAGNOSTIC_COLUMNS.map(({ key }) => <TableHead key={key} className={key === "actions" ? "usage-pinned-actions" : undefined}>{t(key)}</TableHead>)}</TableRow></TableHeader>
        <TableBody>{data?.items.length ? data.items.map(record => <TableRow key={record.requestId}>
          <TableCell className="whitespace-nowrap"><Badge variant={record.status === CLIENT_REQUEST_STATUS.FAILED ? "destructive" : record.status === CLIENT_REQUEST_STATUS.SUCCEEDED ? "success" : "outline"}>{t(`statuses.${record.status}`)}</Badge><div className="mt-1 text-[11px] text-muted-foreground">{record.publicHttpStatus != null ? `HTTP ${record.publicHttpStatus}` : "-"}</div></TableCell>
          <TableCell><div className="w-max whitespace-normal"><div className="max-w-[28rem] break-words font-medium">{diagnosticTitle(record)}</div>{record.errorCode ? <code className="mt-1 block whitespace-nowrap text-[11px] text-muted-foreground">{record.errorCode}</code> : null}</div></TableCell>
          <TableCell className="whitespace-nowrap"><div className="flex items-center gap-1"><Button variant="ghost" className="h-auto p-0 font-mono text-xs" onClick={() => setSelected(record)}>{record.requestId}</Button><Button size="icon" variant="ghost" className="size-6 shrink-0" title={t("copyId")} aria-label={t("copyId")} onClick={() => { void navigator.clipboard.writeText(record.requestId).then(() => setCopied(record.requestId)).catch(() => setError(t("copyFailed"))); }}>{copied === record.requestId ? <Check className="size-3" /> : <Copy className="size-3" />}</Button></div><div className="mt-1 font-mono text-[11px] text-muted-foreground">{record.method} {record.path}</div></TableCell>
          <TableCell className="whitespace-nowrap font-mono">{record.model || "-"}</TableCell>
          <TableCell className="whitespace-nowrap">{diagnosticProtocol(record.path)}</TableCell>
          <TableCell className="whitespace-nowrap">{diagnosticProvider(record.provider, providerNames)}</TableCell>
          <TableCell className="whitespace-nowrap font-mono">{record.durationMs == null ? "-" : `${usageNumber(record.durationMs, locale)} ms`}</TableCell>
          <TableCell className="whitespace-nowrap text-muted-foreground">{usageTime(record.startedAtMs, locale)}</TableCell>
          <TableCell className="usage-pinned-actions"><Button variant="outline" size="sm" className="h-7 px-2 text-xs" onClick={() => setSelected(record)}><Eye className="size-3.5" />{t("details")}</Button></TableCell>
        </TableRow>) : loading ? <RecordRowsSkeleton columns={DIAGNOSTIC_COLUMNS} label={t("loading")} /> : <TableRow><TableCell colSpan={DIAGNOSTIC_COLUMNS.length}><div className="flex min-h-44 flex-col items-center justify-center gap-3 text-muted-foreground"><FileSearch className="size-7 opacity-60" /><p className="text-sm">{t("empty")}</p>{query.status ? <Button variant="outline" size="sm" onClick={() => setQuery(q => ({ ...q, status: undefined, pageNo: 1 }))}>{t("showAllStatuses")}</Button> : null}</div></TableCell></TableRow>}</TableBody>
      </Table>
    </div>
    <footer className="client-pagination flex flex-wrap items-center justify-between gap-3 border-t px-4 py-3 text-xs text-muted-foreground">
      <div className="flex flex-wrap items-center gap-3"><span>{t("summary", { first, last, total: data?.total ?? 0 })}</span><Select value={String(query.pageSize)} onValueChange={value => setQuery(q => ({ ...q, pageSize: Number(value), pageNo: 1 }))}><SelectTrigger className="h-8 !min-w-0 w-28 text-xs" aria-label={t("pageSize")}><SelectValue /></SelectTrigger><SelectContent>{[20, 50, 100].map(count => <SelectItem key={count} value={String(count)}>{t("perPage", { count })}</SelectItem>)}</SelectContent></Select></div>
      <div className="flex items-center gap-1"><span className="mr-2">{t("page", { page: pageNo, pages })}</span>{[{ icon: ChevronsLeft, target: 1, label: "first", disabled: pageNo === 1 }, { icon: ChevronLeft, target: pageNo - 1, label: "previous", disabled: pageNo === 1 }, { icon: ChevronRight, target: pageNo + 1, label: "next", disabled: pageNo >= pages }, { icon: ChevronsRight, target: pages, label: "last", disabled: pageNo >= pages }].map(item => <Button key={item.label} size="icon" variant="ghost" className="size-7" title={t(item.label)} aria-label={t(item.label)} disabled={item.disabled || loading} onClick={() => setQuery(q => ({ ...q, pageNo: item.target }))}><item.icon className="size-4" /></Button>)}</div>
    </footer>
    {selected ? <RequestDiagnosticDialog providerNames={providerNames} key={selected.requestId} initial={selected} onClose={() => setSelected(null)} onUsage={onUsage} /> : null}
  </ClientSurface>;
}

function localTime(timestamp: number) { const date = new Date(timestamp); return new Date(timestamp - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16); }
function Filter({ label, value, items, onChange }: { label: string; value: string; items: Array<{ id: string; label: string }>; onChange: (value: string) => void }) {
  return <Select value={value} onValueChange={onChange}><SelectTrigger className="h-9 w-[calc((100%_-_0.5rem)/2)] !min-w-0 text-xs sm:w-44" aria-label={label} title={items.find(item => item.id === value)?.label}><SelectValue /></SelectTrigger><SelectContent>{items.map(item => <SelectItem key={item.id} value={item.id}>{item.label}</SelectItem>)}</SelectContent></Select>;
}
