import { browserError, PartnerWebApiError } from "../../api";
import { useRef, useState } from "react";
import { Coins, LoaderCircle, RotateCcw, Ticket } from "lucide-react";
import { queryAccountBenefits, queryAccountResetResult, resetAccountBenefits, type AccountBenefits, type AccountResetResult } from "../../api";
import { ACCOUNT_BENEFITS_RESET_OUTCOME } from "../../constants/domain";
import { PartnerWebErrorCode } from "../../constants/error-codes";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "../../components/ui/dialog";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "../../components/ui/tooltip";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import type { Translate } from "../../domain/llm-provider";
import { formatLocaleNumber } from "../../i18n/format";
import { formatTime } from "./account-error-history-dialog";

function savedConfirmation(key: string): { id: string; startedAt: number } | null {
  try {
    const value = JSON.parse(localStorage.getItem(key) ?? "null");
    return typeof value?.id === "string" && typeof value?.startedAt === "number" ? value : null;
  } catch { return null; }
}

function isDefinitiveResetRejection(cause: unknown) {
  if (!(cause instanceof PartnerWebApiError)) return false;
  const httpCode = cause.remoteError?.httpCode ?? cause.status;
  return httpCode >= 400 && httpCode < 500 && httpCode !== 408;
}

export function AccountBenefitsCell({ accountId, codex, enabled, canReadResult, t, onUpdated }: {
  accountId: string; codex: boolean; enabled: boolean; canReadResult: boolean; t: Translate; onUpdated: () => void;
}) {
  const [data, setData] = useState<AccountBenefits | null>(null);
  const [result, setResult] = useState<AccountResetResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const operationStorageKey = `primerouter:reset-confirmation:${accountId}`;
  const operation = useRef(savedConfirmation(operationStorageKey));
  const busy = loading || resetting || !enabled;
  const unconfirmed = result?.outcome === ACCOUNT_BENEFITS_RESET_OUTCOME.UNCONFIRMED;
  const queryLabel = t(codex ? "accounts:benefitsQuery" : "accounts:benefitsQueryResetCards");

  function clearOperation() {
    operation.current = null;
    try { localStorage.removeItem(operationStorageKey); }
    catch (cause) { console.error("Failed to remove reset confirmation", cause); }
  }

  async function readResult() {
    if (!operation.current) return;
    setResetting(true); setError(null);
    try {
      const next = await queryAccountResetResult(accountId, operation.current.id);
      if (!next) { setError(t("accounts:benefitsResultPending")); return; }
      setResult(next);
      if (next.benefits) setData(next.benefits);
      if (next.outcome !== ACCOUNT_BENEFITS_RESET_OUTCOME.UNCONFIRMED) {
        clearOperation();
      }
    } catch (cause) { setError(`${t("accounts:benefitsCheckResult")} · ${displayApiErrorMessage(cause)}`); }
    finally { setResetting(false); }
  }

  async function query() {
    setLoading(true); setError(null);
    try {
      setData(await queryAccountBenefits(accountId));
      if (operation.current && Date.now() - operation.current.startedAt >= 24 * 60 * 60 * 1000) {
        clearOperation();
        setResult(null);
      }
    }
    catch (cause) { setError(`${queryLabel} · ${displayApiErrorMessage(cause)}`); }
    finally { setLoading(false); }
  }

  async function reset() {
    setResetting(true); setError(null);
    let dispatched = false;
    const nextOperation = operation.current ?? { id: crypto.randomUUID(), startedAt: Date.now() };
    try {
      try { localStorage.setItem(operationStorageKey, JSON.stringify(nextOperation)); }
      catch { throw browserError(PartnerWebErrorCode.PARTNER_WEB_CONFIRMATION_STORAGE_UNAVAILABLE); }
      operation.current = nextOperation;
      dispatched = true;
      const next = await resetAccountBenefits(accountId, nextOperation.id);
      setResult(next); if (next.benefits) setData(next.benefits);
      setConfirm(false);
      if (next.outcome !== ACCOUNT_BENEFITS_RESET_OUTCOME.UNCONFIRMED) {
        clearOperation();
      }
      if (next.outcome === ACCOUNT_BENEFITS_RESET_OUTCOME.RESET || next.outcome === ACCOUNT_BENEFITS_RESET_OUTCOME.ALREADY_USED) onUpdated();
    } catch (cause) {
      if (!dispatched || isDefinitiveResetRejection(cause)) {
        clearOperation();
      }
      setConfirm(false);
      setError(`${t("accounts:benefitsReset")} · ${displayApiErrorMessage(cause)}`);
    }
    finally { setResetting(false); }
  }

  const balance = data?.credits?.balance;
  const points = data?.credits?.unlimited ? t("accounts:benefitsUnlimited")
    : balance != null && Number.isFinite(Number(balance)) ? formatLocaleNumber(Number(balance)) : "-";
  const outcomes: readonly string[] = Object.values(ACCOUNT_BENEFITS_RESET_OUTCOME);
  return <div className="mt-1.5 min-w-0 space-y-1 text-xs">
    <TooltipProvider delayDuration={200}>
      <div className="flex flex-wrap items-center gap-1">
        <Tooltip><TooltipTrigger asChild>
          <Button size="sm" variant="ghost" className="h-6 gap-1 px-1 text-xs" disabled={busy} onClick={() => void query()}>
            {loading ? <LoaderCircle className="size-3 animate-spin" /> : <Ticket className="size-3" />}
            {queryLabel}
          </Button>
        </TooltipTrigger><TooltipContent>{queryLabel}</TooltipContent></Tooltip>
        <Tooltip><TooltipTrigger asChild>
          <Button size="sm" variant="ghost" className="h-6 gap-1 px-1 text-xs"
            disabled={loading || resetting || (operation.current ? !canReadResult : busy || !data?.canReset || unconfirmed)}
            onClick={() => operation.current ? void readResult() : setConfirm(true)}>
            {resetting ? <LoaderCircle className="size-3 animate-spin" /> : <RotateCcw className="size-3" />}
            {t(operation.current ? "accounts:benefitsCheckResult" : "accounts:benefitsReset")}
          </Button>
        </TooltipTrigger><TooltipContent>{t(operation.current ? "accounts:benefitsCheckResult" : "accounts:benefitsReset")}</TooltipContent></Tooltip>
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-muted-foreground">
        <span>{t("accounts:benefitsResetCount", { value: data?.remainingResets ?? "-" })}</span>
        {codex ? <Tooltip><TooltipTrigger asChild>
          <span className="inline-flex min-w-0 items-center gap-1">
            <Coins className="size-3 shrink-0" /><span className="break-all">{t("accounts:benefitsPoints", { value: points })}</span>
          </span>
        </TooltipTrigger><TooltipContent>{t("accounts:benefitsPointsHint")}{balance != null ? <div>{balance}</div> : null}</TooltipContent></Tooltip> : null}
      </div>
    </TooltipProvider>
    {data && data.availableResets !== data.remainingResets ? <div className="text-muted-foreground">
      {t("accounts:benefitsAvailable", { count: data.availableResets ?? "-" })}
    </div> : null}
    {data?.resetCards.map((card, index) => <div key={`${card.label}:${index}`} className="text-muted-foreground">
      {card.expiresAt ? t("accounts:benefitsExpires", { time: formatTime(card.expiresAt) }) : null}
    </div>)}
    {data?.cooldownUntil ? <div className="text-muted-foreground">{t("accounts:benefitsCooldownUntil", { time: formatTime(data.cooldownUntil) })}</div> : null}
    {data?.queryIncomplete ? <div className="text-amber-600">{t("accounts:benefitsQueryIncomplete")}</div> : null}
    {result ? <div role="status" className={result.outcome === ACCOUNT_BENEFITS_RESET_OUTCOME.RESET ? "text-emerald-600" : "text-muted-foreground"}>
      {t(`accounts:benefitsOutcome${outcomes.includes(result.outcome) ? result.outcome : ACCOUNT_BENEFITS_RESET_OUTCOME.UNCONFIRMED}`)}
      {result.outcome === ACCOUNT_BENEFITS_RESET_OUTCOME.RESET && !result.quotaRefreshed ? <div>{t("accounts:benefitsQuotaRefreshPending")}</div> : null}
    </div> : null}
    {error ? <div role="alert" className="max-w-64 whitespace-normal break-words text-destructive">{error}</div> : null}
    <Dialog open={confirm} onOpenChange={(open) => !resetting && setConfirm(open)}>
      <DialogContent className="max-w-sm">
        <DialogTitle>{t("accounts:benefitsConfirmTitle")}</DialogTitle>
        <DialogDescription>{t("accounts:benefitsConfirmDescription")}</DialogDescription>
        <DialogFooter>
          <Button variant="outline" disabled={resetting} onClick={() => setConfirm(false)}>{t("common:cancel")}</Button>
          <Button disabled={resetting} onClick={() => void reset()}>{resetting ? <LoaderCircle className="mr-1 size-3 animate-spin" /> : null}{t("accounts:benefitsReset")}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </div>;
}
