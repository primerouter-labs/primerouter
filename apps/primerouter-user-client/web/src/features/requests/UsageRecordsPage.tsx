import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  CloudOff,
  Download,
  LoaderCircle,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  History,
  Pause,
  Play,
  RefreshCw,
  Search,
  SlidersHorizontal,
  TriangleAlert,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { Skeleton } from "../../components/ui/skeleton";
import {
  getUsageDetail,
  listUsageRecords,
  requestUsageSync,
} from "../../shared/api/client";
import { requestJson } from "../../shared/api/http";
import {
  FILTER_ALL_VALUE,
  RELAY_REQUEST_TYPE_LIST,
  SERVICE_TIER_FILTER,
  USAGE_DETAIL_TAB,
  USAGE_PAGE_TAB,
  USAGE_ROUTE_SOURCE_TYPE,
  USAGE_SYNC_PHASE,
  USAGE_TIME_RANGE,
  type UsageDetailTab,
  type UsagePageTab,
  type UsageTimeRange,
} from "../../shared/constants/domain";
import { useActiveWindow } from "../../shared/lib/use-active-window";
import {
  clientErrorPresentation,
  translatedBusinessErrorTitle,
} from "../../shared/api/errors";
import type {
  ClientLocalKeyRouteOption,
  UsagePage,
  UsageQuery,
  UsageRecord,
  UsageSyncStatus,
} from "../../shared/api/types";
import { usageServiceTier, usageServiceTiers } from "./usage-tier";
import { usageModelNames, usageModelOptionNames, usageProviderNames } from "./usage-model-display";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { ModelPicker } from "../../components/ui/model-picker";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui/select";
import { ClientSurface } from "../../shared/ui/Workspace";
import { RequestRecordsPage } from "./RequestRecordsPage";
import { UsageDetailDialog } from "./UsageDetailDialog";
import {
  UsageTable,
  UsageColumnsButton,
  USAGE_COLUMNS,
  MEMBER_EXCLUDED_COLUMNS,
} from "./UsageTable";
import { USAGE_STATUSES, usageTime } from "./usage-display";

type Option = { id: string; label: string };
type FilterOptions = {
  providers: Option[];
  channels: Option[];
  models: Option[];
  apiKeys: Option[];
  privateSpaces: Option[];
};
const EMPTY_OPTIONS: FilterOptions = {
  providers: [],
  channels: [],
  models: [],
  apiKeys: [],
  privateSpaces: [],
};

function exportUsagePage(records: UsageRecord[], managed: boolean) {
  const rows = [
    ["request_id", "created_at", "model", "service_tier", "status", "input_tokens", "output_tokens",
      "cache_read_tokens", "cache_write_tokens", "first_token_ms", "duration_ms", ...(managed ? [] : ["amount"])],
    ...records.map(row => [
      row.requestId, row.createdAt, row.model.model, usageServiceTier(row), row.status, row.inputTokens, row.outputTokens,
      row.cacheReadTokens, row.cacheCreationTokens, row.firstTokenLatencyMillis, row.totalDurationMillis,
      ...(managed ? [] : [row.totalChargedAmount ?? row.amount]),
    ]),
  ];
  const csv = rows.map(row => row.map(value => '"' + String(value ?? "").replaceAll('"', '""') + '"').join(",")).join("\r\n");
  const url = URL.createObjectURL(new Blob(["\uFEFF", csv], { type: "text/csv;charset=utf-8" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = "primerouter-usage.csv";
  link.click();
  URL.revokeObjectURL(url);
}

export function UsageRecordsPage({
  managed,
  preferenceId,
  portalBaseUrl,
  routeOptions,
}: {
  managed: boolean;
  preferenceId: string;
  portalBaseUrl?: string;
  routeOptions: ClientLocalKeyRouteOption[];
}) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const providerNames = useMemo(() => usageProviderNames(routeOptions), [routeOptions]);
  const modelNames = useMemo(() => usageModelNames(routeOptions), [routeOptions]);
  const modelOptionNames = useMemo(() => usageModelOptionNames(routeOptions), [routeOptions]);
  const [tab, setTab] = useState<UsagePageTab>(USAGE_PAGE_TAB.USAGE);
  const [page, setPage] = useState<UsagePage | null>(null);
  const [query, setQuery] = useState<UsageQuery>({
    pageNo: 1,
    pageSize: 20,
  });
  const [keyword, setKeyword] = useState("");
  const [range, setRange] = useState<UsageTimeRange>(USAGE_TIME_RANGE.HOURS_24);
  const [customFrom, setCustomFrom] = useState(() => localDateTime(Date.now() - 86400000));
  const [customTo, setCustomTo] = useState(() => localDateTime(Date.now()));
  const customRangeInvalid = range === USAGE_TIME_RANGE.CUSTOM && (!customFrom || !customTo || !Number.isFinite(new Date(customFrom).getTime()) || !Number.isFinite(new Date(customTo).getTime()) || new Date(customFrom).getTime() > new Date(customTo).getTime());
  const [options, setOptions] = useState<FilterOptions>(EMPTY_OPTIONS);
  const [advanced, setAdvanced] = useState(
    () => window.matchMedia("(min-width: 768px)").matches,
  );
  const [autoRefresh, setAutoRefresh] = useState(true);
  const [detailTab, setDetailTab] = useState<UsageDetailTab>(USAGE_DETAIL_TAB.OVERVIEW);
  const preferenceKey = `primerouter.usage.columns.v1.${preferenceId}`;
  const [hiddenColumns, setHiddenColumns] = useState<string[]>(() => {
    try {
      const saved: unknown = JSON.parse(
        localStorage.getItem(preferenceKey) ?? "[]",
      );
      return Array.isArray(saved)
        ? saved.filter(
            (value) =>
              typeof value === "string" &&
              value !== "request" &&
              value !== "actions" &&
              USAGE_COLUMNS.some(([key]) => key === value),
          )
        : [];
    } catch {
      return [];
    }
  });
  function saveColumns(value: string[]) {
    setHiddenColumns(value);
    try {
      localStorage.setItem(preferenceKey, JSON.stringify(value));
    } catch {
      /* Preferences remain usable for this session. */
    }
  }
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [updated, setUpdated] = useState<number | null>(null);
  const [selected, setSelected] = useState<UsageRecord | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [sync, setSync] = useState<UsageSyncStatus | null>(null);
  const visible = useActiveWindow();
  const epoch = useRef(0);
  const loadedQuery = useRef<string | null>(null);
  const inFlight = useRef<{ query: string; epoch: number } | null>(null);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      epoch.current++;
    };
  }, []);
  const [optionsReload, setOptionsReload] = useState(0);
  const optionsLoaded = useRef(false);
  const lastOptionsFetchAt = useRef(0);
  const lastManualOptionsReload = useRef(0);
  const syncSettledKey =
    sync?.phase === USAGE_SYNC_PHASE.SYNCING
      ? null
      : `${sync?.syncedAtMs ?? 0}:${sync?.phase ?? ""}`;
  useEffect(() => {
    if (tab !== USAGE_PAGE_TAB.USAGE) return;
    const manualRefresh = optionsReload !== lastManualOptionsReload.current;
    const initialLoad = !optionsLoaded.current;
    if (!initialLoad && !manualRefresh && syncSettledKey === null) {
      return;
    }
    let current = true;
    const minIntervalMs = 5000;
    const elapsed = Date.now() - lastOptionsFetchAt.current;
    const delay =
      initialLoad || manualRefresh
        ? 0
        : Math.max(500, minIntervalMs - elapsed);
    const timer = setTimeout(() => {
      lastManualOptionsReload.current = optionsReload;
      lastOptionsFetchAt.current = Date.now();
      void requestJson<FilterOptions>("/_primerouter/client/usage/options")
        .then((value) => {
          if (current) {
            optionsLoaded.current = true;
            setOptions(value);
          }
        })
        .catch((cause) => {
          if (current) setError(clientErrorPresentation(cause).title);
        });
    }, delay);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [tab, syncSettledKey, optionsReload]);
  useEffect(() => {
    if (keyword.trim() === (query.keyword ?? "")) return;
    const timer = setTimeout(
      () =>
        setQuery((value) => ({ ...value, pageNo: 1, keyword: keyword.trim() })),
      250,
    );
    return () => clearTimeout(timer);
  }, [keyword, query.keyword]);
  const load = useCallback(async () => {
    if (customRangeInvalid) return;
    const queryKey = JSON.stringify([query, range, customFrom, customTo]);
    if (inFlight.current?.query === queryKey && inFlight.current.epoch === epoch.current) return;
    const current = ++epoch.current;
    inFlight.current = { query: queryKey, epoch: current };
    setLoading(loadedQuery.current !== queryKey);
    setRefreshing(true);
    const next = { ...query };
    if (range === USAGE_TIME_RANGE.CUSTOM) {
      next.createdFrom = new Date(customFrom).getTime();
      next.createdTo = new Date(customTo).getTime();
    } else if (range !== USAGE_TIME_RANGE.ALL) {
      const now = Date.now();
      next.createdFrom =
        range === USAGE_TIME_RANGE.TODAY
          ? new Date().setHours(0, 0, 0, 0)
          : now - Number(range) * 3600000;
      next.createdTo = now;
    }
    try {
      const result = await listUsageRecords(next);
      if (alive.current && current === epoch.current) {
        loadedQuery.current = queryKey;
        setPage(result);
        setSync(result.sync);
        setUpdated(result.sync.syncedAtMs);
        setError(null);
      }
    } catch (cause) {
      if (alive.current && current === epoch.current)
        setError(clientErrorPresentation(cause).title);
    } finally {
      if (inFlight.current?.epoch === current) inFlight.current = null;
      if (alive.current && current === epoch.current) {
        setLoading(false);
        setRefreshing(false);
      }
    }
  }, [query, range, customFrom, customTo, customRangeInvalid]);
  useEffect(() => {
    if (tab !== USAGE_PAGE_TAB.USAGE) return;
    void load();
    if (!autoRefresh || !visible) return;
    const timer = setInterval(() => void load(), sync?.phase === USAGE_SYNC_PHASE.SYNCING ? 4000 : 10000);
    return () => clearInterval(timer);
  }, [load, tab, autoRefresh, visible, sync?.phase]);
  useEffect(() => {
    if (tab !== USAGE_PAGE_TAB.USAGE || !visible || !autoRefresh) return;
    let current = true;
    const request = () =>
      void requestUsageSync()
        .then((value) => {
          if (current) setSync(value);
        })
        .catch((cause) => {
          if (current) setError(clientErrorPresentation(cause).title);
        });
    request();
    const timer = setInterval(request, 30000);
    return () => {
      current = false;
      clearInterval(timer);
    };
  }, [tab, visible, autoRefresh]);
  async function refresh() {
    try {
      setSync(await requestUsageSync(true));
      await load();
      setOptionsReload((count) => count + 1);
    } catch (cause) {
      setError(clientErrorPresentation(cause).title);
    }
  }
  function filter(key: keyof UsageQuery, value: string) {
    setQuery((current) => ({
      ...current,
      pageNo: 1,
      [key]: value === FILTER_ALL_VALUE ? undefined : value,
      ...(key === "llmProviderId"
        ? { channelId: undefined, model: undefined }
        : {}),
      ...(key === "routeSourceType" ? { privateSpaceId: undefined } : {}),
    }));
  }
  async function copy(id: string) {
    try {
      await navigator.clipboard.writeText(id);
      setCopied(id);
    } catch {
      setError(t("copyFailed"));
    }
  }
  const keyNames = useMemo(
    () => new Map(options.apiKeys.map((option) => [option.id, option.label])),
    [options.apiKeys],
  );
  const pageNo = page?.pagination.pageNo ?? query.pageNo;
  const totalPages = Math.max(1, page?.pagination.totalPages ?? 1);
  const first = page?.items.length ? (pageNo - 1) * query.pageSize + 1 : 0;
  const last = page?.items.length ? first + page.items.length - 1 : 0;
  function reset() {
    setKeyword("");
    setRange(USAGE_TIME_RANGE.HOURS_24);
    setQuery({
      pageNo: 1,
      pageSize: query.pageSize,
    });
  }
  return (
    <div className="client-page usage-records-page">
      <div className="client-page-tabs flex flex-wrap items-center justify-between gap-3 border-b pb-2">
        {!managed && <nav role="tablist" aria-label={t("title")} className="flex flex-wrap gap-x-5">
          <button
            type="button"
            role="tab"
            aria-selected={tab === USAGE_PAGE_TAB.USAGE}
            onClick={() => setTab(USAGE_PAGE_TAB.USAGE)}
            className={`flex h-9 items-center gap-2 border-b-2 px-1 text-sm ${tab === USAGE_PAGE_TAB.USAGE ? "border-primary font-semibold text-primary" : "border-transparent text-muted-foreground"}`}
          >
            <Activity className="size-4" />
            {t("title")}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === USAGE_PAGE_TAB.DIAGNOSTICS}
            onClick={() => setTab(USAGE_PAGE_TAB.DIAGNOSTICS)}
            className={`flex h-9 items-center gap-2 border-b-2 px-1 text-sm ${tab === USAGE_PAGE_TAB.DIAGNOSTICS ? "border-primary font-semibold text-primary" : "border-transparent text-muted-foreground"}`}
          >
            <TriangleAlert className="size-4" />
            {t("diagnostics")}
          </button>
        </nav>}
      </div>
      {tab === USAGE_PAGE_TAB.DIAGNOSTICS ? (
        <RequestRecordsPage providerNames={providerNames} onUsage={async id => { const detail = await getUsageDetail(id); setDetailTab(USAGE_DETAIL_TAB.OVERVIEW); setSelected(detail.request); }} />
      ) : (
        <ClientSurface className="usage-records-surface client-scroll-layout">
          <div className="client-controls">
          <div className="flex flex-wrap items-center justify-between gap-3 border-b px-4 py-3">
            <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs">
              {loading && !page ? (
                <Skeleton className="h-4 w-20" />
              ) : (
                <span className="font-medium">
                  {t("recordCount", { count: page?.pagination.total ?? 0 })}
                </span>
              )}
              {updated ? (
                <span className="inline-flex min-h-4 items-center gap-1.5 text-muted-foreground" role="status">
                  {sync?.phase === USAGE_SYNC_PHASE.SYNCING && sync.initialComplete ? <><LoaderCircle className="size-3 shrink-0 animate-spin" />{t("syncUpdating", { count: sync.recordCount })}</> : t("lastUpdated", { time: usageTime(updated, locale) })}
                </span>
              ) : null}
            </div>
            <div className="flex items-center gap-1">
              <Button type="button" size="icon" variant="ghost" className="size-8"
                aria-label={t("exportPage")} title={t("exportPage")}
                disabled={loading || refreshing || !page?.items.length}
                onClick={() => page && exportUsagePage(page.items, managed)}>
                <Download className="size-4" />
              </Button>
              <UsageColumnsButton managed={managed}
                hidden={hiddenColumns}
                onChange={saveColumns}
              />
              <Button
                size="icon"
                variant={autoRefresh ? "ghost" : "secondary"}
                className="size-8"
                aria-label={t(autoRefresh ? "pauseRefresh" : "resumeRefresh")}
                title={t(autoRefresh ? "pauseRefresh" : "resumeRefresh")}
                aria-pressed={!autoRefresh}
                onClick={() => setAutoRefresh((value) => !value)}
              >
                {autoRefresh ? (
                  <Pause className="size-4" />
                ) : (
                  <Play className="size-4" />
                )}
              </Button>
              <Button
                size="icon"
                variant={advanced ? "secondary" : "ghost"}
                className="size-8"
                aria-label={t("moreFilters")}
                title={t("moreFilters")}
                onClick={() => setAdvanced((value) => !value)}
              >
                <SlidersHorizontal className="size-4" />
              </Button>
              <Button
                size="icon"
                variant="outline"
                className="size-8"
                disabled={refreshing}
                aria-label={t("refresh")}
                title={t("refresh")}
                onClick={() => void refresh()}
              >
                <RefreshCw
                  className={`size-4 ${refreshing ? "animate-spin" : ""}`}
                />
              </Button>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2 border-b px-4 py-3" data-usage-filters>
            <div className="flex w-full min-w-0 items-center gap-2 rounded-md border bg-background px-3 sm:w-72">
              <Search className="size-4 shrink-0 text-muted-foreground" />
              <Input
                className="h-9 border-0 px-0 shadow-none focus-visible:ring-0"
                aria-label={t("search")}
                placeholder={t("search")}
                value={keyword}
                onChange={(event) => setKeyword(event.target.value)}
              />
            </div>
            <Picker
              label={t("statusLabel")}
              value={query.status ?? FILTER_ALL_VALUE}
              onChange={(value) => filter("status", value)}
              items={[
                { id: FILTER_ALL_VALUE, label: t("allStatuses") },
                ...USAGE_STATUSES.map((status) => ({
                  id: status,
                  label: t(`status.${status}`),
                })),
              ]}
            />
            <Picker
              label={t("timeRange")}
              value={range}
              onChange={(value) => {
                setRange(value as UsageTimeRange);
                setQuery((current) => ({ ...current, pageNo: 1 }));
              }}
              items={[
                { id: USAGE_TIME_RANGE.TODAY, label: t("today") },
                { id: USAGE_TIME_RANGE.HOURS_24, label: t("last24h") },
                { id: USAGE_TIME_RANGE.DAYS_7, label: t("last7d") },
                { id: USAGE_TIME_RANGE.DAYS_30, label: t("last30d") },
                { id: USAGE_TIME_RANGE.ALL, label: t("allTime") },
                { id: USAGE_TIME_RANGE.CUSTOM, label: t("customRange") },
              ]}
            />
            {range === USAGE_TIME_RANGE.CUSTOM ? <div className="grid w-full min-w-0 gap-2 sm:grid-cols-2 sm:max-w-xl">
              <label className="grid min-w-0 gap-1 text-xs text-muted-foreground">{t("dateFrom")}<Input type="datetime-local" aria-label={t("dateFrom")} value={customFrom} onChange={event => { setCustomFrom(event.target.value); setQuery(current => ({ ...current, pageNo: 1 })); }} /></label>
              <label className="grid min-w-0 gap-1 text-xs text-muted-foreground">{t("dateTo")}<Input type="datetime-local" aria-label={t("dateTo")} value={customTo} onChange={event => { setCustomTo(event.target.value); setQuery(current => ({ ...current, pageNo: 1 })); }} /></label>
              {customRangeInvalid ? <p role="alert" className="text-xs text-destructive sm:col-span-2">{t("dateRangeInvalid")}</p> : null}
            </div> : null}
            {advanced ? (
              <>
                {!managed && <><Picker
                  label={t("provider")}
                  value={query.llmProviderId ?? FILTER_ALL_VALUE}
                  onChange={(value) => filter("llmProviderId", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allProviders") },
                    ...options.providers,
                  ]}
                />
                <Picker
                  label={t("channel")}
                  value={query.channelId ?? FILTER_ALL_VALUE}
                  onChange={(value) => filter("channelId", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allChannels") },
                    ...options.channels,
                  ]}
                /></>}
                <ModelPicker
                  ariaLabel={t("model")}
                  value={query.model ?? FILTER_ALL_VALUE}
                  onValueChange={(value) => filter("model", value)}
                  triggerClassName="h-9 w-[calc((100%_-_0.5rem)/2)] !min-w-0 text-xs sm:w-56"
                  allOption={{ value: FILTER_ALL_VALUE, label: t("allModels") }}
                  options={options.models
                    .map((item) => {
                      const catalogName = modelOptionNames.get(item.id);
                      const storedName = item.label.trim();
                      const displayName =
                        catalogName ||
                        (storedName && storedName !== item.id ? storedName : item.id);
                      return {
                        value: item.id,
                        displayName,
                        modelId: item.id,
                      };
                    })
                    .sort((left, right) => {
                      const leftNamed = left.displayName !== left.modelId ? 0 : 1;
                      const rightNamed = right.displayName !== right.modelId ? 0 : 1;
                      if (leftNamed !== rightNamed) return leftNamed - rightNamed;
                      return left.displayName.localeCompare(right.displayName, undefined, {
                        sensitivity: "base",
                        numeric: true,
                      });
                    })}
                />
                <Picker
                  label={t("serviceTier")}
                  value={query.serviceTier ?? FILTER_ALL_VALUE}
                  onChange={value => filter("serviceTier", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allServiceTiers") },
                    ...usageServiceTiers.map(id => ({ id, label: t("serviceTiers." + id) })),
                    { id: SERVICE_TIER_FILTER.UNREPORTED, label: t("tierMissing") },
                  ]}
                />
                <Picker
                  label={t("apiKey")}
                  value={query.apiKeyId ?? FILTER_ALL_VALUE}
                  onChange={(value) => filter("apiKeyId", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allKeys") },
                    ...options.apiKeys,
                  ]}
                />
                <Picker
                  label={t("mode")}
                  value={query.requestType ?? FILTER_ALL_VALUE}
                  onChange={(value) => filter("requestType", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allModes") },
                    ...RELAY_REQUEST_TYPE_LIST.map((value) => ({
                      id: value,
                      label: t(`modes.${value}`),
                    })),
                  ]}
                />
                {!managed && <><Picker
                  label={t("source")}
                  value={query.routeSourceType ?? FILTER_ALL_VALUE}
                  onChange={(value) => filter("routeSourceType", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allSources") },
                    { id: USAGE_ROUTE_SOURCE_TYPE.PUBLIC_MARKET, label: t("public") },
                    { id: USAGE_ROUTE_SOURCE_TYPE.PRIVATE_SPACE, label: t("private") },
                  ]}
                />
                <Picker
                  label={t("privateSpace")}
                  value={query.privateSpaceId ?? FILTER_ALL_VALUE}
                  onChange={(value) => filter("privateSpaceId", value)}
                  items={[
                    { id: FILTER_ALL_VALUE, label: t("allSpaces") },
                    ...options.privateSpaces,
                  ]}
                /></>}
                <Button variant="ghost" size="sm" className="h-9 shrink-0" onClick={reset}>
                  <History className="size-3.5" />
                  {t("reset")}
                </Button>
              </>
            ) : null}
          </div>
          {sync?.phase === USAGE_SYNC_PHASE.OFFLINE ? (
            <div
              role="status"
              className="flex items-start gap-2 border-b bg-muted/30 px-4 py-3 text-xs"
            >
              <CloudOff className="size-4 shrink-0 text-muted-foreground" />
              <div className="min-w-0">
                <p className="font-medium">{t("syncOffline")}</p>
                <p className="mt-1 break-words text-muted-foreground">
                  {sync.errorCode
                    ? translatedBusinessErrorTitle(
                        sync.bizCode,
                      )
                    : t("syncRetry")}
                </p>
              </div>
              <Button
                variant="ghost"
                size="sm"
                className="ml-auto shrink-0"
                onClick={() => void refresh()}
              >
                {t("retry")}
              </Button>
            </div>
          ) : sync && !sync.initialComplete ? (
            <div
              role="status"
              className="flex items-center gap-2 border-b px-4 py-2 text-xs text-muted-foreground"
            >
              <LoaderCircle className="size-3.5 shrink-0 animate-spin" />
              <span>
                {t("syncInitial", {
                  count: sync.recordCount,
                })}
              </span>
            </div>
          ) : null}
          {error ? (
            <div
              role="alert"
              className="flex items-center gap-2 border-b border-destructive/20 bg-destructive/5 px-4 py-3 text-xs text-destructive"
            >
              <TriangleAlert className="size-4 shrink-0" />
              <span className="min-w-0 flex-1 break-words">{error}</span>
              <Button size="sm" variant="ghost" onClick={() => void load()}>
                {t("retry")}
              </Button>
            </div>
          ) : null}
          </div>
          <div className="usage-table-region relative min-h-0 flex-1" aria-busy={refreshing}>
            {loading && page?.items.length ? (
              <div className="absolute inset-x-0 top-0 z-20 h-0.5 bg-primary/65 motion-safe:animate-pulse" />
            ) : null}
            <UsageTable
              providerNames={providerNames}
              modelNames={modelNames}
              records={page?.items ?? []}
              loading={loading}
              hidden={managed ? [...hiddenColumns, ...MEMBER_EXCLUDED_COLUMNS] : hiddenColumns}
              keyNames={keyNames}
              copied={copied}
              onCopy={(value) => void copy(value)}
              onInspect={(record, tab) => {
                setDetailTab(tab);
                setSelected(record);
              }}
              portalBaseUrl={portalBaseUrl}
            />
          </div>
          <div className="client-pagination flex flex-wrap items-center justify-between gap-3 border-t px-4 py-3 text-xs text-muted-foreground">
            <div className="flex flex-wrap items-center gap-3">
              <span>
                {t("rangeSummary", {
                  first,
                  last,
                  total: page?.pagination.total ?? 0,
                })}
              </span>
              <Picker
                label={t("pageSize")}
                value={String(query.pageSize)}
                onChange={(value) =>
                  setQuery((current) => ({
                    ...current,
                    pageNo: 1,
                    pageSize: Number(value),
                  }))
                }
                items={[20, 50, 100].map((value) => ({
                  id: String(value),
                  label: t("perPage", { count: value }),
                }))}
                compact
              />
            </div>
            <div className="flex items-center gap-1">
              <span className="mr-2 tabular-nums">
                {t("pageSummary", { page: pageNo, pages: totalPages })}
              </span>
              {[
                {
                  icon: ChevronsLeft,
                  target: 1,
                  label: "firstPage",
                  disabled: pageNo === 1,
                },
                {
                  icon: ChevronLeft,
                  target: pageNo - 1,
                  label: "prevPage",
                  disabled: pageNo === 1,
                },
                {
                  icon: ChevronRight,
                  target: pageNo + 1,
                  label: "nextPage",
                  disabled: pageNo >= totalPages,
                },
                {
                  icon: ChevronsRight,
                  target: totalPages,
                  label: "lastPage",
                  disabled: pageNo >= totalPages,
                },
              ].map((item) => (
                <Button
                  key={item.label}
                  size="icon"
                  variant="ghost"
                  className="size-7"
                  disabled={item.disabled || loading}
                  aria-label={t(item.label)}
                  title={t(item.label)}
                  onClick={() =>
                    setQuery((current) => ({ ...current, pageNo: item.target }))
                  }
                >
                  <item.icon className="size-3.5" />
                </Button>
              ))}
            </div>
          </div>
        </ClientSurface>
      )}
      {selected ? (
        <UsageDetailDialog
          providerNames={providerNames}
          modelNames={modelNames}
          key={selected.requestId}
          request={selected}
          initialTab={detailTab}
          onClose={() => setSelected(null)}
        />
      ) : null}
    </div>
  );
}
function localDateTime(timestamp: number) {
  const date = new Date(timestamp);
  return new Date(timestamp - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}
function Picker({
  label,
  value,
  items,
  onChange,
  compact = false,
  wide = false,
}: {
  label: string;
  value: string;
  items: Option[];
  onChange: (value: string) => void;
  compact?: boolean;
  wide?: boolean;
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger
        aria-label={label}
        title={items.find(item => item.id === value)?.label ?? label}
        className={
          compact
            ? "h-8 w-28 !min-w-0 text-xs"
            : wide ? "h-9 w-[calc((100%_-_0.5rem)/2)] !min-w-0 text-xs sm:w-56" : "h-9 w-[calc((100%_-_0.5rem)/2)] !min-w-0 text-xs sm:w-40"
        }
      >
        <SelectValue placeholder={label} />
      </SelectTrigger>
      <SelectContent>
        {items.map((item) => (
          <SelectItem key={item.id} value={item.id}>
            {item.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
