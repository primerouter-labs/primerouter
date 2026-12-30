import { useState, type ReactNode } from "react";
import { Activity, Check, CheckCircle2, ChevronsUpDown, Loader2, Network, Play, Search, X, XCircle } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { OverflowTooltip } from "../../components/ui/overflow-tooltip";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "../../components/ui/select";
import { Switch } from "../../components/ui/switch";
import { useRoutingHold } from "./use-routing-hold";
import { AccountEgressModeSelect } from "./account-egress-mode-select";
import type { AccountEgressSource } from "../../api";
import {
  ACCOUNT_EGRESS_SOURCE,
  ACCOUNT_PURPOSE,
  EFFECTIVE_PROXY_KIND,
  MAINTENANCE_OWNER,
  PARTNER_PROXY_PROBE_STATUS,
  REFRESH_OWNER,
} from "../../constants/domain";
import type {
  LlmProviderChannelTreeView,
  PartnerLlmAccountLifecycleView,
  PartnerProxyProbeResult,
  PartnerProxyView
} from "../../api";
import { probePartnerProxy } from "../../api";
import { accountTierLabel, isApiKeyLifecycleAccount } from "../../domain/account-lifecycle";
import {
  accountProviderGroupCode,
  channelDisplayNameFromCatalog,
  providerDisplayNameFromCatalog
} from "../../domain/llm-provider-channel-catalog";
import type { Translate } from "../../domain/llm-provider";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { isFailClosedProxy, proxyExitSummary, resolveEffectiveProxy } from "../../domain/proxy-runtime";
import { UploadWorkerSelect } from "./upload-worker-select";

type AccountEditDialogProps = {
  canChangePurpose: boolean;
  row: PartnerLlmAccountLifecycleView | null;
  providerChannels: LlmProviderChannelTreeView[];
  busy: boolean;
  t: Translate;
  onClose: () => void;
  onReplaceCredential: (row: PartnerLlmAccountLifecycleView) => void;
  onSave: (settings: AccountEditSettings) => void;
  proxies: PartnerProxyView[];
};

type EditableAccountPurpose =
  | typeof ACCOUNT_PURPOSE.STANDARD
  | typeof ACCOUNT_PURPOSE.MODERATION;

export type AccountEditSettings = {
  accountPurpose: EditableAccountPurpose | null;
  targetWorkerName: string | null;
  accountDisplayName: string;
  routingEnabled: boolean;
  publicRouteEnabled: boolean;
  proxyId?: string | null;
  egressSource?: AccountEgressSource;
};

export function AccountEditDialog({
  canChangePurpose,
  row,
  providerChannels,
  busy,
  t,
  onClose,
  onReplaceCredential,
  onSave,
  proxies
}: AccountEditDialogProps) {
  const remote = row?.remote;
  if (!row || (!row.actions.edit && !row.actions.configureEgress)) {
    return null;
  }

  return (
    <AccountEditDialogContent
      canChangePurpose={canChangePurpose && row.actions.edit && Boolean(remote) && Boolean(row.local) && (row.local?.refreshOwner ?? remote?.refreshOwner) !== REFRESH_OWNER.OFFICIAL_CLIENT}
      key={row.lifecycleKey}
      row={row}
      providerChannels={providerChannels}
      busy={busy}
      t={t}
      onClose={onClose}
      onReplaceCredential={onReplaceCredential}
      onSave={onSave}
      proxies={proxies}
    />
  );
}

function AccountEditDialogContent({
  canChangePurpose,
  row,
  providerChannels,
  busy,
  t,
  onClose,
  onReplaceCredential,
  onSave,
  proxies
}: Omit<AccountEditDialogProps, "row"> & { row: PartnerLlmAccountLifecycleView }) {
  const remote = row.remote;
  const canConfigureEgress = Boolean(row.local && row.actions.configureEgress);
  const localLogin = (row.local?.refreshOwner ?? remote?.refreshOwner) === REFRESH_OWNER.OFFICIAL_CLIENT;
  const remoteEgress = remote?.egressSource === ACCOUNT_EGRESS_SOURCE.PROXY || remote?.egressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY
    ? remote.proxyDisplayName || t("accounts:egressProxy")
    : remote?.egressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT
      ? t("accounts:partnerClientEgress")
      : remote?.egressSource === ACCOUNT_EGRESS_SOURCE.ATTESTED_WORKER
        ? t("accounts:workerEgress")
        : t("accounts:egressUnknown");
  const [accountPurpose, setAccountPurpose] = useState<EditableAccountPurpose>((row.local?.accountPurpose ?? remote?.accountPurpose) === ACCOUNT_PURPOSE.MODERATION ? ACCOUNT_PURPOSE.MODERATION : ACCOUNT_PURPOSE.STANDARD);
  const [targetWorkerName, setTargetWorkerName] = useState<string | null>(row.local?.targetWorkerName ?? (remote?.accountPurpose === ACCOUNT_PURPOSE.MODERATION ? remote.workerName : null));
  const [accountDisplayName, setAccountDisplayName] = useState(remote?.accountDisplayName || row.displayName);
  const [routingEnabled, setRoutingEnabled] = useState(remote?.routingPolicyEnabled ?? false);
  const initialSource = row.local ? row.local.egressSource ?? ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT : remote?.configuredEgressSource;
  const [egressSource, setEgressSource] = useState<AccountEgressSource | null>(
    initialSource === ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY ? ACCOUNT_EGRESS_SOURCE.PROXY : initialSource === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT || initialSource === ACCOUNT_EGRESS_SOURCE.ATTESTED_WORKER || initialSource === ACCOUNT_EGRESS_SOURCE.PROXY ? initialSource : null
  );
  const routingHeld = useRoutingHold(remote);
  const [publicRouteEnabled, setPublicRouteEnabled] = useState(remote?.publicRouteEnabled ?? false);
  const [proxyId, setProxyId] = useState(row.local?.proxy?.proxyId ?? "direct");
  const [proxySearch, setProxySearch] = useState("");
  const [proxyPickerOpen, setProxyPickerOpen] = useState(false);
  const [proxyTestingIds, setProxyTestingIds] = useState<Set<string>>(new Set());
  const [proxyTestResults, setProxyTestResults] = useState<Record<string, PartnerProxyProbeResult>>({});
  const [proxyBatchTesting, setProxyBatchTesting] = useState(false);
  const providerName = providerDisplayNameFromCatalog(accountProviderGroupCode(row), providerChannels, t, row.remote?.llmProviderName);
  const channelName = channelDisplayNameFromCatalog(row, providerChannels);
  const configuredProxy = proxies.find((proxy) => proxy.proxyId === proxyId) ?? null;
  const effectiveProxy = resolveEffectiveProxy(proxyId === "direct" ? null : proxyId, proxies);
  const selectableProxies = proxies.filter((proxy) => proxy.enabled && (!localLogin || isFailClosedProxy(proxy.proxyId, proxies)));
  const moderationAccount = accountPurpose === ACCOUNT_PURPOSE.MODERATION;
  const byokAccount = remote?.accountPurpose === ACCOUNT_PURPOSE.BYOK;

  async function testProxy(id: string) {
    setProxyTestingIds((current) => new Set(current).add(id));
    try {
      const result = await probePartnerProxy(id);
      setProxyTestResults((current) => ({ ...current, [id]: result }));
    } catch (error) {
      setProxyTestResults((current) => ({
        ...current,
        [id]: failedProxyProbeResult(displayApiErrorMessage(error))
      }));
    } finally {
      setProxyTestingIds((current) => {
        const next = new Set(current);
        next.delete(id);
        return next;
      });
    }
  }

  async function testAllProxies() {
    if (proxyBatchTesting) return;
    setProxyBatchTesting(true);
    const queue = selectableProxies.filter((proxy) => !proxy.expiresAtUnix || proxy.expiresAtUnix > Date.now() / 1_000);
    setProxyTestingIds(new Set(queue.map((proxy) => proxy.proxyId)));
    let cursor = 0;
    async function worker() {
      while (cursor < queue.length) {
        const proxy = queue[cursor];
        cursor += 1;
        try {
          const result = await probePartnerProxy(proxy.proxyId);
          setProxyTestResults((current) => ({ ...current, [proxy.proxyId]: result }));
        } catch (error) {
          setProxyTestResults((current) => ({
            ...current,
            [proxy.proxyId]: failedProxyProbeResult(displayApiErrorMessage(error))
          }));
        } finally {
          setProxyTestingIds((current) => {
            const next = new Set(current);
            next.delete(proxy.proxyId);
            return next;
          });
        }
      }
    }
    await Promise.all(Array.from({ length: Math.min(3, queue.length) }, () => worker()));
    setProxyBatchTesting(false);
  }

  function save() {
    onSave({
      accountPurpose: canChangePurpose ? accountPurpose : null,
      targetWorkerName: moderationAccount ? targetWorkerName : null,
      accountDisplayName: accountDisplayName.trim(),
      routingEnabled: moderationAccount ? false : routingEnabled,
      publicRouteEnabled: moderationAccount ? false : publicRouteEnabled,
      ...(canConfigureEgress && egressSource ? { egressSource, proxyId: egressSource === ACCOUNT_EGRESS_SOURCE.PROXY && proxyId !== "direct" ? proxyId : null } : {})
    });
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        className={`flex w-[calc(100%-2rem)] flex-col p-0 ${row.actions.edit ? "max-w-5xl" : "max-w-xl"}`}
        showCloseButton={false}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <div className="flex items-start justify-between gap-4 border-b border-border/70 px-6 py-5">
          <div className="min-w-0">
            <DialogTitle>{t("accounts:editAccount")}</DialogTitle>
            <div className="mt-1 truncate text-sm text-muted-foreground">
              {row.displayName}
            </div>
          </div>
          <Button size="icon" variant="ghost" aria-label={t("common:close")} onClick={onClose} disabled={busy}>
            <X className="size-4" />
          </Button>
        </div>

        <div className="min-h-0 overflow-auto">
          <div className="border-b border-border/70 bg-muted/15 px-6 py-4">
            <div className="grid gap-4">
              <div className="grid max-w-xl gap-2">
                <label className="text-sm font-medium text-foreground" htmlFor="account-display-name">
                  {t("accounts:tableAccountName")}
                </label>
                <Input
                  id="account-display-name"
                  value={accountDisplayName}
                  maxLength={128}
                  disabled={busy || !row.actions.edit}
                  placeholder={t("upload:accountDisplayNamePlaceholder")}
                  onChange={(event) => setAccountDisplayName(event.currentTarget.value)}
                />
                <p className="text-xs leading-5 text-muted-foreground">
                  {t("accounts:accountNameEditDescription")}
                </p>
              </div>
              <div className="flex flex-col gap-4 lg:flex-row lg:items-end lg:justify-between">
                {canChangePurpose ? <div className="grid gap-2">
                  <label htmlFor="account-purpose" className="text-sm font-medium">{t("accounts:tableAccountPurpose")}</label>
                  <Select value={accountPurpose} disabled={busy} onValueChange={(value) => setAccountPurpose(value as EditableAccountPurpose)}>
                    <SelectTrigger id="account-purpose" className="w-48"><SelectValue /></SelectTrigger>
                    <SelectContent>
                      <SelectItem value={ACCOUNT_PURPOSE.STANDARD}>{t("accounts:standardAccount")}</SelectItem>
                      <SelectItem value={ACCOUNT_PURPOSE.MODERATION}>{t("accounts:moderationAccount")}</SelectItem>
                    </SelectContent>
                  </Select>
                </div> : null}
                {canChangePurpose && moderationAccount ? (
                  <div className="w-64">
                    <UploadWorkerSelect
                      value={targetWorkerName}
                      onChange={setTargetWorkerName}
                      disabled={busy}
                      t={t}
                    />
                  </div>
                ) : null}
                <div className="grid min-w-0 flex-1 gap-x-8 gap-y-3 sm:grid-cols-3">
                  <ReadOnlyField label={t("accounts:tableProvider")} value={providerName} />
                  <ReadOnlyField label={t("accounts:tableChannel")} value={channelName} />
                  {moderationAccount ? (
                    <ReadOnlyField
                      label={t("accounts:tableAccountPurpose")}
                      value={t("accounts:moderationAccount")}
                    />
                  ) : null}
                  {!isApiKeyLifecycleAccount(row) ? (
                    <ReadOnlyField
                      label={t("accounts:tableAccountTier")}
                      value={accountTierLabel(remote?.accountTier, remote?.planName)}
                    />
                  ) : null}
                </div>
                {row.actions.replaceCredential ? (
                  <Button
                    size="sm"
                    variant="outline"
                    className="shrink-0"
                    disabled={busy}
                    onClick={() => {
                      onClose();
                      onReplaceCredential(row);
                    }}
                  >
                    {!row.local || row.maintenanceOwner === MAINTENANCE_OWNER.OTHER_CLIENT ? t("accounts:takeoverTitle") : t("accounts:updateCredential")}
                  </Button>
                ) : null}
              </div>
            </div>
          </div>

          <div className="grid">
            <section className="px-6 py-6">
              {remote && row.actions.edit ? <div className="mb-4">
                <h3 className="text-sm font-semibold text-foreground">{t("accounts:routingSettings")}</h3>
                <p className="mt-1 text-xs leading-5 text-muted-foreground">
                  {t("accounts:routingSettingsDescription")}
                </p>
              </div> : null}

              <div className="border-y border-border/70">
                {remote && row.actions.edit && !moderationAccount ? (
                  <SettingRow
                    title={t("accounts:routingEnabled")}
                    description={byokAccount ? t("byok:routingDescription") : routingHeld
                      ? t("accounts:routingDisableAllowedAt", { time: new Date(remote.routingDisableAllowedAt!).toLocaleString() })
                      : t("accounts:routingMinimumOnlineWarning")}
                  >
                    <Switch
                      checked={routingEnabled}
                      disabled={busy || routingHeld}
                      aria-label={t("accounts:routingEnabled")}
                      onCheckedChange={setRoutingEnabled}
                    />
                  </SettingRow>
                ) : null}
                <div className="grid gap-2 border-t border-border/70 py-4">
                  <div className="text-sm font-medium text-foreground">{t("accounts:egressMode")}</div>
                  <AccountEgressModeSelect value={egressSource} onChange={(source) => { setEgressSource(source); setProxyPickerOpen(false); }} disabled={busy || !canConfigureEgress} allowWorker={!localLogin} t={t} />
                  {canConfigureEgress && egressSource === ACCOUNT_EGRESS_SOURCE.PROXY ? <>
                  <div className="text-sm font-medium text-foreground">{t("accounts:egressProxy")}</div>
                  <ProxyPicker
                    value={proxyId}
                    search={proxySearch}
                    disabled={busy}
                    proxies={selectableProxies}
                    testingIds={proxyTestingIds}
                    batchTesting={proxyBatchTesting}
                    testResults={proxyTestResults}
                    open={proxyPickerOpen}
                    t={t}
                    onSearch={setProxySearch}
                    onOpenChange={setProxyPickerOpen}
                    onChange={setProxyId}
                    onTest={(id) => void testProxy(id)}
                    onTestAll={() => void testAllProxies()}
                  />
                  <div className="grid gap-2 rounded-md border bg-muted/15 p-3 sm:grid-cols-2">
                    <ProxySummary label={t("accounts:configuredProxy")} value={configuredProxy ? configuredProxy.displayName : t("accounts:noProxy")} detail={configuredProxy ? `${configuredProxy.protocol.toUpperCase()} · ${configuredProxy.host}:${configuredProxy.port}` : t("accounts:directEgress")} />
                    <ProxySummary label={t("accounts:effectiveProxy")} value={effectiveProxy.kind === EFFECTIVE_PROXY_KIND.PROXY ? effectiveProxy.proxy.displayName : effectiveProxy.kind === EFFECTIVE_PROXY_KIND.DIRECT ? t("accounts:noProxy") : t("accounts:proxyUnavailable")} detail={effectiveProxy.kind === EFFECTIVE_PROXY_KIND.PROXY ? proxyExitSummary(effectiveProxy.proxy) : effectiveProxy.kind === EFFECTIVE_PROXY_KIND.DIRECT ? t("accounts:directEgress") : t("accounts:proxyUnavailableDescription")} tone={effectiveProxy.kind === EFFECTIVE_PROXY_KIND.UNAVAILABLE ? "danger" : configuredProxy && effectiveProxy.kind === EFFECTIVE_PROXY_KIND.PROXY && configuredProxy.proxyId !== effectiveProxy.proxy.proxyId ? "warning" : "default"} />
                  </div>
                  <p className="text-xs leading-5 text-muted-foreground">{t("accounts:egressProxyDescription")}</p>
                  </> : !canConfigureEgress && remote ? <>
                    <div className="grid gap-3 sm:grid-cols-2">
                      <ReadOnlyField label={t("accounts:egressSource")} value={remoteEgress} />
                      <ProxySummary
                        label={t("accounts:observedExitIp")}
                        value={remote.observedExitIp || t("accounts:egressUnknown")}
                        detail={[remote.observedExitCountry, remote.observedExitRegion,
                          remote.observedExitCountry && !remote.egressVerifiedAt ? t("accounts:egressPreviousObservation") : null].filter(Boolean).join(" · ")}
                      />
                    </div>
                    <p className="text-xs leading-5 text-muted-foreground">{t("accounts:proxyReadOnlyDescription")}</p>
                  </> : null}
                </div>
                {remote && row.actions.edit && !moderationAccount && !byokAccount ? (
                  <SettingRow
                    title={t("accounts:officialMarket")}
                    description={t("accounts:officialMarketDescription")}
                  >
                    <Switch
                      checked={publicRouteEnabled}
                      disabled={busy || (remote.publicRouteEnabled && routingHeld)}
                      aria-label={t("accounts:officialMarket")}
                      onCheckedChange={setPublicRouteEnabled}
                    />
                  </SettingRow>
                ) : null}
              </div>

            </section>

            {remote?.networkRoutes?.length ? (
              <section className="border-t border-border/70 px-6 py-6">
                <h3 className="text-sm font-semibold">{t("accounts:networkRoutes")}</h3>
                <p className="my-2 text-xs text-muted-foreground">{t("accounts:networkRoutesDescription")}</p>
                {remote.networkRoutes.map((route) => (
                  <div key={route.routeKey} className="flex flex-wrap justify-between gap-2 border-t py-2 text-sm">
                    <span>{route.target} · {route.transport}</span>
                    <span>
                      {t(`accounts:networkRoute${route.state}`)} · {route.score === null
                        ? t("accounts:networkRouteUnobserved")
                        : route.score.toFixed(0)}
                    </span>
                  </div>
                ))}
              </section>
            ) : null}
          </div>
        </div>

        <div className="flex flex-col-reverse gap-2 border-t border-border/70 bg-muted/20 px-6 py-4 sm:flex-row sm:justify-end">
          <Button variant="outline" onClick={onClose} disabled={busy}>
            {t("common:cancel")}
          </Button>
          <Button onClick={save} disabled={busy || !accountDisplayName.trim() || (canChangePurpose && moderationAccount && !targetWorkerName) || (canConfigureEgress && (!egressSource || (egressSource === ACCOUNT_EGRESS_SOURCE.PROXY && proxyId === "direct")))}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : null}
            {t("common:save")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function ProxyPicker({ value, search, disabled, proxies, testingIds, batchTesting, testResults, open, t, onSearch, onOpenChange, onChange, onTest, onTestAll }: { value: string; search: string; disabled: boolean; proxies: PartnerProxyView[]; testingIds: Set<string>; batchTesting: boolean; testResults: Record<string, PartnerProxyProbeResult>; open: boolean; t: Translate; onSearch: (value: string) => void; onOpenChange: (open: boolean) => void; onChange: (value: string) => void; onTest: (proxyId: string) => void; onTestAll: () => void }) {
  const selected = proxies.find((proxy) => proxy.proxyId === value);
  const filtered = proxies.filter((proxy) => `${proxy.displayName} ${proxy.protocol} ${proxy.host}:${proxy.port} ${proxy.observedExitIp ?? ""}`.toLowerCase().includes(search.trim().toLowerCase()));
  return <div className="relative"><Button id="account-proxy" type="button" variant="outline" className="h-auto min-h-9 w-full justify-between px-3 py-2 font-normal" disabled={disabled} aria-expanded={open} onClick={() => onOpenChange(!open)}><span className="min-w-0 truncate">{selected ? `${selected.displayName} · ${selected.protocol.toUpperCase()} · ${selected.host}:${selected.port}` : t("accounts:noProxy")}</span><ChevronsUpDown className="size-4 shrink-0 text-muted-foreground" /></Button>{open ? <div className="absolute left-0 top-[calc(100%+0.25rem)] z-[120] w-full min-w-[min(36rem,calc(100vw-3rem))] overflow-hidden rounded-md border bg-popover text-popover-foreground shadow-md">
    <div className="flex items-center gap-2 border-b p-2"><div className="relative min-w-0 flex-1"><Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"/><Input autoFocus className="pl-9" value={search} placeholder={t("accounts:searchProxy")} onChange={(event) => onSearch(event.currentTarget.value)} /></div><Button type="button" size="sm" variant="outline" disabled={batchTesting || testingIds.size > 0} onClick={onTestAll}>{batchTesting ? <Loader2 className="animate-spin"/> : <Activity />}{t("proxies:testAll")}</Button></div>
    <div className="max-h-80 overflow-auto p-1"><button type="button" className="flex w-full items-center gap-2 rounded-sm px-2 py-2 text-left text-sm hover:bg-accent" onClick={() => { onChange("direct"); onOpenChange(false); }}><Check className={value === "direct" ? "size-4" : "size-4 opacity-0"}/><Network className="size-4 text-muted-foreground"/><span>{t("accounts:noProxy")}</span></button>{filtered.map((proxy) => { const result = testResults[proxy.proxyId]; const expired = Boolean(proxy.expiresAtUnix && proxy.expiresAtUnix <= Date.now() / 1_000); const selectable = !expired; return <div key={proxy.proxyId} className="flex items-center rounded-sm hover:bg-accent"><button type="button" disabled={!selectable} className="flex min-w-0 flex-1 items-center gap-2 px-2 py-2 text-left disabled:cursor-not-allowed disabled:opacity-55" onClick={() => { onChange(proxy.proxyId); onOpenChange(false); }}><Check className={value === proxy.proxyId ? "size-4 shrink-0" : "size-4 shrink-0 opacity-0"}/><span className="min-w-0 flex-1"><span className="flex items-center gap-2"><span className="truncate text-sm font-medium">{proxy.displayName}</span>{expired ? <Badge tone="danger">{t("proxies:expired")}</Badge> : <ProxyStateBadge proxy={proxy} result={result} t={t}/>}</span><span className="mt-0.5 block truncate font-mono text-xs text-muted-foreground">{proxy.protocol.toUpperCase()} · {proxy.host}:{proxy.port}</span><span className="mt-0.5 block truncate text-xs text-muted-foreground">{proxyProbeSummary(proxy, result, t)}</span></span></button><Button type="button" size="icon" variant="ghost" className="mr-1 shrink-0" disabled={testingIds.size > 0 || batchTesting} aria-label={t("proxies:testConnection")} onClick={() => onTest(proxy.proxyId)}>{testingIds.has(proxy.proxyId) ? <Loader2 className="animate-spin"/> : <Play />}</Button></div>; })}</div>
  </div> : null}</div>;
}

function proxyProbeSummary(proxy: PartnerProxyView, result: PartnerProxyProbeResult | undefined, t: Translate) {
  if (result && !result.success && result.message) {
    return result.message;
  }
  const observation = result ?? proxy;
  return [observation.observedExitIp, observation.countryCode,
    observation.latencyMs != null ? t("proxies:exitHttpTime", { latency: observation.latencyMs }) : null]
    .filter(Boolean).join(" · ")
    || (!result && proxy.probeStatus === PARTNER_PROXY_PROBE_STATUS.FAILED && proxy.lastProbeMessage ? proxy.lastProbeMessage : t("proxies:notObserved"));
}

function ProxyStateBadge({ proxy, result, t }: { proxy: PartnerProxyView; result?: PartnerProxyProbeResult; t: Translate }) {
  const success = result?.success ?? (proxy.probeStatus === PARTNER_PROXY_PROBE_STATUS.SUCCESS ? true : proxy.probeStatus === PARTNER_PROXY_PROBE_STATUS.FAILED ? false : null);
  if (success === null) return <Badge tone="neutral">{t("proxies:untested")}</Badge>;
  return <Badge tone={success ? "success" : "danger"}>{success ? <CheckCircle2 className="size-3"/> : <XCircle className="size-3"/>}{success ? t("proxies:active") : t("proxies:probeFailed")}</Badge>;
}

function failedProxyProbeResult(message: string): PartnerProxyProbeResult {
  return {
    success: false,
    message,
    observedExitIp: null,
    country: null,
    countryCode: null,
    region: null,
    city: null,
    latencyMs: null,
    probedAtUnix: Math.floor(Date.now() / 1_000)
  };
}

function ProxySummary({ label, value, detail, tone = "default" }: { label: string; value: string; detail: string; tone?: "default" | "warning" | "danger" }) {
  return <div className="min-w-0"><div className="text-xs text-muted-foreground">{label}</div><div className={tone === "danger" ? "mt-1 truncate text-sm font-medium text-destructive" : tone === "warning" ? "mt-1 truncate text-sm font-medium text-amber-700 dark:text-amber-400" : "mt-1 truncate text-sm font-medium"}>{value}</div><div className="mt-0.5 truncate text-xs text-muted-foreground">{detail}</div></div>;
}

function ReadOnlyField({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <div className="text-xs text-muted-foreground">{label}</div>
      <OverflowTooltip value={value} className="mt-1 text-sm font-medium text-foreground" />
    </div>
  );
}

function SettingRow({
  title,
  description,
  children
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-5 border-b border-border/60 py-4 first:pt-0">
      <div className="min-w-0">
        <div className="text-sm font-medium text-foreground">{title}</div>
        <div className="mt-1 text-xs leading-5 text-muted-foreground">{description}</div>
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}
