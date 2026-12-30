import { useEffect, useMemo, useState } from "react";
import { AlertCircle, ChevronLeft, ChevronRight, Eye, RefreshCw, TriangleAlert } from "lucide-react";
import {
  partnerLlmAccountErrorHistory,
  type PartnerLlmAccountErrorEvent,
  type PartnerLlmAccountErrorEventPage,
  type PartnerLlmAccountErrorOperation,
  type PartnerLlmAccountLifecycleView
} from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "../../components/ui/dialog";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "../../components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import { ACCOUNT_ERROR_OPERATION_TYPE } from "../../constants/domain";
import type { Translate } from "../../domain/llm-provider";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { cn } from "../../lib/utils";
import {
  isIdentityVerificationErrorEvent,
  isTosViolationErrorEvent,
  isUnclassifiedErrorEvent
} from "./account-error-presentation";
import {
  ErrorEventDetail,
  errorTitle,
  formatTime,
  operationLabel
} from "./account-error-history-dialog";

const PAGE_SIZE = 20;

export function AccountErrorHistoryView({
  enterpriseMode = false,
  accounts,
  t
}: {
  enterpriseMode?: boolean;
  accounts: PartnerLlmAccountLifecycleView[];
  t: Translate;
}) {
  const [pageNo, setPageNo] = useState(1);
  const [accountId, setAccountId] = useState("ALL");
  const [operationType, setOperationType] = useState<PartnerLlmAccountErrorOperation | "ALL">("ALL");
  const [page, setPage] = useState<PartnerLlmAccountErrorEventPage | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);

  const accountOptions = useMemo(() => accounts.flatMap((account) => {
    const id = account.remote?.credentialRegistrationId;
    return id ? [{ id, label: account.displayName }] : [];
  }), [accounts]);
  const effectiveAccountId = accountId === "ALL" ? (enterpriseMode ? accountOptions[0]?.id : undefined) : accountId;

  if (accountId !== "ALL" && !accountOptions.some((option) => option.id === accountId)) {
    setAccountId("ALL");
    setPageNo(1);
    setPage(null);
    setSelectedId(null);
  }

  function changeAccountId(next: string) {
    setAccountId(next);
    setPageNo(1);
    setPage(null);
    setSelectedId(null);
  }

  function changeOperationType(next: PartnerLlmAccountErrorOperation | "ALL") {
    setOperationType(next);
    setPageNo(1);
    setPage(null);
    setSelectedId(null);
  }

  useEffect(() => {
    if (enterpriseMode && !effectiveAccountId) {
      setPage(null);
      setLoading(false);
      return;
    }
    let active = true;
    setLoading(true);
    setError(null);
    partnerLlmAccountErrorHistory({
      pageNo,
      pageSize: PAGE_SIZE,
      accountId: effectiveAccountId,
      operationType: operationType === "ALL" ? undefined : operationType
    })
      .then((nextPage) => {
        if (!active) return;
        setPage(nextPage);
        setSelectedId((current) => {
          if (current && nextPage.items.some((item) => item.id === current)) return current;
          return null;
        });
      })
      .catch((reason) => active && setError(displayApiErrorMessage(reason)))
      .finally(() => active && setLoading(false));
    return () => {
      active = false;
    };
  }, [effectiveAccountId, enterpriseMode, operationType, pageNo, reloadKey]);

  const selected = useMemo(() => page?.items.find((item) => item.id === selectedId) ?? null, [page, selectedId]);
  const pageCount = Math.max(1, Math.ceil((page?.total ?? 0) / PAGE_SIZE));

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-md border border-border/70 bg-card shadow-sm">
      <div className="partner-list-controls flex shrink-0 flex-wrap items-center gap-2 border-b border-border/70 px-4 py-3">
        <Select value={effectiveAccountId ?? (enterpriseMode ? "" : "ALL")} onValueChange={changeAccountId}>
          <SelectTrigger className="w-full sm:w-56" aria-label={t("accounts:errorAccountFilter")}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {!enterpriseMode ? <SelectItem value="ALL">{t("accounts:errorAccountAll")}</SelectItem> : null}
            {accountOptions.map((account) => (
              <SelectItem key={account.id} value={account.id}>{account.label}</SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select value={operationType} onValueChange={(value) => changeOperationType(value as PartnerLlmAccountErrorOperation | "ALL")}>
          <SelectTrigger className="w-[calc(50%-0.25rem)] sm:w-44" aria-label={t("accounts:errorOperationFilter")}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="ALL">{t("accounts:errorOperationAll")}</SelectItem>
            <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.REQUEST}>{t("accounts:errorOperationRequest")}</SelectItem>
            <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.PROBE}>{t("accounts:errorOperationProbe")}</SelectItem>
            <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.PROFILE_REFRESH}>{t("accounts:errorOperationProfileRefresh")}</SelectItem>
            <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.USAGE_REFRESH}>{t("accounts:errorOperationUsageRefresh")}</SelectItem>
            {!enterpriseMode ? <SelectItem value={ACCOUNT_ERROR_OPERATION_TYPE.OAUTH_REFRESH}>{t("accounts:errorOperationOAuthRefresh")}</SelectItem> : null}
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

      <div className="dashboard-table-scroll">
        {error ? (
          <div className="p-5 text-sm text-destructive">{error}</div>
        ) : loading && !page ? (
          <div className="p-5 text-sm text-muted-foreground">{t("common:loading")}</div>
        ) : page?.items.length ? (
          <Table className="dashboard-data-table">
            <TableHeader>
              <TableRow>
                <TableHead>{t("accounts:accountDisplayName")}</TableHead>
                <TableHead>{t("accounts:errorColumn")}</TableHead>
                <TableHead>{t("accounts:errorOccurrences")}</TableHead>
                <TableHead>{t("accounts:errorOperation")}</TableHead>
                <TableHead>{t("accounts:errorModel")}</TableHead>
                <TableHead>{t("accounts:errorFirstOccurredAt")}</TableHead>
                <TableHead>{t("accounts:errorLastOccurredAt")}</TableHead>
                <TableHead className="dashboard-actions-head">{t("common:actions")}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {page.items.map((item) => (
                <ErrorHistoryTableRow key={item.id} item={item} t={t} onOpen={() => setSelectedId(item.id)} />
              ))}
            </TableBody>
          </Table>
        ) : (
          <div className="flex min-h-64 flex-col items-center justify-center px-6 text-center">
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
      <ErrorHistoryDetailDialog item={selected} t={t} onClose={() => setSelectedId(null)} />
    </section>
  );
}

function ErrorHistoryTableRow({ item, t, onOpen }: { item: PartnerLlmAccountErrorEvent; t: Translate; onOpen: () => void }) {
  const unclassified = isUnclassifiedErrorEvent(item);
  const identityVerification = isIdentityVerificationErrorEvent(item);
  const tosViolation = isTosViolationErrorEvent(item);
  return (
    <TableRow className="cursor-pointer" tabIndex={0} onClick={onOpen} onKeyDown={(event) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        onOpen();
      }
    }}>
      <TableCell>
        <div className="max-w-64 truncate font-medium" title={item.accountDisplayName || item.accountEmail || "-"}>{item.accountDisplayName || item.accountEmail || "-"}</div>
        <div className="mt-0.5 max-w-64 truncate text-xs text-muted-foreground" title={item.accountEmail || "-"}>{item.accountEmail || "-"}</div>
      </TableCell>
      <TableCell>
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="whitespace-nowrap font-medium">{errorTitle(item, t)}</span>
          {unclassified ? (
            <Badge tone="warning" className="px-1.5 py-0 text-[10px]">
              {t("accounts:problemKindUnclassified")}
            </Badge>
          ) : null}
          {identityVerification ? (
            <Badge tone="danger" className="px-1.5 py-0 text-[10px]">
              {t("accounts:problemKindIdentityVerification")}
            </Badge>
          ) : null}
          {tosViolation ? (
            <Badge tone="danger" className="px-1.5 py-0 text-[10px]">
              {t("accounts:problemKindTosViolation")}
            </Badge>
          ) : null}
        </div>
        {item.upstreamStatusCode ? (
          <div className="mt-0.5 max-w-72 truncate font-mono text-xs text-muted-foreground">
            HTTP {item.upstreamStatusCode}
          </div>
        ) : null}
      </TableCell>
      <TableCell className="whitespace-nowrap tabular-nums">{item.occurrenceCount}</TableCell>
      <TableCell><Badge className="max-w-full overflow-hidden text-ellipsis" tone="neutral" title={operationLabel(item.operationType, t)}>{operationLabel(item.operationType, t)}</Badge></TableCell>
      <TableCell className="font-mono text-xs" title={item.model || "-"}>
        {item.model ? (
          <ModelIdCopy
            modelId={item.model}
            copyLabel={t("common:copyModelId")}
            copiedLabel={t("common:copied")}
            className="max-w-56"
            codeClassName="text-xs text-foreground"
          />
        ) : (
          <span className="block max-w-56 truncate">-</span>
        )}
      </TableCell>
      <TableCell className="whitespace-nowrap text-xs tabular-nums text-muted-foreground">{formatTime(item.firstOccurredAt)}</TableCell>
      <TableCell className="whitespace-nowrap text-xs tabular-nums text-muted-foreground">{formatTime(item.occurredAt)}</TableCell>
      <TableCell className="dashboard-actions-cell">
        <Button type="button" size="icon" variant="ghost" className="size-8" title={t("common:details")} aria-label={t("common:details")} onClick={(event) => { event.stopPropagation(); onOpen(); }}>
          <Eye className="size-4" />
        </Button>
      </TableCell>
    </TableRow>
  );
}

function ErrorHistoryDetailDialog({ item, t, onClose }: { item: PartnerLlmAccountErrorEvent | null; t: Translate; onClose: () => void }) {
  if (!item) return null;
  const unclassified = isUnclassifiedErrorEvent(item);
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="flex h-[min(46rem,calc(100vh-2rem))] max-w-4xl flex-col p-0" closeLabel={t("common:close")}>
        <div className="flex min-h-16 items-center gap-3 border-b border-border/70 px-5 py-4 pr-14">
          <div className={cn(
            "flex size-9 shrink-0 items-center justify-center rounded-md",
            unclassified
              ? "bg-amber-500/15 text-amber-700 dark:text-amber-400"
              : "bg-destructive/10 text-destructive"
          )}>
            {unclassified ? <TriangleAlert className="size-4.5" /> : <AlertCircle className="size-4.5" />}
          </div>
          <div className="min-w-0">
            <DialogTitle className="truncate text-sm">{errorTitle(item, t)}</DialogTitle>
            <div className="mt-1 truncate text-xs text-muted-foreground">{item.accountDisplayName || item.accountEmail || "-"}</div>
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-5"><ErrorEventDetail item={item} showAccount t={t} /></div>
      </DialogContent>
    </Dialog>
  );
}
