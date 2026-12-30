import { useEffect, useMemo, useState, type ReactNode } from "react";
import { AlertCircle, ChevronLeft, ChevronRight, RefreshCw } from "lucide-react";
import {
  partnerLlmAccountErrors,
  type PartnerLlmAccountErrorEvent,
  type PartnerLlmAccountErrorEventPage,
  type PartnerLlmAccountErrorOperation,
  type PartnerLlmAccountLifecycleView
} from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { CopyTextButton } from "../../components/ui/copy-text-button";
import { Dialog, DialogContent, DialogTitle } from "../../components/ui/dialog";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "../../components/ui/select";
import {
  ACCOUNT_ERROR_OPERATION_TYPE,
  ACCOUNT_PROBLEM_SCOPE_TYPE,
} from "../../constants/domain";
import type { Translate } from "../../domain/llm-provider";
import {
  displayApiErrorMessage,
  displayErrorIdentity,
  tryDisplayErrorIdentity
} from "../../domain/partner-web-errors";
import { formatLocaleDateTime } from "../../i18n/format";
import { cn } from "../../lib/utils";
import {
  cleanText,
  isAccountAccessBlockErrorEvent,
  isIdentityVerificationErrorEvent,
  isTosViolationErrorEvent,
  isUnclassifiedErrorEvent,
  resolveProblemPresentation
} from "./account-error-presentation";
import { formatUpstreamBody } from "./format-upstream-body";
import { accountProblemScopeLabel } from "../../domain/account-problem-scope";

type AccountErrorHistoryDialogProps = {
  row: PartnerLlmAccountLifecycleView | null;
  t: Translate;
  onClose: () => void;
};

const PAGE_SIZE = 20;

export function AccountErrorHistoryDialog({ row, t, onClose }: AccountErrorHistoryDialogProps) {
  const accountId = row?.remote?.credentialRegistrationId ?? null;
  const [pageNo, setPageNo] = useState(1);
  const [operationType, setOperationType] = useState<PartnerLlmAccountErrorOperation | "ALL">("ALL");
  const [page, setPage] = useState<PartnerLlmAccountErrorEventPage | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [showHistory, setShowHistory] = useState(false);

  const [prevAccountId, setPrevAccountId] = useState(accountId);
  if (prevAccountId !== accountId) {
    setPrevAccountId(accountId);
    setShowHistory(false);
    setOperationType("ALL");
    setPageNo(1);
    setPage(null);
    setSelectedId(null);
    setError(null);
    setLoading(false);
  }

  function changeOperationType(next: PartnerLlmAccountErrorOperation | "ALL") {
    setOperationType(next);
    setPageNo(1);
    setPage(null);
    setSelectedId(null);
    setError(null);
  }

  useEffect(() => {
    if (!accountId || !showHistory) return;
    let active = true;
    setLoading(true);
    setError(null);
    partnerLlmAccountErrors(accountId, {
      pageNo,
      pageSize: PAGE_SIZE,
      operationType: operationType === "ALL" ? undefined : operationType
    })
      .then((nextPage) => {
        if (!active) return;
        setPage(nextPage);
        setSelectedId((current) => {
          if (current && nextPage.items.some((item) => item.id === current)) return current;
          return nextPage.items[0]?.id ?? null;
        });
      })
      .catch((reason) => active && setError(displayApiErrorMessage(reason)))
      .finally(() => active && setLoading(false));
    return () => {
      active = false;
    };
  }, [accountId, operationType, pageNo, reloadKey, showHistory]);

  const selected = useMemo(
    () => page?.items.find((item) => item.id === selectedId) ?? page?.items[0] ?? null,
    [page, selectedId]
  );
  const pageCount = Math.max(1, Math.ceil((page?.total ?? 0) / PAGE_SIZE));

  if (!row) return null;

  const currentProblems = row.remote?.statusSnapshot.currentProblems ?? [];

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="flex h-[min(48rem,calc(100vh-2rem))] w-[calc(100%-2rem)] max-w-6xl flex-col overflow-hidden p-0" closeLabel={t("common:close")}>
        <div className="flex min-h-16 items-center gap-3 border-b border-border/70 px-5 py-4 pr-14">
          <div className="flex size-9 shrink-0 items-center justify-center rounded-md bg-destructive/10 text-destructive">
            <AlertCircle className="size-4.5" />
          </div>
          <div className="min-w-0">
            <DialogTitle className="truncate text-sm">{t("accounts:errorHistory")}</DialogTitle>
            <div className="mt-1 truncate text-xs text-muted-foreground">{row.displayName}</div>
          </div>
        </div>

        <div className="flex gap-2 border-b px-5 py-3">
          <Button variant={showHistory ? "outline" : "default"} onClick={() => setShowHistory(false)}>{t("accounts:currentProblems")}</Button>
          <Button variant={showHistory ? "default" : "outline"} onClick={() => setShowHistory(true)}>{t("accounts:allErrorHistory")}</Button>
        </div>
        {!showHistory ? <section className="min-h-0 flex-1 overflow-y-auto px-5 py-3">
          <div className="text-sm font-medium">
            {t("accounts:currentProblems")} ({currentProblems.length})
          </div>
          {currentProblems.length ? (
            <div className="mt-3 divide-y divide-border">
              {currentProblems.map((problem) => {
                const presented = resolveProblemPresentation(problem, t);
                return (
                  <div
                    key={problem.eventId}
                    className={cn(
                      "select-text space-y-2.5 py-3.5 text-xs",
                      presented.unclassified && "my-2 rounded-md border border-amber-500/40 bg-amber-500/5 px-3"
                    )}
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2 text-muted-foreground">
                      <span className="flex min-w-0 flex-wrap items-center gap-1.5 break-words">
                        {presented.unclassified ? (
                          <Badge tone="warning" className="px-1.5 py-0 text-[10px]">
                            {t("accounts:problemKindUnclassified")}
                          </Badge>
                        ) : null}
                        {presented.identityVerificationRequired ? (
                          <Badge tone="danger" className="px-1.5 py-0 text-[10px]">
                            {t("accounts:problemKindIdentityVerification")}
                          </Badge>
                        ) : null}
                        {presented.tosViolation ? (
                          <Badge tone="danger" className="px-1.5 py-0 text-[10px]">
                            {t("accounts:problemKindTosViolation")}
                          </Badge>
                        ) : null}
                        <span>
                          {operationLabel(problem.operationType, t)} · {accountProblemScopeLabel(problem, t)}
                        </span>
                      </span>
                      <div className="flex shrink-0 items-center gap-2">
                        <time className="tabular-nums">{formatTime(problem.occurredAt)}</time>
                        <CopyTextButton
                          text={presented.copyText}
                          copyLabel={t("common:copy")}
                          copiedLabel={t("common:copied")}
                          showLabel
                        />
                      </div>
                    </div>

                    <p className="whitespace-pre-wrap break-words text-sm font-medium leading-5 text-foreground">
                      {presented.headline}
                    </p>

                    {presented.guidance ? (
                      <div className="rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs leading-5 text-amber-800 dark:text-amber-200">
                        {presented.guidance}
                      </div>
                    ) : null}

                    <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 text-[11px] text-muted-foreground">
                      <code className="break-all rounded bg-muted/60 px-1.5 py-0.5 font-mono text-foreground/90">
                        {problem.errorCode}
                        {problem.bizCode != null ? ` (#${problem.bizCode})` : ""}
                      </code>
                      {presented.httpStatus != null ? (
                        <Badge
                          tone={presented.httpStatus >= 400 ? "danger" : "neutral"}
                          className="px-1.5 py-0 font-mono text-[11px]"
                        >
                          HTTP {presented.httpStatus}
                        </Badge>
                      ) : null}
                      {presented.upstreamErrorCode ? (
                        <span className="inline-flex min-w-0 items-center gap-1">
                          <span>{t("accounts:upstreamErrorCode")}:</span>
                          <code className="break-all rounded bg-muted/60 px-1.5 py-0.5 font-mono text-foreground">
                            {presented.upstreamErrorCode}
                          </code>
                        </span>
                      ) : null}
                      {problem.requestId ? (
                        <span className="inline-flex min-w-0 items-center gap-1">
                          <span>{t("accounts:requestId")}:</span>
                          <code className="break-all font-mono">{problem.requestId}</code>
                        </span>
                      ) : null}
                    </div>

                    {presented.rawMessage ? (
                      <TextBlock
                        title={t("accounts:accountCommandRawError")}
                        value={presented.rawMessage}
                        empty={t("common:none")}
                        copyLabel={t("common:copy")}
                        copiedLabel={t("common:copied")}
                        maxHeightClassName="max-h-40"
                      />
                    ) : null}

                    {presented.upstreamBody != null ? (
                      <details
                        open={currentProblems.length === 1 || presented.unclassified || presented.identityVerificationRequired || presented.tosViolation}
                        className="min-w-0 rounded-md border border-border/70 bg-muted/10"
                      >
                        <summary className="flex cursor-pointer items-center justify-between gap-2 px-3 py-2 text-xs font-semibold text-muted-foreground hover:text-foreground">
                          <span>{t("accounts:upstreamBody")}</span>
                          <CopyTextButton
                            text={presented.upstreamBody}
                            copyLabel={t("common:copy")}
                            copiedLabel={t("common:copied")}
                            showLabel
                          />
                        </summary>
                        <pre className="max-h-56 w-full min-w-0 max-w-full select-text overflow-x-hidden overflow-y-auto border-t border-border/60 bg-muted/20 p-3 whitespace-pre-wrap break-all [overflow-wrap:anywhere] font-mono text-xs leading-5 text-foreground">
                          {presented.upstreamBody || t("accounts:noUpstreamBody")}
                        </pre>
                      </details>
                    ) : null}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="flex min-h-48 flex-col items-center justify-center px-6 text-center">
              <AlertCircle className="size-7 text-muted-foreground/60" />
              <div className="mt-3 text-sm font-medium text-muted-foreground">{t("accounts:noCurrentProblems")}</div>
            </div>
          )}
        </section> : <>
        <div className="flex flex-wrap items-center gap-2 border-b border-border/70 px-5 py-3">
          <Select value={operationType} onValueChange={(value) => changeOperationType(value as PartnerLlmAccountErrorOperation | "ALL")}>
            <SelectTrigger className="w-44" aria-label={t("accounts:errorOperationFilter")}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{t("accounts:errorOperationAll")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.REQUEST}>{t("accounts:errorOperationRequest")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.PROBE}>{t("accounts:errorOperationProbe")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.PROFILE_REFRESH}>{t("accounts:errorOperationProfileRefresh")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.USAGE_REFRESH}>{t("accounts:errorOperationUsageRefresh")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.OAUTH_REFRESH}>{t("accounts:errorOperationOAuthRefresh")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.CREDENTIAL_PROVISION}>{t("accounts:errorOperationCredentialProvision")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.CONNECTION_TEST}>{t("accounts:errorOperationConnectionTest")}</SelectItem>
              <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.STATUS_REPORT}>{t("accounts:errorOperationStatusReport")}</SelectItem>
            </SelectContent>
          </Select>
          <Button
            type="button"
            size="icon"
            variant="outline"
            className="size-9"
            title={t("common:refresh")}
            aria-label={t("common:refresh")}
            disabled={loading}
            onClick={() => setReloadKey((value) => value + 1)}
          >
            <RefreshCw className={cn("size-4", loading && "animate-spin")} />
          </Button>
          <div className="ml-auto text-xs tabular-nums text-muted-foreground">
            {t("accounts:errorTotal", { count: page?.total ?? 0 })}
          </div>
        </div>

        <div className="grid min-h-0 flex-1 lg:grid-cols-[minmax(19rem,0.85fr)_minmax(0,1.15fr)]">
          <div className="flex min-h-0 flex-col border-b border-border/70 lg:border-b-0 lg:border-r">
            <div className="min-h-0 flex-1 overflow-y-auto">
              {error ? (
                <div className="p-5 text-sm text-destructive">{error}</div>
              ) : loading && !page ? (
                <div className="p-5 text-sm text-muted-foreground">{t("common:loading")}</div>
              ) : page?.items.length ? (
                <div className="divide-y divide-border/70">
                  {page.items.map((item) => (
                    <ErrorEventRow
                      key={item.id}
                      item={item}
                      selected={item.id === selected?.id}
                      t={t}
                      onSelect={() => setSelectedId(item.id)}
                    />
                  ))}
                </div>
              ) : (
                <div className="flex h-full min-h-48 flex-col items-center justify-center px-6 text-center">
                  <AlertCircle className="size-7 text-muted-foreground/60" />
                  <div className="mt-3 text-sm font-medium">{t("accounts:noErrorHistory")}</div>
                </div>
              )}
            </div>
            <div className="flex h-12 shrink-0 items-center justify-between border-t border-border/70 px-3">
              <span className="text-xs tabular-nums text-muted-foreground">
                {t("accounts:errorPage", { page: pageNo, pages: pageCount })}
              </span>
              <div className="flex gap-1">
                <Button size="icon" variant="ghost" className="size-8" disabled={pageNo <= 1 || loading} aria-label={t("common:previous")} onClick={() => setPageNo((value) => Math.max(1, value - 1))}>
                  <ChevronLeft className="size-4" />
                </Button>
                <Button size="icon" variant="ghost" className="size-8" disabled={pageNo >= pageCount || loading} aria-label={t("common:next")} onClick={() => setPageNo((value) => Math.min(pageCount, value + 1))}>
                  <ChevronRight className="size-4" />
                </Button>
              </div>
            </div>
          </div>

          <div className="min-h-0 overflow-y-auto p-5">
            {selected ? <ErrorEventDetail item={selected} t={t} /> : null}
          </div>
        </div>
        </>}
      </DialogContent>
    </Dialog>
  );
}

export function ErrorEventRow({ item, selected, t, onSelect, showAccount = false }: { item: PartnerLlmAccountErrorEvent; selected: boolean; t: Translate; onSelect: () => void; showAccount?: boolean }) {
  const unclassified = isUnclassifiedErrorEvent(item);
  const identityVerification = isIdentityVerificationErrorEvent(item);
  const tosViolation = isTosViolationErrorEvent(item);
  return (
    <button
      type="button"
      className={cn(
        "block w-full px-4 py-3 text-left transition-colors hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
        unclassified && "border-l-2 border-l-amber-500",
        selected && "bg-muted"
      )}
      onClick={onSelect}
    >
      <div className="flex min-w-0 items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-sm font-medium">{errorTitle(item, t)}</span>
        {unclassified ? (
          <Badge tone="warning" className="shrink-0 px-1.5 py-0 text-[10px]">
            {t("accounts:problemKindUnclassified")}
          </Badge>
        ) : null}
        {identityVerification ? (
          <Badge tone="danger" className="shrink-0 px-1.5 py-0 text-[10px]">
            {t("accounts:problemKindIdentityVerification")}
          </Badge>
        ) : null}
        {tosViolation ? (
          <Badge tone="danger" className="shrink-0 px-1.5 py-0 text-[10px]">
            {t("accounts:problemKindTosViolation")}
          </Badge>
        ) : null}
      </div>
      <div className="mt-1.5 flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
        <span>{operationLabel(item.operationType, t)}</span>
        {item.scopeType !== ACCOUNT_PROBLEM_SCOPE_TYPE.ACCOUNT ? (
          <>
            <span aria-hidden>·</span>
            <span className="truncate">{accountProblemScopeLabel(item, t)}</span>
          </>
        ) : null}
      </div>
      {showAccount ? (
        <div className="mt-1 truncate text-xs text-muted-foreground">
          {item.accountDisplayName || item.accountEmail || "-"}
        </div>
      ) : null}
      <div className="mt-1 text-xs tabular-nums text-muted-foreground">{formatTime(item.occurredAt)}</div>
    </button>
  );
}

export function ErrorEventDetail({ item, t, showAccount = false }: { item: PartnerLlmAccountErrorEvent; t: Translate; showAccount?: boolean }) {
  const unclassified = isUnclassifiedErrorEvent(item);
  const identityVerification = isIdentityVerificationErrorEvent(item);
  const tosViolation = isTosViolationErrorEvent(item);
  const accountAccessBlocked = isAccountAccessBlockErrorEvent(item);
  const guidance = identityVerification
    ? t("accounts:actionRecoverIdentityVerification")
    : tosViolation
      ? t("accounts:actionRecoverTosViolation")
      : accountAccessBlocked
        ? t("accounts:actionRecoverAccountAccess")
        : null;
  return (
    <div className="select-text space-y-5">
      <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border/70 pb-4">
        <div className="min-w-0 space-y-1.5">
          <div className="flex flex-wrap items-center gap-2">
            <div className="break-words text-base font-semibold">{errorTitle(item, t)}</div>
            {unclassified ? (
              <Badge tone="warning">{t("accounts:problemKindUnclassified")}</Badge>
            ) : null}
            {identityVerification ? (
              <Badge tone="danger">{t("accounts:problemKindIdentityVerification")}</Badge>
            ) : null}
            {tosViolation ? (
              <Badge tone="danger">{t("accounts:problemKindTosViolation")}</Badge>
            ) : null}
          </div>
          <div className="text-xs text-muted-foreground">{formatTime(item.occurredAt)}</div>
        </div>
      </div>

      {guidance ? (
        <div className="rounded-md border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-xs leading-5 text-amber-800 dark:text-amber-200">
          {guidance}
        </div>
      ) : null}

      <dl className="grid gap-x-5 gap-y-3 text-sm sm:grid-cols-2">
        {showAccount ? <Detail label={t("accounts:accountDisplayName")} value={item.accountDisplayName || item.accountEmail || "-"} /> : null}
        {showAccount ? <Detail label={t("accounts:accountEmail")} value={item.accountEmail || "-"} /> : null}
        <Detail label={t("accounts:errorOperation")} value={operationLabel(item.operationType, t)} />
        <Detail label={t("accounts:errorCode")} value={`${item.errorCode} (${item.bizCode ?? "-"})`} mono />
        <Detail label={t("accounts:upstreamStatus")} value={item.upstreamStatusCode ? `HTTP ${item.upstreamStatusCode}` : "-"} mono />
        <Detail label={t("accounts:upstreamErrorCode")} value={item.upstreamErrorCode || "-"} mono />
        <Detail
          label={t("accounts:errorModel")}
          value={item.model ? (
            <ModelIdCopy
              modelId={item.model}
              copyLabel={t("common:copyModelId")}
              copiedLabel={t("common:copied")}
              codeClassName="text-xs text-foreground"
            />
          ) : "-"}
          mono={!item.model}
        />
        <Detail label={t("accounts:errorScope")} value={accountProblemScopeLabel(item, t)} />
        <Detail label={t("accounts:requestId")} value={item.requestId || "-"} mono />
        <Detail label={t("accounts:errorAttempt")} value={item.attemptNo?.toString() || "-"} />
        <Detail label={t("accounts:errorDownstreamCommitted")} value={item.downstreamCommitted ? t("common:yes") : t("common:no")} />
        <Detail label={t("accounts:errorOccurrences")} value={String(item.occurrenceCount)} />
        <Detail label={t("accounts:errorFirstOccurredAt")} value={formatTime(item.firstOccurredAt)} />
        <Detail label={t("accounts:errorLastOccurredAt")} value={formatTime(item.occurredAt)} />
      </dl>

      <TextBlock
        title={t("accounts:lastFailureReason")}
        value={failureReasonLabel(item, t)}
        empty={t("common:none")}
        copyLabel={t("common:copy")}
        copiedLabel={t("common:copied")}
      />
      {item.failureReason ? (
        <TextBlock
          title={t("accounts:accountCommandRawError")}
          value={item.failureReason}
          empty={t("common:none")}
          copyLabel={t("common:copy")}
          copiedLabel={t("common:copied")}
        />
      ) : null}
      {item.upstreamBody != null ? (
        <TextBlock
          title={t("accounts:upstreamBody")}
          value={formatUpstreamBody(item.upstreamBody, item.upstreamStatusCode)}
          empty={t("accounts:noUpstreamBody")}
          copyLabel={t("common:copy")}
          copiedLabel={t("common:copied")}
        />
      ) : null}
    </div>
  );
}

function Detail({ label, value, mono = false }: { label: string; value: ReactNode; mono?: boolean }) {
  return (
    <div className="min-w-0 border-b border-border/50 pb-2">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className={cn("mt-1 break-words text-foreground", mono && "font-mono text-xs")}>{value}</dd>
    </div>
  );
}

function TextBlock({
  title,
  value,
  empty,
  copyLabel,
  copiedLabel,
  maxHeightClassName = "max-h-64"
}: {
  title: string;
  value: string | null;
  empty: string;
  copyLabel?: string;
  copiedLabel?: string;
  maxHeightClassName?: string;
}) {
  const displayValue = value ?? empty;
  return (
    <section className="min-w-0">
      <div className="mb-1.5 flex items-center justify-between gap-2">
        <h3 className="text-xs font-semibold text-muted-foreground">{title}</h3>
        {value && copyLabel && copiedLabel ? (
          <CopyTextButton text={value} copyLabel={copyLabel} copiedLabel={copiedLabel} showLabel />
        ) : null}
      </div>
      <pre className={cn(
        "w-full min-w-0 max-w-full select-text overflow-x-hidden overflow-y-auto rounded-md border border-border/70 bg-muted/20 p-3 whitespace-pre-wrap break-all [overflow-wrap:anywhere] font-mono text-xs leading-5 text-foreground",
        maxHeightClassName
      )}>
        {displayValue}
      </pre>
    </section>
  );
}

export function errorTitle(item: PartnerLlmAccountErrorEvent, t: Translate): string {
  const businessReason = tryDisplayErrorIdentity({ errorCode: item.errorCode, bizCode: item.bizCode })?.trim();
  if (businessReason) return businessReason;
  const specificReason = errorCodeReason(item);
  if (specificReason) return specificReason;
  if (isUnclassifiedErrorEvent(item)) return t("accounts:errorReasonUnclassified");
  if (isIdentityVerificationErrorEvent(item)) return t("accounts:errorReasonIdentityVerification");
  if (isTosViolationErrorEvent(item)) return t("accounts:errorReasonTosViolation");
  return cleanText(item.failureReason) ?? t("accounts:errorReasonUnknown");
}

function failureReasonLabel(item: PartnerLlmAccountErrorEvent, t: Translate): string {
  const specificReason = errorCodeReason(item);
  if (specificReason) return specificReason;
  if (isUnclassifiedErrorEvent(item)) return t("accounts:errorReasonUnclassified");
  if (isIdentityVerificationErrorEvent(item)) return t("accounts:errorReasonIdentityVerification");
  if (isTosViolationErrorEvent(item)) return t("accounts:errorReasonTosViolation");
  return displayErrorIdentity({ errorCode: null, bizCode: null });
}

function errorCodeReason(item: PartnerLlmAccountErrorEvent): string | null {
  for (const errorCode of [item.errorCode, item.upstreamErrorCode]) {
    const translated = tryDisplayErrorIdentity({ errorCode, bizCode: null })?.trim();
    if (translated) return translated;
  }
  return null;
}

export function operationLabel(value: string, t: Translate): string {
  const labels: Record<PartnerLlmAccountErrorOperation, string> = {
    [ACCOUNT_ERROR_OPERATION_TYPE.REQUEST]: t("accounts:errorOperationRequest"),
    [ACCOUNT_ERROR_OPERATION_TYPE.PROBE]: t("accounts:errorOperationProbe"),
    [ACCOUNT_ERROR_OPERATION_TYPE.PROFILE_REFRESH]: t("accounts:errorOperationProfileRefresh"),
    [ACCOUNT_ERROR_OPERATION_TYPE.USAGE_REFRESH]: t("accounts:errorOperationUsageRefresh"),
    [ACCOUNT_ERROR_OPERATION_TYPE.OAUTH_REFRESH]: t("accounts:errorOperationOAuthRefresh"),
    [ACCOUNT_ERROR_OPERATION_TYPE.CREDENTIAL_PROVISION]: t("accounts:errorOperationCredentialProvision"),
    [ACCOUNT_ERROR_OPERATION_TYPE.CONNECTION_TEST]: t("accounts:errorOperationConnectionTest"),
    [ACCOUNT_ERROR_OPERATION_TYPE.STATUS_REPORT]: t("accounts:errorOperationStatusReport")
  };
  return (labels as Record<string, string>)[value] ?? value;
}

export function formatTime(value: string): string {
  const parsed = Date.parse(value);
  return Number.isFinite(parsed)
    ? formatLocaleDateTime(parsed, { dateStyle: "medium", timeStyle: "medium" })
    : value;
}
