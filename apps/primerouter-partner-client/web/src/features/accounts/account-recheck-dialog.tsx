import { browserError } from "../../api";
import { useCallback, useEffect, useRef, useState } from "react";
import { CheckCircle2, LoaderCircle, RotateCw, TriangleAlert, XCircle } from "lucide-react";
import type { PartnerLlmAccountLifecycleView } from "../../api";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "../../components/ui/dialog";
import { displayApiErrorMessage, displayErrorIdentity } from "../../domain/partner-web-errors";
import { servingLabel } from "../../domain/account-lifecycle";
import type { Translate } from "../../domain/llm-provider";
import { cn } from "../../lib/utils";
import {
  AVAILABILITY_STATE,
  RECHECK_DIALOG_STATUS,
  SERVING_REASON_SOURCE,
  SERVING_STATE,
  type RecheckDialogStatus,
} from "../../constants/domain";
import { PartnerWebErrorCode } from "../../constants/error-codes";
import { formatUpstreamBody } from "./format-upstream-body";
import { RecheckItems } from "./recheck-items";
import { subscribeProbeProgress, subscribeProbeConnection, type ProbeProgress } from "../../domain/probe-progress";

type RecheckStatus = RecheckDialogStatus;
type AccountRecheckDialogProps = {
  row: PartnerLlmAccountLifecycleView | null;
  t: Translate;
  onClose: () => void;
  onRecheck: (row: PartnerLlmAccountLifecycleView, requestId: string) => Promise<PartnerLlmAccountLifecycleView | null>;
};

export function AccountRecheckDialog({ row, t, onClose, onRecheck }: AccountRecheckDialogProps) {
  const [status, setStatus] = useState<RecheckStatus>(RECHECK_DIALOG_STATUS.RUNNING);
  const [result, setResult] = useState<PartnerLlmAccountLifecycleView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<ProbeProgress | null>(null);
  const [connected, setConnected] = useState(false);
  useEffect(() => subscribeProbeConnection(setConnected), []);
  const unsubscribeRef = useRef<(() => void) | null>(null);
  const runNumberRef = useRef(0);
  const inFlightRef = useRef(false);

  const runRecheck = useCallback(async () => {
    if (!row?.remote || inFlightRef.current) return;
    inFlightRef.current = true;
    const runNumber = ++runNumberRef.current;
    const requestId = crypto.randomUUID();
    unsubscribeRef.current?.();
    setProgress(null);
    unsubscribeRef.current = subscribeProbeProgress(row.remote.credentialRegistrationId, requestId, (next) => {
      if (runNumberRef.current !== runNumber) return;
      setProgress(next);
      if (next.completed && next.outcome) {
        inFlightRef.current = false;
        setStatus(next.outcome === SERVING_STATE.READY
          ? RECHECK_DIALOG_STATUS.READY
          : next.outcome === SERVING_STATE.PENDING
            ? RECHECK_DIALOG_STATUS.PENDING
            : next.outcome === SERVING_STATE.BLOCKED
              ? RECHECK_DIALOG_STATUS.BLOCKED
              : RECHECK_DIALOG_STATUS.FAILED);
      }
    });
    setStatus(RECHECK_DIALOG_STATUS.RUNNING);
    setResult(null);
    setError(null);
    try {
      const next = await onRecheck(row, requestId);
      if (runNumberRef.current !== runNumber) return;
      if (!next?.remote) throw browserError(PartnerWebErrorCode.PARTNER_WEB_RECHECK_RESULT_UNAVAILABLE);
      setResult(next);
      setStatus(next.availability.state === AVAILABILITY_STATE.READY
        ? RECHECK_DIALOG_STATUS.READY
        : next.availability.state === AVAILABILITY_STATE.PENDING
          ? RECHECK_DIALOG_STATUS.PENDING
          : RECHECK_DIALOG_STATUS.BLOCKED);
    } catch (cause) {
      if (runNumberRef.current !== runNumber) return;
      setError(displayApiErrorMessage(cause));
      setStatus(RECHECK_DIALOG_STATUS.FAILED);
    } finally {
      if (runNumberRef.current === runNumber) inFlightRef.current = false;
    }
  }, [onRecheck, row]);

  useEffect(() => {
    if (!row?.remote) return;
    let active = true;
    queueMicrotask(() => { if (active) void runRecheck(); });
    return () => {
      active = false;
      unsubscribeRef.current?.();
      runNumberRef.current += 1;
      inFlightRef.current = false;
    };
  }, [row?.remote?.credentialRegistrationId]);

  if (!row?.remote) return null;
  const reason = result?.remote?.serving.primaryReason;
  const evidence = reason?.evidence;
  const detail = reason?.source === SERVING_REASON_SOURCE.INCONSISTENT_STATE
    ? t("accounts:servingReasonEvidenceMissing")
    : reason ? displayErrorIdentity({ errorCode: reason.code, bizCode: evidence?.bizCode ?? null }) : null;
  const label: Record<RecheckStatus, string> = {
    [RECHECK_DIALOG_STATUS.RUNNING]: "recheckStatusRunning",
    [RECHECK_DIALOG_STATUS.READY]: "recheckResultReady",
    [RECHECK_DIALOG_STATUS.BLOCKED]: "recheckResultBlocked",
    [RECHECK_DIALOG_STATUS.PENDING]: "recheckResultPending",
    [RECHECK_DIALOG_STATUS.FAILED]: "recheckStatusFailed"
  };
  const Icon = status === RECHECK_DIALOG_STATUS.RUNNING ? LoaderCircle : status === RECHECK_DIALOG_STATUS.READY ? CheckCircle2
    : status === RECHECK_DIALOG_STATUS.FAILED ? XCircle : TriangleAlert;

  return (
    <Dialog open onOpenChange={(open) => !open && status !== RECHECK_DIALOG_STATUS.RUNNING && onClose()}>
      <DialogContent className="flex max-h-[85dvh] w-[calc(100%-2rem)] max-w-xl flex-col p-0" closeLabel={t("common:close")} showCloseButton={status !== RECHECK_DIALOG_STATUS.RUNNING}>
        <div className="border-b border-border/70 px-5 py-4 pr-14">
          <DialogTitle>{t("accounts:recheckTitle")}</DialogTitle>
          <DialogDescription className="mt-1 break-words">{row.displayName}</DialogDescription>
        </div>
        <div className="min-h-0 space-y-4 overflow-auto p-5">
          <div role="status" aria-live="polite" className={cn("flex items-start gap-2 text-sm font-medium",
            status === RECHECK_DIALOG_STATUS.READY && "text-emerald-600 dark:text-emerald-400",
            status === RECHECK_DIALOG_STATUS.FAILED && "text-destructive",
            (status === RECHECK_DIALOG_STATUS.BLOCKED || status === RECHECK_DIALOG_STATUS.PENDING) && "text-amber-700 dark:text-amber-400")}>
            <Icon className={cn("mt-0.5 size-4 shrink-0", status === RECHECK_DIALOG_STATUS.RUNNING && "animate-spin")} />
            <span>{result ? t("accounts:recheckResult", { status: servingLabel(result, t) }) : t(`accounts:${label[status]}`)}</span>
          </div>
          {error ? <p className="break-words text-sm text-destructive">{error}</p> : null}
          {!connected && !progress?.completed ? <p className="text-xs text-amber-700">{t("accounts:recheckLiveReconnecting")}</p> : null}
          <RecheckItems progress={progress} running={status === RECHECK_DIALOG_STATUS.RUNNING} t={t} />
          {status !== RECHECK_DIALOG_STATUS.READY && detail ? <p className="break-words text-sm leading-6">{detail}</p> : null}
          {status !== RECHECK_DIALOG_STATUS.READY && evidence?.upstreamStatusCode != null ? (
            <p className="text-xs text-muted-foreground">{t("accounts:healthUpstreamHttpStatus", { status: evidence.upstreamStatusCode })}</p>
          ) : null}
          {status !== RECHECK_DIALOG_STATUS.READY && evidence?.upstreamBody != null ? (
            <div className="min-w-0">
              <div className="text-xs text-muted-foreground">{t("accounts:upstreamBody")}</div>
              <pre className="mt-2 max-h-64 overflow-y-auto whitespace-pre-wrap break-all rounded-md bg-muted/70 p-3 font-mono text-xs leading-5 [overflow-wrap:anywhere]">{formatUpstreamBody(evidence.upstreamBody)}</pre>
            </div>
          ) : null}
        </div>
        <DialogFooter className="border-t border-border/70 px-5 py-4">
          <Button variant="outline" onClick={onClose} disabled={status === RECHECK_DIALOG_STATUS.RUNNING}>{t("common:close")}</Button>
          {status !== RECHECK_DIALOG_STATUS.RUNNING && status !== RECHECK_DIALOG_STATUS.READY ? (
            <Button onClick={() => void runRecheck()}><RotateCw className="size-4" />{t("accounts:recheckAgain")}</Button>
          ) : null}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
