import { thinkingSummary } from "./thinking";
import { type ReactNode } from "react";
import {
  Calculator,
  Check,
  Columns3,
  Zap,
  Copy,
  ExternalLink,
  Eye,
  FileCheck2,
  ShieldCheck,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import type { UsageRecord } from "../../shared/api/types";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { RecordRowsSkeleton } from "./RecordRowsSkeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "../../components/ui/table";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "../../components/ui/tooltip";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "../../components/ui/dropdown-menu";
import { translatedBusinessErrorTitle } from "../../shared/api/errors";
import { UsageChargeDetails, UsageChargeFooter, UsageServiceTierMultiplierBadge, chargePopoverClassName } from "./UsageChargeDetails";
import { hasModerationDetails } from "./UsageModerationDetails";
import { UsageTokenCell } from "./UsageTokenCell";
import { UsageContextTierBadge } from "./UsageContextTierBadge";
import { usageServiceTier } from "./usage-tier";
import { DEFAULT_LOCALE, LOCALES } from "../../constants/locale";
import {
  BILLING_TRANSACTION_STATUS,
  REQUEST_MODERATION_STATUS,
  SERVICE_TIER,
  SKIPPED_REQUEST_MODERATION_STATUSES,
  UPSTREAM_TRANSPORT_FAILURE_REASON,
  UPSTREAM_TRANSPORT_KIND,
  USAGE_DETAIL_TAB,
  USAGE_ROUTE_SOURCE_TYPE,
  type UsageDetailTab,
} from "../../shared/constants/domain";
import { usageModelName, usageProviderName } from "./usage-model-display";
import {
  agentLabel,
  isDefaultReasoningEffort,
  isUnknownReasoningEffort,
  reasoningEffortLabel,
  compactUsageId,
  freeUsage,
  usageDecimal,
  usageDurationMillis,
  formatOutputRate,
  usagePercent,
  usageMoney,
  usageNumber,
  usageTime,
  usageTone,
  observedUpstreamEndpoint,
  observedUpstreamTransport,
  upstreamResponseFormatName,
} from "./usage-display";

export { USAGE_DETAIL_TAB, type UsageDetailTab };
export const USAGE_COLUMNS = [
  ["request", "requestId", false],
  ["apiKey", "apiKey", false],
  ["model", "model", false],
  ["serviceTier", "serviceTier", false],
  ["mode", "mode", false],
  ["agent", "agent", false],
  ["transport", "upstreamTransport", false],
  ["provider", "provider", false],
  ["channel", "channel", false],
  ["source", "source", false],
  ["status", "statusLabel", false],
  ["amount", "amount", true],
  ["moderation", "moderation", false],
  ["billing", "billingStatus", false],
  ["wallet", "walletTransaction", false],
  ["tokens", "tokens", false],
  ["firstTokenLatency", "firstTokenLatency", true],
  ["totalDuration", "totalDuration", true],
  ["outputRate", "outputRate", true],
  ["receipt", "receipt", false],
  ["endpoint", "endpoints", false],
  ["created", "created", false],
  ["actions", "actions", false],
] as const;
export type UsageColumn = (typeof USAGE_COLUMNS)[number][0];

export const MEMBER_EXCLUDED_COLUMNS = ["transport", "provider", "channel", "source", "amount", "moderation", "billing", "wallet", "receipt", "endpoint"];

export function UsageColumnsButton({
  managed,
  hidden,
  onChange,
}: {
  hidden: string[];
  managed: boolean;
  onChange: (value: string[]) => void;
}) {
  const { t } = useTranslation("usage");
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className="size-8"
          title={t("columns")}
          aria-label={t("columns")}
        >
          <Columns3 className="size-4" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        className="max-h-[min(32rem,70dvh)] w-56 overflow-y-auto"
      >
        <DropdownMenuLabel>{t("columns")}</DropdownMenuLabel>
        <DropdownMenuItem onSelect={() => onChange([])}>
          {t("showAllColumns")}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        {USAGE_COLUMNS.filter(([key]) => !managed || !MEMBER_EXCLUDED_COLUMNS.includes(key)).map(([key, label]) => (
          <DropdownMenuCheckboxItem
            key={key}
            checked={!hidden.includes(key)}
            disabled={key === "request" || key === "actions"}
            onSelect={(event) => event.preventDefault()}
            onCheckedChange={(checked) =>
              onChange(
                checked
                  ? hidden.filter((value) => value !== key)
                  : [...hidden, key],
              )
            }
          >
            {t(label)}
          </DropdownMenuCheckboxItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function UsageTierCell({ record }: { record: UsageRecord }) {
  const { t } = useTranslation("usage");
  const label = (value: string) => t("serviceTiers." + value.toLowerCase(), { defaultValue: value });
  const tier = usageServiceTier(record);
  const accelerated = tier === SERVICE_TIER.FAST || tier === SERVICE_TIER.ULTRAFAST;
  const billed = record.billedServiceTier?.trim() || record.chargeBreakdown?.serviceTier?.trim();
  const stages = [
    [t("tierRequested"), record.requestedServiceTier],
    [t("tierRouted"), record.routedServiceTier],
    [t("tierObserved"), record.actualServiceTier],
    [t("tierBilled"), billed],
  ] as const;
  if (!stages.some(([, value]) => value?.trim())) return <span className="text-muted-foreground">—</span>;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button type="button" variant="ghost" className={accelerated
          ? "h-6 gap-1 rounded-md bg-primary/10 px-2 text-xs font-medium"
          : "h-6 px-0 font-normal hover:bg-transparent"}>
          {accelerated && <Zap className="size-3.5 text-primary" />}
          {tier ? label(tier) : "—"}
        </Button>
      </TooltipTrigger>
      <TooltipContent side="top" className="p-3">
        <dl className="grid grid-cols-[auto_auto] items-center gap-x-5 gap-y-1.5 text-xs">
          {stages.map(([stage, value]) => (
            <div key={stage} className="contents">
              <dt>{stage}</dt>
              <dd className="text-right font-medium">{value?.trim() ? label(value.trim()) : "—"}</dd>
            </div>
          ))}
        </dl>
      </TooltipContent>
    </Tooltip>
  );
}

export function UsageTable({
  records,
  loading,
  hidden,
  keyNames,
  modelNames,
  providerNames,
  copied,
  onCopy,
  onInspect,
  portalBaseUrl,
}: {
  records: UsageRecord[];
  loading: boolean;
  hidden: string[];
  keyNames: Map<string, string>;
  modelNames: ReadonlyMap<string, string>;
  providerNames: ReadonlyMap<string, string>;
  copied: string | null;
  onCopy: (value: string) => void;
  onInspect: (record: UsageRecord, tab: UsageDetailTab) => void;
  portalBaseUrl?: string;
}) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const columns = USAGE_COLUMNS.filter(([key]) => !hidden.includes(key));
  const num = (value: number | null | undefined) => usageNumber(value, locale);
  const money = (value: number | string | null | undefined) =>
    usageMoney(value, locale);
  const label = (group: string, value: string | null | undefined) =>
    value ? t(`${group}.${value}`, { defaultValue: value }) : "-";
  const inspect = (
    record: UsageRecord,
    tab: UsageDetailTab,
    children: ReactNode,
    description: string,
    icon?: ReactNode,
  ) => (
    <Button
      variant="ghost"
      className="h-auto justify-start gap-1.5 rounded-sm p-0 text-xs font-normal hover:bg-transparent hover:text-primary"
      aria-label={description}
      onClick={() => onInspect(record, tab)}
    >
      {children}
      {icon}
    </Button>
  );
  function cell(key: UsageColumn, record: UsageRecord): ReactNode {
    switch (key) {
      case "request":
        return (
          <div className="flex w-max items-center gap-1">
            <Button
              variant="ghost"
              className="h-auto justify-start p-0 font-mono text-xs hover:bg-transparent hover:text-primary"
              title={record.requestId}
              onClick={() => onInspect(record, USAGE_DETAIL_TAB.OVERVIEW)}
            >
              <code className="whitespace-nowrap" title={record.requestId}>
                {compactUsageId(record.requestId)}
              </code>
            </Button>
            <Button
              size="icon"
              variant="ghost"
              className="size-6 shrink-0"
              aria-label={t("copyId")}
              title={t("copyId")}
              onClick={() => onCopy(record.requestId)}
            >
              {copied === record.requestId ? (
                <Check className="size-3" />
              ) : (
                <Copy className="size-3" />
              )}
            </Button>
          </div>
        );
      case "apiKey":
        return (
          <span
            title={
              record.apiKeyName ??
              (record.apiKeyId ? keyNames.get(record.apiKeyId) : undefined)
            }
          >
            {record.apiKeyName ??
              (record.apiKeyId
                ? (keyNames.get(record.apiKeyId) ?? t("apiKey"))
                : "-")}
          </span>
        );
      case "model": {
        const displayName = usageModelName(record, modelNames);
        const effort = record.reasoningEffort?.trim();
        const effortLabel = effort && !isDefaultReasoningEffort(effort) && !isUnknownReasoningEffort(effort)
          ? t("reasoningValue", { effort: reasoningEffortLabel(effort, t("reasoningDefault"), t("reasoningUnknown")) }) : null;
        const thinking = thinkingSummary(record.thinking, t);
        return (
          <div className="min-w-0">
            <div
              className="truncate whitespace-nowrap text-sm font-medium"
              title={`${displayName} · ${record.model.model}`}
            >
              {displayName}
            </div>
            {effortLabel || thinking ? (
              <div className="mt-0.5 flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
                {effortLabel ? <span>{effortLabel}</span> : null}
                {thinking ? <span>{thinking}</span> : null}
              </div>
            ) : null}
          </div>
        );
      }
      case "serviceTier":
        return <UsageTierCell record={record} />;
      case "mode":
        return (
          <Badge variant="outline">{label("modes", record.requestType)}</Badge>
        );
      case "agent":
        return agentLabel(record.clientRequestSource, t("unknownAgent"), record.clientRequestSourceVersion);
      case "transport": {
        const tr = observedUpstreamTransport(record);
        if (!tr) return t("transportUnrecorded");
        const fallback =
          tr.attempted === UPSTREAM_TRANSPORT_KIND.WEBSOCKET && tr.finalTransport === UPSTREAM_TRANSPORT_KIND.HTTP;
        return (
          <Hint
            content={
              <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
                <dt>{t("transportPolicy")}</dt>
                <dd>{label("transportPolicies", tr.policyMode)}</dd>
                <dt>{t("transportAttempted")}</dt>
                <dd>{label("transports", tr.attempted)}</dd>
                <dt>{t("transportFinal")}</dt>
                <dd>{tr.httpVersion ?? label("transports", tr.finalTransport)}</dd>
                {tr.responseContentType ? (
                  <>
                    <dt>{t("upstreamResponseFormat")}</dt>
                    <dd>{upstreamResponseFormatName(tr.responseContentType)}</dd>
                  </>
                ) : null}
                {tr.websocketFailureReason ? (
                  <>
                    <dt>{tr.websocketFailureReason === UPSTREAM_TRANSPORT_FAILURE_REASON.SESSION_ROUTE_HTTP ? t("transportReason") : t("failure")}</dt>
                    <dd className="break-words">{tr.websocketFailureReason === UPSTREAM_TRANSPORT_FAILURE_REASON.SESSION_ROUTE_HTTP ? t("sessionRouteHttp") : tr.websocketFailureReason}</dd>
                  </>
                ) : null}
              </dl>
            }
          >
            {inspect(
              record,
              USAGE_DETAIL_TAB.ROUTES,
              <Badge variant={fallback ? "outline" : "secondary"}>
                {fallback
                  ? t("transportFallback")
                  : tr.httpVersion ?? label("transports", tr.finalTransport)}
              </Badge>,
              t("transportDetails"),
            )}
          </Hint>
        );
      }
      case "provider":
        return (
          <span className="text-sm font-medium" title={record.llmProvider?.code}>{usageProviderName(record, providerNames)}</span>
        );
      case "channel":
        return (
          <div>
            <div className="font-medium">{record.channel?.name ?? "-"}</div>
            <div className="mt-0.5 text-[11px] text-muted-foreground">
              {record.plan?.name ?? record.channel?.type.name ?? "-"}
            </div>
          </div>
        );
      case "source":
        return (
          <div>
            <div>
              {record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PRIVATE_SPACE
                ? (record.routeSource.privateSpaceName ?? t("private"))
                : record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PUBLIC_MARKET
                  ? t("public")
                  : t("routePending")}
            </div>
            {record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PRIVATE_SPACE ? (
              <div className="text-[11px] text-muted-foreground">
                {t("private")}
              </div>
            ) : null}
          </div>
        );
      case "status":
        return (
          <Hint
            content={
              record.errorCode
                ? translatedBusinessErrorTitle(
                    record.bizCode,
                  )
                : label("status", record.status)
            }
          >
            {inspect(
              record,
              USAGE_DETAIL_TAB.OVERVIEW,
              <Badge variant={usageTone(record.status)}>{label("status", record.status)}</Badge>,
              t("viewDetails"),
            )}
          </Hint>
        );
      case "amount": {
        const breakdown = record.chargeBreakdown;
        const amount = money(record.totalChargedAmount ?? record.amount);
        if (!breakdown) {
          return inspect(
            record,
            USAGE_DETAIL_TAB.TOKENS,
            <span className="font-mono font-medium">{amount}</span>,
            t("tabs.tokens"),
          );
        }
        return (
          <Hint
            className={chargePopoverClassName}
            content={
              <UsageChargeDetails
                breakdown={breakdown}
                footer={<UsageChargeFooter record={record} />}
              />
            }
          >
            {inspect(
              record,
              USAGE_DETAIL_TAB.TOKENS,
              <span className="grid justify-items-end gap-1">
                <span className="inline-flex items-center gap-1.5 font-mono font-medium">
                  {amount}
                  <UsageServiceTierMultiplierBadge breakdown={breakdown} multiplierOnly />
                  <UsageContextTierBadge breakdown={breakdown} />
                </span>
                {breakdown.officialReferenceComplete !== false ? (
                  <span className="text-[11px] text-muted-foreground">
                    {t("pricing.officialPrice")}{" "}
                    {usageDecimal(breakdown.apiReferenceAmount ?? breakdown.originalTotalAmount)} · {usagePercent(breakdown.billingRatio)}
                  </span>
                ) : null}
              </span>,
              t("pricing.title"),
              <Calculator className="size-3.5 text-muted-foreground" />,
            )}
          </Hint>
        );
      }
      case "moderation": {
        const review = record.moderation;
        if (!review) return "-";
        const skipped = SKIPPED_REQUEST_MODERATION_STATUSES.includes(
          review.status,
        );
        const hasDetails = hasModerationDetails(review);
        const summary = (
          <span className="grid justify-items-start gap-1 text-left">
            <span className="flex items-center gap-2">
              <Badge
                variant={
                  review.status === REQUEST_MODERATION_STATUS.FAILED
                    ? "destructive"
                    : review.status === REQUEST_MODERATION_STATUS.REVIEWED
                      ? "success"
                      : "secondary"
                }
              >
                {skipped
                  ? t("reviewNotRequired")
                  : label("reviewStatuses", review.status)}
              </Badge>
              {!skipped ? (
                <span className="text-[11px]">
                  {label("reviewViolations", review.violationStatus)}
                </span>
              ) : null}
            </span>
            {review.upstreamBlocked ? (
              <span className="text-[11px] text-destructive">
                {t("upstreamBlocked")}
              </span>
            ) : null}
            {hasDetails ? (
              <span className="text-[11px] text-muted-foreground">
                {money(review.chargedAmount)} · {num(review.totalTokens)} tokens
              </span>
            ) : null}
          </span>
        );
        if (!hasDetails) return summary;
        return inspect(
          record,
          USAGE_DETAIL_TAB.MODERATION,
          summary,
          t("moderationDetails"),
          <ShieldCheck className="size-3.5 text-muted-foreground" aria-hidden="true" />,
        );
      }
      case "billing":
        return inspect(
          record,
          USAGE_DETAIL_TAB.TOKENS,
          <Badge
            variant={
              record.transactionStatus === BILLING_TRANSACTION_STATUS.SUCCEEDED
                ? "success"
                : record.transactionStatus === BILLING_TRANSACTION_STATUS.FAILED
                  ? "destructive"
                  : "secondary"
            }
          >
            {freeUsage(record) ? t("pricing.free") : label("billingStatuses", record.transactionStatus)}
          </Badge>,
          t("billingDetails"),
        );
      case "wallet": {
        if (!record.walletTxId) return "-";
        let href: string | undefined;
        try {
          if (portalBaseUrl) {
            const url = new URL(portalBaseUrl);
            url.pathname = `/${(LOCALES as readonly string[]).includes(locale) ? locale : DEFAULT_LOCALE}/dashboard/wallet`;
            url.search = "";
            url.searchParams.set("keyword", record.walletTxId);
            href = url.href;
          }
        } catch {
          /* Detail remains available when no portal is configured. */
        }
        return (
          <div className="flex items-center gap-1">
            {inspect(
              record,
              USAGE_DETAIL_TAB.TOKENS,
              <code className="whitespace-nowrap" title={record.walletTxId}>
                {compactUsageId(record.walletTxId)}
              </code>,
              t("walletTransaction"),
            )}
            {href ? (
              <a
                href={href}
                target="_blank"
                rel="noreferrer"
                aria-label={t("openWallet")}
                title={t("openWallet")}
                className="inline-flex size-6 items-center justify-center rounded-sm text-muted-foreground hover:text-primary"
              >
                <ExternalLink className="size-3" />
              </a>
            ) : null}
          </div>
        );
      }
      case "tokens":
        return <UsageTokenCell record={record} onInspect={() => onInspect(record, USAGE_DETAIL_TAB.TOKENS)} />;
      case "firstTokenLatency":
        return <span className="font-mono tabular-nums">{usageDurationMillis(record.firstTokenLatencyMillis)}</span>;
      case "totalDuration":
        return <span className="font-mono tabular-nums">{usageDurationMillis(record.totalDurationMillis)}</span>;
      case "outputRate":
        return <span className="font-mono tabular-nums">{formatOutputRate(record, locale)}</span>;
      case "receipt":
        return record.hasUsageReceipt || record.signedExecution != null
          ? inspect(
              record,
              USAGE_DETAIL_TAB.RECEIPT,
              <Badge variant="outline">
                <FileCheck2 className="mr-1 size-3" />
                {t("receiptAvailable")}
              </Badge>,
              t("receipt"),
            )
          : "-";
      case "endpoint":
        return (
          <div className="grid w-max gap-1 font-mono text-[11px]">
            <div>
              <span className="text-muted-foreground">{t("inbound")}: </span>
              {record.inboundEndpoint}
            </div>
            <div>
              <span className="text-muted-foreground">{t("upstream")}: </span>
              {observedUpstreamEndpoint(record) || "-"}
            </div>
          </div>
        );
      case "created":
        return (
          <div className="whitespace-nowrap text-[11px] tabular-nums">
            {usageTime(record.createdAt, locale)}
          </div>
        );
      case "actions":
        return (
          <Button
            size="sm"
            variant="outline"
            className="h-7 px-2 text-xs"
            aria-label={t("viewDetails")}
            onClick={() => onInspect(record, USAGE_DETAIL_TAB.OVERVIEW)}
          >
            <Eye className="size-3.5" />
            {t("viewDetails")}
          </Button>
        );
    }
  }
  return (
    <TooltipProvider delayDuration={150}>
      <Table
        className="usage-records-table [&_td]:whitespace-nowrap"
        containerClassName="usage-table-viewport max-h-[65dvh] overflow-auto"
        aria-label={t("title")}
      >
        <TableHeader>
          <TableRow>
            {columns.map(([key, label, numeric]) => (
              <TableHead
                key={key}
                className={`${numeric ? "text-right" : ""} ${key === "mode" ? "request-type-column" : ""} ${key === "request" ? "usage-pinned-request" : ""} ${key === "actions" ? "usage-pinned-actions" : ""}`}
              >
                {key === "firstTokenLatency" || key === "totalDuration" || key === "outputRate" ? (
                  <Hint content={t(`${key}Hint`)}>
                    <span tabIndex={0} className="rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring">{t(label)}</span>
                  </Hint>
                ) : t(label)}
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {records.length ? (
            records.map((record) => (
              <TableRow key={record.requestId}>
                {columns.map(([key, , numeric]) => (
                  <TableCell
                    key={key}
                    className={`${numeric ? "text-right" : ""} ${key === "mode" ? "request-type-column" : ""} ${key === "request" ? "usage-pinned-request" : ""} ${key === "actions" ? "usage-pinned-actions" : ""} text-xs`}
                  >
                    {cell(key, record)}
                  </TableCell>
                ))}
              </TableRow>
            ))
          ) : loading ? (
            <RecordRowsSkeleton
              columns={columns.map(([key, , numeric]) => ({ key, numeric }))}
              label={t("loading")}
            />
          ) : (
            <TableRow>
              <TableCell colSpan={columns.length}>
                <div className="flex min-h-48 flex-col items-center justify-center gap-3 text-muted-foreground">
                  <FileCheck2 className="size-7 opacity-60" />
                  <p className="text-sm">{t("empty")}</p>
                </div>
              </TableCell>
            </TableRow>
          )}
        </TableBody>
      </Table>
    </TooltipProvider>
  );
}
function Hint({
  children,
  content,
  className,
}: {
  children: ReactNode;
  content: ReactNode;
  className?: string;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className="inline-flex max-w-full cursor-help">{children}</span>
      </TooltipTrigger>
      <TooltipContent className={className ?? "max-w-[min(26rem,calc(100vw-2rem))] text-xs"}>
        {content}
      </TooltipContent>
    </Tooltip>
  );
}
