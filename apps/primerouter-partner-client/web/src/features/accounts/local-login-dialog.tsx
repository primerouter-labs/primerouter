import { useCallback, useEffect, useRef, useState } from "react";
import { ArrowLeft, ArrowUpRight, CircleCheck, Clock3, Info, Laptop, LoaderCircle, RefreshCw, Unplug } from "lucide-react";
import {
  ACCOUNT_EGRESS_SOURCE,
  LOCAL_LOGIN_BINDING_STATUS,
  LOCAL_LOGIN_PROVIDER,
  LOCAL_LOGIN_RENEWAL_STATUS,
  LOCAL_LOGIN_STATUS,
  LOCAL_LOGIN_SUPPLY_STATUS,
  type LocalLoginSupplyStatus,
} from "../../constants/domain";
import { AccountEgressFields, needsProxy } from "./account-egress-fields";
import { OutboundDomainNotice } from "./outbound-domain-notice";
import { ConfirmOutboundDomainsDialog } from "./confirm-outbound-domains-dialog";
import { type AccountEgress, connectLocalLogin, desktopLoginCapability, disconnectLocalLogin, discoverLocalLogins, inspectLocalLogin, renewLocalLogin, type LlmProviderChannelTreeView, type LocalLoginView, type PartnerLlmAccountLifecycleView } from "../../api";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "../../components/ui/dialog";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { isOutboundDomainPolicyError, localLoginChannelAllowedDomains, resolveCandidateDomainsForError } from "../../domain/outbound-domains";
import type { Translate } from "../../domain/llm-provider";
import openaiMark from "../../assets/providers/openai.svg";
import claudeMark from "../../assets/providers/claude.svg";
import antigravityMark from "../../assets/providers/antigravity.svg";
import kiroMark from "../../assets/providers/kiro.svg";

function localLoginProviderLabel(provider: LocalLoginView["provider"]) {
  switch (provider) {
    case LOCAL_LOGIN_PROVIDER.CODEX:
      return "Codex";
    case LOCAL_LOGIN_PROVIDER.CLAUDE:
      return "Claude Code";
    case LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP:
      return "Claude Code Desktop";
    case LOCAL_LOGIN_PROVIDER.ANTIGRAVITY:
      return "Antigravity";
    case LOCAL_LOGIN_PROVIDER.KIRO:
      return "Kiro";
  }
}

function localLoginProviderMark(provider: LocalLoginView["provider"]) {
  switch (provider) {
    case LOCAL_LOGIN_PROVIDER.CODEX:
      return openaiMark;
    case LOCAL_LOGIN_PROVIDER.CLAUDE:
    case LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP:
      return claudeMark;
    case LOCAL_LOGIN_PROVIDER.ANTIGRAVITY:
      return antigravityMark;
    case LOCAL_LOGIN_PROVIDER.KIRO:
      return kiroMark;
  }
}

function ClientMark({ provider }: { provider: LocalLoginView["provider"] }) {
  return <span className="flex size-9 shrink-0 items-center justify-center rounded-md bg-muted/60" aria-hidden="true">
    <img src={localLoginProviderMark(provider)} alt="" className="size-5 dark:invert" />
  </span>;
}

const INACTIVE_LOCAL_LOGIN_BINDING_STATUSES: readonly string[] = [
  LOCAL_LOGIN_BINDING_STATUS.PAUSED,
  LOCAL_LOGIN_BINDING_STATUS.TAKEN_OVER,
  LOCAL_LOGIN_BINDING_STATUS.ACCOUNT_CHANGED,
];

const RETRYABLE_LOCAL_LOGIN_STATUSES: readonly string[] = [
  LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED,
  LOCAL_LOGIN_STATUS.UPLOAD_FAILED,
  LOCAL_LOGIN_STATUS.INVALID,
  LOCAL_LOGIN_STATUS.UNAVAILABLE,
  LOCAL_LOGIN_STATUS.MISSING,
  LOCAL_LOGIN_STATUS.TOKEN_MISSING,
  LOCAL_LOGIN_STATUS.FINGERPRINT_UNAVAILABLE,
  LOCAL_LOGIN_STATUS.UNSUPPORTED,
  LOCAL_LOGIN_STATUS.NON_OFFICIAL_PROVIDER,
  LOCAL_LOGIN_STATUS.API_KEY,
];

function loginStatus(row: LocalLoginView) {
  if (row.status !== LOCAL_LOGIN_STATUS.AVAILABLE) return row.status;
  if (row.binding && (row.binding.identity !== row.identity || row.binding.sourceId !== row.sourceId)) {
    return LOCAL_LOGIN_STATUS.ACCOUNT_CHANGED;
  }
  if (row.binding && !row.binding.enabled && !INACTIVE_LOCAL_LOGIN_BINDING_STATUSES.includes(row.binding.status)) {
    return LOCAL_LOGIN_STATUS.AVAILABLE;
  }
  return row.binding?.status ?? row.status;
}

function localLoginAccountDisplay(
  row: LocalLoginView,
  account: PartnerLlmAccountLifecycleView | null | undefined
) {
  const email =
    row.email?.trim()
    || account?.remote?.accountEmail?.trim()
    || account?.local?.email?.trim()
    || null;
  if (email) return email;
  if (row.provider === LOCAL_LOGIN_PROVIDER.CLAUDE || row.provider === LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP) return null;
  return row.label?.trim() || row.identity?.trim() || null;
}

function supportsCliRenewal(provider: LocalLoginView["provider"]) {
  return provider === LOCAL_LOGIN_PROVIDER.CODEX
    || provider === LOCAL_LOGIN_PROVIDER.CLAUDE
    || provider === LOCAL_LOGIN_PROVIDER.ANTIGRAVITY;
}

function localLoginProviderNoticeKey(provider: LocalLoginView["provider"]) {
  switch (provider) {
    case LOCAL_LOGIN_PROVIDER.CLAUDE:
      return "accounts:localLogin.claudeCliNotice";
    case LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP:
      return "accounts:localLogin.claudeDesktopNotice";
    case LOCAL_LOGIN_PROVIDER.ANTIGRAVITY:
      return "accounts:localLogin.antigravityAutoRenewalNotice";
    case LOCAL_LOGIN_PROVIDER.KIRO:
      return "accounts:localLogin.kiroNotice";
    case LOCAL_LOGIN_PROVIDER.CODEX:
      return null;
  }
}

export function LocalLoginDialog({
  allowed,
  accounts,
  providerChannels,
  open: controlledOpen,
  onOpenChange,
  t,
  onChanged,
  onAddAntigravity
}: {
  allowed: boolean;
  accounts: PartnerLlmAccountLifecycleView[] | null;
  providerChannels: LlmProviderChannelTreeView[];
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  t: Translate;
  onChanged: () => Promise<void>;
  onAddAntigravity?: () => void;
}) {
  const [internalOpen, setInternalOpen] = useState(false);
  const open = controlledOpen ?? internalOpen;
  const setOpen = useCallback((value: boolean) => {
    setInternalOpen(value);
    onOpenChange?.(value);
  }, [onOpenChange]);
  const [rows, setRows] = useState<LocalLoginView[]>([]);
  const [egress,setEgress]=useState<AccountEgress>({egressSource:ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT});
  const [selected, setSelected] = useState<LocalLoginView | null>(null);
  const [pendingDomainConfirm, setPendingDomainConfirm] = useState<{
    view: LocalLoginView;
    egress: AccountEgress;
    domains: string[];
  } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const loading = useRef(false);
  const available = allowed && Boolean(desktopLoginCapability());
  const load = useCallback(async () => {
    if (!available || loading.current) return;
    loading.current = true;
    setChecking(true);
    try { setRows(await discoverLocalLogins()); setError(null); }
    catch (e) { setError(displayApiErrorMessage(e)); }
    finally { loading.current = false; setChecking(false); }
  }, [available]);
  useEffect(() => { void load(); }, [load]);
  useEffect(() => {
    if (open && available) {
      setSelected(null);
      void load();
    }
  }, [open, available, load]);
  useEffect(() => {
    if (!open || !available || busy || selected) return;
    const timer = window.setInterval(() => { if (!loading.current) void load(); }, 30000);
    return () => window.clearInterval(timer);
  }, [open, available, busy, selected, load]);
  if (!available) return null;
  const count = rows.filter(r => r.status === LOCAL_LOGIN_STATUS.AVAILABLE && !r.binding?.enabled).length;
  async function beginSync(row: LocalLoginView) {
    setBusy(true); setError(null);
    try {
      const inspected = await inspectLocalLogin(row.provider);
      setRows(current => current.map(value => value.provider === row.provider ? inspected : value));
      if (inspected.status === LOCAL_LOGIN_STATUS.AVAILABLE) {
        setEgress({egressSource:ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT});
        setSelected(inspected);
      }
    } catch (e) { setError(displayApiErrorMessage(e)); }
    finally { setBusy(false); }
  }
  async function mutate(operation: () => Promise<void>) {
    setBusy(true); setError(null);
    try { await operation(); setSelected(null); setPendingDomainConfirm(null); await load(); void onChanged().catch(e => setError(displayApiErrorMessage(e))); }
    catch (e) {
      await load();
      setError(displayApiErrorMessage(e));
    }
    finally { setBusy(false); }
  }
  async function confirmConnect(view: LocalLoginView, targetEgress: AccountEgress, confirmedDomains?: string[]) {
    setBusy(true); setError(null);
    try {
      await connectLocalLogin(view, targetEgress, confirmedDomains);
      setSelected(null);
      setPendingDomainConfirm(null);
      await load();
      void onChanged().catch(e => setError(displayApiErrorMessage(e)));
    } catch (e) {
      if (!confirmedDomains?.length && isOutboundDomainPolicyError(e)) {
        const candidateDomains = resolveCandidateDomainsForError(
          e,
          localLoginChannelAllowedDomains(view.provider, providerChannels)
        );
        if (candidateDomains.length > 0) {
          setPendingDomainConfirm({ view, egress: targetEgress, domains: candidateDomains });
          return;
        }
      }
      setPendingDomainConfirm(null);
      await load();
      setError(displayApiErrorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  return <>
    <Button variant="outline" size="sm" title={count ? t("accounts:localLogin.detected", { count }) : undefined} onClick={() => { setSelected(null); setOpen(true); void load(); }}>
      <Laptop className="size-4" />{t("accounts:localLogin.entry")}{count ? <span className="text-xs text-muted-foreground">({count})</span> : null}
    </Button>
    <Dialog open={open} onOpenChange={value => { if (!value && busy) return; setOpen(value); setSelected(null); }}>
      <DialogContent
        className={`flex max-h-[85dvh] flex-col ${selected ? "w-[min(440px,calc(100vw-2rem))]" : "w-[min(540px,calc(100vw-2rem))]"}`}
        closeLabel={t("common:close")}
        showCloseButton={!busy}
        onEscapeKeyDown={(event) => { if (busy) event.preventDefault(); }}
        onPointerDownOutside={(event) => { if (busy) event.preventDefault(); }}
      >
        <DialogHeader className="shrink-0 border-b border-border/70 px-5 pb-3 pt-4 pr-12">
          <DialogTitle className="text-lg">{t(selected ? "accounts:localLogin.confirmTitle" : "accounts:localLogin.title")}</DialogTitle>
          {!selected ? <DialogDescription>{t("accounts:localLogin.description")}</DialogDescription> : null}
        </DialogHeader>
        <div className="min-h-0 overflow-y-auto px-5" aria-busy={checking || busy}>
          {error ? <div role="alert" className="my-4 flex items-start gap-2 rounded-md border border-destructive/20 bg-destructive/5 p-3 text-sm text-destructive"><Info className="mt-0.5 size-4 shrink-0" /><p className="min-w-0 break-words">{error}</p></div> : null}
          {selected ? (() => {
            const selectedBindingMatches = Boolean(
              selected.binding
              && selected.binding.identity === selected.identity
              && selected.binding.sourceId === selected.sourceId
            );
            const selectedAccount = selectedBindingMatches
              ? accounts?.find(account => account.local?.accountKey === selected.binding?.accountKey)
              : null;
            const selectedDisplay = localLoginAccountDisplay(selected, selectedAccount);
            const selectedDomains = localLoginChannelAllowedDomains(selected.provider, providerChannels);
            return <div className="py-5">
            <div className="flex items-center gap-3">
              <ClientMark provider={selected.provider} />
              <div className="min-w-0 space-y-1">
                <p className="text-sm font-semibold">{localLoginProviderLabel(selected.provider)}</p>
                {selectedDisplay ? <p className="break-all text-sm text-muted-foreground">{selectedDisplay}</p> : null}
              </div>
            </div>
            <div className="mt-4">{selectedAccount?.local ? <p className="text-xs text-muted-foreground">{t("accounts:keepExit")}</p>
            : <AccountEgressFields egress={egress} onEgressChange={setEgress} busy={busy} t={t} localLogin/>}</div>
            <OutboundDomainNotice domains={selectedDomains} t={t} className="mt-4" />
            <DialogDescription asChild className="mt-4 space-y-1">
              <div>
                <p>{t("accounts:localLogin.confirmSyncDescription")}</p>
                <p>{t("accounts:localLogin.confirmRoutingDescription")}</p>
              </div>
            </DialogDescription>
          </div>;
          })() : <div className="divide-y divide-border/70">
            {!rows.length ? <div className="flex min-h-40 items-center justify-center gap-2 text-sm text-muted-foreground" role="status">
              {checking ? <LoaderCircle className="size-4 animate-spin" /> : <Info className="size-4" />}
              {t(checking ? "accounts:localLogin.checking" : "accounts:localLogin.noResults")}
            </div> : null}
            {rows.map(row => {
              const status = loginStatus(row);
              const ready = status === LOCAL_LOGIN_STATUS.AVAILABLE || status === LOCAL_LOGIN_STATUS.SYNCED;
              const waiting = status === LOCAL_LOGIN_STATUS.PENDING || status === LOCAL_LOGIN_STATUS.EXPIRED;
              const antigravityCredentialsMissing = row.provider === LOCAL_LOGIN_PROVIDER.ANTIGRAVITY && status === LOCAL_LOGIN_STATUS.MISSING;
              const unboundAuthorizationRequired = !row.binding && status === LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED;
              const StatusIcon = ready ? CircleCheck : waiting ? Clock3 : Info;
              const bindingMatches = Boolean(row.binding && row.binding.identity === row.identity && row.binding.sourceId === row.sourceId);
              const account = bindingMatches
                ? accounts?.find(account => account.local?.accountKey === row.binding?.accountKey)
                : null;
              const accountDisplay = localLoginAccountDisplay(row, account);
              const providerNoticeKey = localLoginProviderNoticeKey(row.provider);
              const supplyStatus: LocalLoginSupplyStatus = !account?.remote
                ? LOCAL_LOGIN_SUPPLY_STATUS.UNKNOWN
                : !account.remote.routingPolicyEnabled || (!account.remote.publicRouteEnabled && !account.remote.privateSpaceIds.length)
                  ? LOCAL_LOGIN_SUPPLY_STATUS.DISABLED
                  : account.availability.effective ? LOCAL_LOGIN_SUPPLY_STATUS.READY : LOCAL_LOGIN_SUPPLY_STATUS.UNAVAILABLE;
              return <div key={row.provider} className="flex items-start gap-3 py-3">
                <ClientMark provider={row.provider} />
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex min-h-5 flex-wrap items-center justify-between gap-x-3 gap-y-1">
                    <p className="text-sm font-semibold">{localLoginProviderLabel(row.provider)}</p>
                    <span className={`inline-flex min-w-0 items-center gap-1.5 text-xs ${ready ? "text-emerald-700 dark:text-emerald-400" : status === LOCAL_LOGIN_STATUS.UPLOAD_FAILED ? "text-destructive" : "text-muted-foreground"}`}>
                      <StatusIcon className="size-3.5 shrink-0" />{t(
                        antigravityCredentialsMissing
                          ? "accounts:localLogin.labels.credentialsNotFound"
                          : unboundAuthorizationRequired
                            ? "accounts:localLogin.labels.authorizationRequiredUnbound"
                            : `accounts:localLogin.labels.${status}`
                      )}
                    </span>
                  </div>
                  {accountDisplay ? <p className="break-all text-sm">{accountDisplay}</p> : null}
                  {!ready ? <p className="text-xs leading-5 text-muted-foreground">{t(
                    antigravityCredentialsMissing
                      ? "accounts:localLogin.states.antigravityCredentialsNotFound"
                      : unboundAuthorizationRequired
                        ? "accounts:localLogin.states.authorizationRequiredUnbound"
                        : `accounts:localLogin.states.${status}`,
                    { client: localLoginProviderLabel(row.provider) }
                  )}</p> : null}
                  {providerNoticeKey && (ready || waiting || row.binding?.enabled) ? <p className="text-xs leading-5 text-muted-foreground">{t(providerNoticeKey)}</p> : null}
                  {row.binding ? <dl className="flex flex-wrap gap-x-2 gap-y-1 text-xs leading-5">
                    <dt className="text-muted-foreground">{t("accounts:localLogin.supplyStatus")}</dt>
                    <dd className={supplyStatus === LOCAL_LOGIN_SUPPLY_STATUS.READY ? "text-emerald-700 dark:text-emerald-400" : "text-muted-foreground"}>{t(`accounts:localLogin.supply.${supplyStatus}`)}</dd>
                  </dl> : null}
                  {row.binding && row.binding.pendingStops.length > 0 ? <p className="text-xs leading-5 text-muted-foreground">{t("accounts:localLogin.supplyPausePending")}</p> : null}
                  {row.expiresAt && (ready || waiting) ? <p className="text-xs leading-5 text-muted-foreground">{t("accounts:localLogin.expiry")}: <span className="tabular-nums">{new Date(row.expiresAt * 1000).toLocaleString()}</span></p> : null}
                  {row.renewal.status !== LOCAL_LOGIN_RENEWAL_STATUS.IDLE ? <div className="space-y-1 text-xs leading-5 text-muted-foreground" role="status">
                    <p className="flex items-center gap-1.5"><RefreshCw className={`size-3.5 shrink-0 ${row.renewal.status === LOCAL_LOGIN_RENEWAL_STATUS.RUNNING ? "animate-spin" : ""}`} />{t(`accounts:localLogin.renewal.${row.renewal.status}`)}</p>
                    {row.renewal.errorBizCode ? <p>{t(`apiErrors:${row.renewal.errorBizCode}`)}</p> : null}
                    {row.renewal.nextAttemptAt ? <p>{t("accounts:localLogin.renewal.nextAttempt", { time: new Date(row.renewal.nextAttemptAt * 1000).toLocaleTimeString() })}</p> : null}
                  </div> : null}
                  {row.binding?.enabled ? <div className="-ml-2 flex flex-wrap gap-1">
                    {supportsCliRenewal(row.provider) && status !== LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED ? <Button variant="ghost" size="sm" className="h-8 px-2" title={t("accounts:localLogin.renewal.tooltip")} disabled={busy || checking || row.renewal.status === LOCAL_LOGIN_RENEWAL_STATUS.RUNNING} onClick={() => void mutate(async () => { await renewLocalLogin(row.provider); })}><RefreshCw className="size-3.5" />{t("accounts:localLogin.renewal.action")}</Button> : null}
                    {RETRYABLE_LOCAL_LOGIN_STATUSES.includes(status) ? <Button size="sm" className="h-8" disabled={busy || checking} onClick={() => void beginSync(row)}>{t(status === LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED ? "accounts:localLogin.authorizeSync" : "accounts:localLogin.retrySync")}<RefreshCw className="size-3.5" /></Button> : null}
                    <Button variant="ghost" size="sm" className="h-auto min-h-8 whitespace-normal px-2 text-muted-foreground" disabled={busy || checking} title={t("accounts:localLogin.disconnect")} onClick={() => void mutate(() => disconnectLocalLogin(row.provider))}><Unplug className="size-3.5 shrink-0" />{t("accounts:localLogin.disconnectShort")}</Button>
                  </div>
                    : row.status === LOCAL_LOGIN_STATUS.AVAILABLE || row.status === LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED ? <Button size="sm" className="h-8" disabled={busy || checking} onClick={() => {
                      if (row.status === LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED) void beginSync(row);
                      else setSelected(row);
                    }}>{t(
                      row.status === LOCAL_LOGIN_STATUS.AUTHORIZATION_REQUIRED
                        ? (row.binding ? "accounts:localLogin.authorizeSync" : "accounts:localLogin.authorizeInspect")
                        : "accounts:localLogin.connect"
                    )}<ArrowUpRight className="size-3.5" /></Button>
                    : row.status === LOCAL_LOGIN_STATUS.EXPIRED && supportsCliRenewal(row.provider) ? <Button variant="outline" size="sm" className="h-8" title={t("accounts:localLogin.renewal.tooltip")} disabled={busy || checking || row.renewal.status === LOCAL_LOGIN_RENEWAL_STATUS.RUNNING} onClick={() => void mutate(async () => { await renewLocalLogin(row.provider); })}><RefreshCw className={`size-3.5 ${row.renewal.status === LOCAL_LOGIN_RENEWAL_STATUS.RUNNING ? "animate-spin" : ""}`} />{t("accounts:localLogin.renewal.action")}</Button> : null}
                  {(antigravityCredentialsMissing || status === LOCAL_LOGIN_STATUS.LOGIN_DETECTED) && !row.binding?.enabled && onAddAntigravity ? <Button variant="outline" size="sm" className="h-8" disabled={busy || checking} onClick={() => {
                    setOpen(false);
                    onAddAntigravity();
                  }}>{t("accounts:localLogin.addAntigravity")}<ArrowUpRight className="size-3.5" /></Button> : null}
                </div>
              </div>;
            })}
          </div>}
        </div>
        <DialogFooter className="shrink-0 border-t border-border/70 bg-muted/20 px-5 py-3">
          {selected ? <>
            <Button size="sm" variant="outline" disabled={busy} onClick={() => { setSelected(null); setError(null); }}><ArrowLeft className="size-4" />{t("accounts:localLogin.back")}</Button>
            <Button size="sm" disabled={busy || needsProxy(egress)} onClick={() => void confirmConnect(selected, egress)}>{busy ? <LoaderCircle className="size-4 shrink-0 animate-spin" /> : null}{t("accounts:localLogin.confirm")}</Button>
          </> : <Button variant="outline" size="sm" disabled={busy || checking} onClick={() => void load()}><RefreshCw className={`size-4 ${checking ? "animate-spin" : ""}`} />{t(checking ? "accounts:localLogin.checking" : "accounts:localLogin.rescan")}</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>
    <ConfirmOutboundDomainsDialog
      open={Boolean(pendingDomainConfirm)}
      domains={pendingDomainConfirm?.domains ?? []}
      channelLabel={pendingDomainConfirm ? localLoginProviderLabel(pendingDomainConfirm.view.provider) : null}
      busy={busy}
      t={t}
      onCancel={() => setPendingDomainConfirm(null)}
      onConfirm={() => {
        if (!pendingDomainConfirm) return;
        void confirmConnect(pendingDomainConfirm.view, pendingDomainConfirm.egress, pendingDomainConfirm.domains);
      }}
    />
  </>;
}
