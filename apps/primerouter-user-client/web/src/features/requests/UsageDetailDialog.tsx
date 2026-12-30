import { thinkingLabel } from "./thinking";
import { Download } from "lucide-react";
import { UsageModerationReceipts } from "./UsageModerationReceipts";
import { useEffect, useRef, useState } from "react";
import {
  Check,
  Copy,
  LoaderCircle,
  RefreshCw,
  TriangleAlert,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { UsageClientInfo } from "./UsageClientInfo";
import { usageModelName, usageProviderName } from "./usage-model-display";
import { getUsageDetail } from "../../shared/api/client";
import { useActiveWindow } from "../../shared/lib/use-active-window";
import { UsageModerationDetails } from "./UsageModerationDetails";
import { UsageChargeDetails, UsageChargeFooter } from "./UsageChargeDetails";
import { UsageCopyValue as CopyValue, UsageField as Field, UsageProof as JsonSection, UsageReceiptDetails, UsageRouteDetails, UsageTokenDetails } from "./UsageDetailSections";
import type { UsageDetail, UsageRecord } from "../../shared/api/types";
import {
  BILLING_TRANSACTION_STATUS,
  MODERATION_FEE_STATUS,
  REASONING_EFFORT_ADJUSTMENT,
  RELAY_REQUEST_STATUS,
  REQUEST_MODERATION_STATUS,
  SERVICE_TIER,
  USAGE_DETAIL_TAB,
  USAGE_RECORD_SOURCE,
  USAGE_ROUTE_SOURCE_TYPE,
  type UsageDetailTab,
} from "../../shared/constants/domain";
import { clientErrorPresentation } from "../../shared/api/errors";
import { Button } from "../../components/ui/button";
import { Badge } from "../../components/ui/badge";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "../../components/ui/dialog";
import {
  agentLabel,
  isDefaultReasoningEffort,
  reasoningEffortLabel,
  LIVE_STATUSES,
  freeUsage,
  usagePercent,
  usageMoney,
  usageTime,
  usageTone,
  observedUpstreamEndpoint,
} from "./usage-display";

export function UsageDetailDialog({
  request,
  modelNames,
  providerNames,
  onClose,
  initialTab = USAGE_DETAIL_TAB.OVERVIEW,
}: {
  request: UsageRecord;
  modelNames: ReadonlyMap<string, string>;
  providerNames: ReadonlyMap<string, string>;
  onClose: () => void;
  initialTab?: UsageDetailTab;
}) {
  const { t, i18n } = useTranslation("usage");
  const active = useActiveWindow();
  const [detail, setDetail] = useState<UsageDetail | null>(null);
  const [tab, setTab] = useState<UsageDetailTab>(initialTab);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const epoch = useRef(0);
  const managed = request.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.ENTERPRISE;
  const tabs: UsageDetailTab[] = managed
    ? [USAGE_DETAIL_TAB.OVERVIEW, USAGE_DETAIL_TAB.TOKENS]
    : [
        USAGE_DETAIL_TAB.OVERVIEW,
        USAGE_DETAIL_TAB.TOKENS,
        USAGE_DETAIL_TAB.ROUTES,
        USAGE_DETAIL_TAB.MODERATION,
        USAGE_DETAIL_TAB.RECEIPT,
      ];
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
  async function load(refresh = false) {
    const current = ++epoch.current;
    setLoading(true);
    try {
      const next = await getUsageDetail(request.requestId, refresh);
      if (current === epoch.current) {
        setDetail(next);
        setError(null);
      }
    } catch (cause) {
      if (current === epoch.current)
        setError(clientErrorPresentation(cause).title);
    } finally {
      if (current === epoch.current) setLoading(false);
    }
  }
  useEffect(() => {
    setDetail(null);
    setCopied(false);
    setTab(initialTab);
    void load();
    return () => {
      epoch.current++;
    };
  }, [request.requestId]);
  useEffect(() => {
    const record = detail?.request ?? request;
    if (!active || (!detail?.platformDetailPending && !LIVE_STATUSES.has(record.status) && record.moderation?.status !== REQUEST_MODERATION_STATUS.PENDING && ![MODERATION_FEE_STATUS.PENDING, MODERATION_FEE_STATUS.AWAITING_REQUEST_OUTCOME].includes(record.moderation?.feeStatus as typeof MODERATION_FEE_STATUS.PENDING | typeof MODERATION_FEE_STATUS.AWAITING_REQUEST_OUTCOME))) return;
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [detail?.platformDetailPending, detail?.request.status, detail?.request.moderation?.feeStatus, detail?.request.moderation?.status, request.moderation?.status, request.status, request.requestId, active]);
  const record = detail?.request ?? request;
  const locale = i18n.resolvedLanguage ?? "zh";
  const receipt = detail?.usageReceipt;
  const billedTier = record.billedServiceTier?.trim() || record.chargeBreakdown?.serviceTier?.trim();
  const upstreamEchoTier = receipt?.serviceTier?.trim() || record.actualServiceTier?.trim();
  const effectiveTier = billedTier || upstreamEchoTier;
  async function copy() {
    try {
      await navigator.clipboard.writeText(request.requestId);
      setCopied(true);
    } catch {
      setError(t("copyFailed"));
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        className="flex h-[min(900px,calc(100dvh-2rem))] max-h-[calc(100dvh-2rem)] max-w-[1120px] flex-col gap-0"
        closeLabel={t("close")}
      >
        <div className="shrink-0 border-b px-5 py-4 pr-14">
          <div className="flex flex-wrap items-center gap-2">
            <DialogTitle>{t("details")}</DialogTitle>
            <Badge variant={usageTone(record.status)} className="rounded-md">
              {t("clientDeliveryStatus")}: {t(`status.${record.status}`, { defaultValue: record.status })}
            </Badge>
          </div>
          <DialogDescription className="mt-2 flex min-w-0 items-center gap-2">
            <code className="min-w-0 break-all text-xs">
              {request.requestId}
            </code>
            <Button
              size="icon"
              variant="ghost"
              className="size-7 shrink-0"
              title={t(copied ? "copied" : "copyId")}
              aria-label={t(copied ? "copied" : "copyId")}
              onClick={() => void copy()}
            >
              {copied ? (
                <Check className="size-3.5" />
              ) : (
                <Copy className="size-3.5" />
              )}
            </Button>
          </DialogDescription>
          <div className="mt-3 flex flex-wrap items-center gap-1.5">
            {record.recordSource === USAGE_RECORD_SOURCE.LOCAL ? <Badge variant="outline">{t("localRecord")}</Badge> : null}
            {record.platformStatus ? <Badge variant="secondary">{t("platformStatus")}: {t(`status.${record.platformStatus}`, { defaultValue: record.platformStatus })}</Badge> : null}
            {record.transactionStatus ? <Badge variant={record.transactionStatus === BILLING_TRANSACTION_STATUS.SUCCEEDED ? "success" : "secondary"}>{t("modelSettlementStatus")}: {t(`billingStatuses.${record.transactionStatus}`, { defaultValue: record.transactionStatus })}</Badge> : null}
            <Badge variant="outline">{agentLabel(record.clientRequestSource, t("unknownAgent"), record.clientRequestSourceVersion)}</Badge>
            {!managed && <><Badge variant="outline">{record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PRIVATE_SPACE ? record.routeSource.privateSpaceName ?? t("private") : record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PUBLIC_MARKET ? t("public") : t("routePending")}</Badge></>}
            {effectiveTier && (
              <Badge variant="secondary">
                {t("serviceTiers." + effectiveTier, { defaultValue: effectiveTier })}
              </Badge>
            )}
          </div>
        </div>
        <div className="flex shrink-0 items-center justify-between gap-2 border-b px-5">
          <nav
            role="tablist"
            aria-label={t("details")}
            className="flex min-w-0 gap-5 overflow-x-auto"
          >
            {tabs.map((value, index) => (
              <button
                key={value}
                type="button"
                role="tab"
                ref={element => { tabRefs.current[index] = element; }}
                id={`usage-tab-${value}`}
                aria-controls={`usage-panel-${value}`}
                tabIndex={tab === value ? 0 : -1}
                aria-selected={tab === value}
                className={`h-11 shrink-0 border-b-2 px-1 text-xs ${tab === value ? "border-primary font-semibold text-primary" : "border-transparent text-muted-foreground"}`}
                onClick={() => setTab(value)}
                onKeyDown={event => {
                  const next = event.key === "ArrowRight" ? (index + 1) % tabs.length : event.key === "ArrowLeft" ? (index + tabs.length - 1) % tabs.length : event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : null;
                  if (next != null) { event.preventDefault(); setTab(tabs[next]); tabRefs.current[next]?.focus(); }
                }}
              >
                {t(`tabs.${value}`)}
              </button>
            ))}
          </nav>
          <Button
            size="icon"
            variant="ghost"
            className="size-8"
            disabled={loading}
            aria-label={t("refresh")}
            onClick={() => void load(true)}
          >
            <RefreshCw
              className={`size-3.5 ${loading ? "animate-spin" : ""}`}
            />
          </Button>
        </div>
        <div
          className="min-h-0 flex-1 overflow-y-auto px-5 py-5"
          role="tabpanel"
          id={`usage-panel-${tab}`}
          aria-labelledby={`usage-tab-${tab}`}
          tabIndex={0}
        >
          {error ? (
            <div
              role="alert"
              className="mb-4 flex items-start gap-2 rounded-md border border-destructive/20 bg-destructive/5 p-3 text-xs text-destructive"
            >
              <TriangleAlert className="size-4 shrink-0" />
              {error}
            </div>
          ) : null}
          {(record.status === RELAY_REQUEST_STATUS.FAILED || record.status === RELAY_REQUEST_STATUS.CANCELLED) && record.platformStatus === RELAY_REQUEST_STATUS.COMPLETED ? <p className="mb-4 text-sm text-destructive">{t("deliveryMismatch")}</p> : null}
          {loading && !detail ? (
            <div className="grid min-h-40 place-items-center">
              <LoaderCircle className="size-5 animate-spin text-muted-foreground" />
            </div>
          ) : tab === USAGE_DETAIL_TAB.OVERVIEW ? (
            <>
              <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-2 lg:grid-cols-3">
                <Field label={t("model")}>
                  {usageModelName(record, modelNames)}
                  <div className="mt-0.5 break-all font-mono text-xs text-muted-foreground">
                    {record.model.model}
                  </div>
                </Field>
                {!managed && <><Field label={t("provider")}>{usageProviderName(record, providerNames)}</Field>
                <Field label={t("channel")}>
                  {record.channel?.name ?? "-"}
                  {record.plan?.name ? ` / ${record.plan.name}` : ""}
                </Field></>}
                <Field label={t("client")}>
                  <UsageClientInfo client={record.userClient} />
                </Field>
                <Field label={t("agent")}>
                  {agentLabel(record.clientRequestSource, t("unknownAgent"), record.clientRequestSourceVersion)}
                </Field>
                {!managed && <><Field label={t("source")}>
                  {record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PRIVATE_SPACE
                    ? (record.routeSource.privateSpaceName ?? t("private"))
                    : record.routeSource.type === USAGE_ROUTE_SOURCE_TYPE.PUBLIC_MARKET
                      ? t("public")
                      : t("routePending")}
                </Field></>}
                <Field label={t("created")}>
                  {usageTime(record.createdAt, locale)}
                </Field>
                <Field label={t("updated")}>
                  {usageTime(record.updatedAt, locale)}
                </Field>
                <Field label={t("mode")}>
                  {t(`modes.${record.requestType}`, {
                    defaultValue: record.requestType,
                  })}
                </Field>
                <Field label={t("reasoning")}>
                  {reasoningEffortLabel(record.reasoningEffort, t("reasoningDefault"), t("reasoningUnknown"))}
                  {isDefaultReasoningEffort(record.reasoningEffort) &&
                  (!record.requestedReasoningEffort || isDefaultReasoningEffort(record.requestedReasoningEffort)) ? (
                    <div className="mt-1 text-xs text-muted-foreground">
                      {t("reasoningDefaultExplanation")}
                    </div>
                  ) : null}
                  {record.requestedReasoningEffort &&
                  reasoningEffortLabel(record.requestedReasoningEffort, t("reasoningDefault"), t("reasoningUnknown")) !==
                    reasoningEffortLabel(record.reasoningEffort, t("reasoningDefault"), t("reasoningUnknown")) ? (
                    <div className="mt-1 text-xs text-muted-foreground">
                      {t("requested", {
                        value: reasoningEffortLabel(record.requestedReasoningEffort, t("reasoningDefault"), t("reasoningUnknown")),
                      })}
                    </div>
                  ) : null}
                  {record.reasoningEffortAdjustment && ([
                    REASONING_EFFORT_ADJUSTMENT.UNSUPPORTED_BY_MODEL,
                    REASONING_EFFORT_ADJUSTMENT.CROSS_PROTOCOL_MAPPING,
                    REASONING_EFFORT_ADJUSTMENT.NATIVE_PROTOCOL_MAPPING,
                    REASONING_EFFORT_ADJUSTMENT.MODEL_HAS_NO_EFFORT,
                  ] as readonly string[]).includes(record.reasoningEffortAdjustment) ? (
                    <div className="mt-1 text-xs text-muted-foreground">{t(`reasoningAdjustments.${record.reasoningEffortAdjustment}`)}</div>
                  ) : null}
                </Field>
                <Field label={t("thinking")}>{thinkingLabel(record.thinking, t)}</Field>
                <Field label={t("serviceTier")}>
                  {(() => {
                    const isCodexEchoMismatch = Boolean(
                      billedTier &&
                      (billedTier === SERVICE_TIER.FAST || billedTier === SERVICE_TIER.ULTRAFAST) &&
                      (!upstreamEchoTier || ([SERVICE_TIER.DEFAULT, SERVICE_TIER.AUTO, SERVICE_TIER.STANDARD] as readonly string[]).includes(upstreamEchoTier.toLowerCase())),
                    );
                    const showRouteSummary = Boolean(
                      (record.requestedServiceTier?.trim() || record.routedServiceTier?.trim()) &&
                      (record.requestedServiceTier !== record.routedServiceTier ||
                        (record.routedServiceTier && effectiveTier && record.routedServiceTier !== effectiveTier)),
                    );
                    return <>
                      <div>
                        {effectiveTier
                          ? t(`serviceTiers.${effectiveTier}`, { defaultValue: effectiveTier })
                          : t("serviceTierUnprovided")}
                        {record.chargeBreakdown?.serviceTierMultiplier != null && Number(record.chargeBreakdown.serviceTierMultiplier) !== 1 ? (
                          <span className="ml-1.5 text-xs font-medium text-sky-700 dark:text-sky-300">×{record.chargeBreakdown.serviceTierMultiplier}</span>
                        ) : null}
                      </div>
                      {isCodexEchoMismatch ? (
                        <div className="mt-1 text-xs text-muted-foreground">
                          {t("serviceTierCodexEchoNote", {
                            upstream: upstreamEchoTier ?? t("serviceTierUnprovided"),
                          })}
                        </div>
                      ) : null}
                      {showRouteSummary ? (
                        <div className="mt-1 text-xs text-muted-foreground">
                          {t("pricing.serviceTierRouteSummary", {
                            requested: record.requestedServiceTier ? t(`serviceTiers.${record.requestedServiceTier}`, { defaultValue: record.requestedServiceTier }) : "—",
                            routed: record.routedServiceTier ? t(`serviceTiers.${record.routedServiceTier}`, { defaultValue: record.routedServiceTier }) : "—",
                          })}
                        </div>
                      ) : null}
                    </>;
                  })()}
                </Field>
                {!managed && <><Field label={t("upstreamModel")}>
                  {record.upstreamResponseModel ?? "-"}
                </Field></>}
              </dl>
              <dl className="mt-6 grid gap-4 border-t pt-4 sm:grid-cols-2">
                <Field label={t("inbound")}>
                  <code className="break-all text-xs">
                    {record.inboundEndpoint}
                  </code>
                </Field>
                {!managed && <><Field label={t("upstream")}>
                  <code className="break-all text-xs">
                    {observedUpstreamEndpoint(record) || "-"}
                  </code>
                </Field></>}
              </dl>
              {record.errorCode ? (
                <div className="mt-6 border-t pt-4">
                  <div className="mb-2 flex items-center gap-2 text-sm font-medium text-destructive">
                    <TriangleAlert className="size-4" />
                    {t("failure")}
                  </div>
                  <code className="break-all text-xs text-muted-foreground">
                    {record.errorCode}
                  </code>
                  {record.errorReason ? (
                    <p className="mt-2 whitespace-pre-wrap break-words text-sm">
                      {record.errorReason}
                    </p>
                  ) : null}
                </div>
              ) : null}
              {!managed && <><div className="mt-6 border-t pt-5"><UsageRouteDetails detail={detail} record={record} /></div></>}
            </>
          ) : tab === USAGE_DETAIL_TAB.TOKENS ? (
            <div className="grid gap-5">
              <UsageTokenDetails source={receipt ?? record} chargeBreakdown={record.chargeBreakdown} />
              {!managed && <><section className="border-b pb-5">
                <h3 className="mb-4 text-sm font-semibold">{t("billingDetails")}</h3>
                <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-3">
                  <Field label={t("amount")}>{usageMoney(record.totalChargedAmount ?? record.amount, locale)}</Field>
                  <Field label={t("modelCharge")}>{usageMoney(record.amount, locale)}</Field>
                  <Field label={t("moderationCharged")}>{usageMoney(record.moderation?.chargedAmount, locale)}</Field>
                  <Field label={t("billingStatus")}>
                    <Badge variant={record.transactionStatus === BILLING_TRANSACTION_STATUS.SUCCEEDED ? "success" : record.transactionStatus === BILLING_TRANSACTION_STATUS.FAILED ? "destructive" : "secondary"}>
                      {freeUsage(record) ? t("pricing.free") : record.transactionStatus ? t(`billingStatuses.${record.transactionStatus}`, { defaultValue: record.transactionStatus }) : "-"}
                    </Badge>
                  </Field>
                  <Field label={t("billingRule")}>{record.chargeBreakdown ? t(`billingRules.${record.chargeBreakdown.billingRule}`, { defaultValue: record.chargeBreakdown.billingRule }) : "-"}</Field>
                  <Field label={t("billingRatio")}>{usagePercent(record.chargeBreakdown?.billingRatio)}</Field>
                </dl>
              </section>
              {record.chargeBreakdown ? <div className="overflow-hidden rounded-md border"><UsageChargeDetails breakdown={record.chargeBreakdown} footer={<UsageChargeFooter record={record} />} /></div> : <p className="text-sm text-muted-foreground">{t("noCharges")}</p>}
              <section className="border-b pb-5">
                <h3 className="mb-4 text-sm font-semibold">{t("transactions")}</h3>
                <dl className="grid gap-4 sm:grid-cols-2">
                  <Field label={t("billingTransaction")}><CopyValue value={record.transactionId} /></Field>
                  <Field label={t("walletTransaction")}><CopyValue value={record.walletTxId} /></Field>
                </dl>
              </section>
              <JsonSection title={t("billingDetails")} value={record.chargeBreakdown} /></>}
            </div>
          ) : tab === USAGE_DETAIL_TAB.ROUTES ? (
            <UsageRouteDetails detail={detail} record={record} />
          ) : tab === USAGE_DETAIL_TAB.MODERATION ? (
            <UsageModerationDetails review={record.moderation} />
          ) : (
            <div className="grid gap-5"><UsageReceiptDetails receipt={receipt} record={record} plaintextVisible={detail?.plaintextVisible} /><UsageModerationReceipts receipts={detail?.moderationReceipts ?? []} /><Button type="button" variant="outline" className="w-fit" onClick={() => {
              const bundle = { requestId: record.requestId, signedReceiptJson: receipt?.signedReceiptJson,
                historicalTeeProofs: detail?.historicalTeeProofs, localEvidence: detail?.localEvidence,
                moderationReceipts: detail?.moderationReceipts.map(item => item.signedReceiptJson) };
              const url = URL.createObjectURL(new Blob([JSON.stringify(bundle, null, 2)], { type: "application/json" }));
              const link = document.createElement("a"); link.href = url; link.download = `primerouter-evidence-${record.requestId}.json`; link.click();
              window.setTimeout(() => URL.revokeObjectURL(url), 1000);
            }}><Download className="size-4" />{t("downloadEvidence")}</Button><JsonSection title={t("historicalTeeProofs")} value={detail?.historicalTeeProofs} /><JsonSection title={t("localEvidence")} value={detail?.localEvidence} /></div>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
