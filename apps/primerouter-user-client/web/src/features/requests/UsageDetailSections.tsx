import { useState, type ReactNode } from "react";
import { Check, Copy, ShieldCheck } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { UsageChargeBreakdown, UsageDetail, UsageReceipt, UsageReceiptUpstream, UsageRecord } from "../../shared/api/types";
import { EXECUTED_OPERATION, SERVICE_TIER } from "../../shared/constants/domain";
import { ApiErrorCode } from "../../shared/constants/error-codes";
import { Button } from "../../components/ui/button";
import { Badge } from "../../components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import { cacheRate, observedUpstreamTransport, prettyValue, upstreamResponseFormatName, usageNumber, usageTime, usageTone, usageUpstreamCredits } from "./usage-display";

export function UsageField({ label, children }: { label: string; children: ReactNode }) {
  return <div className="min-w-0"><dt className="mb-1 text-xs text-muted-foreground">{label}</dt><dd className="m-0 break-words text-sm font-medium tabular-nums">{children}</dd></div>;
}
export function UsageSection({ title, children }: { title: string; children: ReactNode }) {
  return <section className="min-w-0 border-b pb-5 last:border-b-0 last:pb-0"><h3 className="mb-4 text-sm font-semibold">{title}</h3>{children}</section>;
}
export function UsageCopyValue({ value }: { value: string | null | undefined }) {
  const { t } = useTranslation("usage");
  const [state, setState] = useState("copyValue");
  if (!value) return <>-</>;
  return <div className="flex min-w-0 items-start gap-1">
    <code className="min-w-0 break-all text-xs leading-5">{value}</code>
    <Button size="icon" variant="ghost" className="size-6 shrink-0" title={t(state)} aria-label={t(state)} onClick={() => {
      void navigator.clipboard.writeText(value).then(() => setState("copied")).catch(() => setState("copyFailed"));
    }}>{state === "copied" ? <Check className="size-3" /> : <Copy className="size-3" />}</Button>
  </div>;
}
export function UsageProof({ title, value }: { title: string; value: unknown }) {
  const { t } = useTranslation("usage");
  const [state, setState] = useState("copyValue");
  const text = prettyValue(value);
  return <details className="min-w-0 border-t py-3" data-usage-proof>
    <summary className="cursor-pointer text-xs font-medium text-muted-foreground">{title}</summary>
    <div className="mt-3 flex min-w-0 items-start gap-2">
      <pre className="max-h-80 min-w-0 flex-1 overflow-auto whitespace-pre-wrap break-all rounded-md border bg-muted/20 p-3 font-mono text-xs leading-5">{text}</pre>
      <Button size="icon" variant="ghost" className="size-7 shrink-0" title={t(state)} aria-label={`${t(state)} · ${title}`} disabled={text === "-"} onClick={() => {
        void navigator.clipboard.writeText(typeof value === "string" ? value : text).then(() => setState("copied")).catch(() => setState("copyFailed"));
      }}>{state === "copied" ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}</Button>
    </div>
  </details>;
}

export function UsageTokenDetails({ source, chargeBreakdown }: { source: UsageRecord | UsageReceipt; chargeBreakdown?: UsageChargeBreakdown | null }) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const upstreamCredits = usageUpstreamCredits(
    chargeBreakdown ?? ("chargeBreakdown" in source ? source.chargeBreakdown : null),
    "usageJson" in source ? source.usageJson : null,
  );
  const metrics = [
    ["inputTokens", "input"], ["outputTokens", "output"], ["totalTokens", "total"],
    ["inputTextTokens", "tokenMetrics.inputText"], ["inputImageTokens", "tokenMetrics.inputImage"],
    ["outputTextTokens", "tokenMetrics.outputText"], ["outputImageTokens", "tokenMetrics.outputImage"],
    ["cacheReadTokens", "cacheRead"], ["cacheReadTextTokens", "tokenMetrics.cacheReadText"], ["cacheReadImageTokens", "tokenMetrics.cacheReadImage"],
    ["cacheCreationTokens", "cacheWrite"], ["cacheCreation5mTokens", "cacheWrite5m"], ["cacheCreation1hTokens", "cacheWrite1h"],
    ["reasoningTokens", "reasoningTokens"], ["imageCount", "imageCount"],
  ] as const;
  const images = [
    ["imageGenerationInputTokens", "input"], ["imageGenerationInputTextTokens", "tokenMetrics.inputText"], ["imageGenerationInputImageTokens", "tokenMetrics.inputImage"],
    ["imageGenerationOutputTokens", "output"], ["imageGenerationOutputTextTokens", "tokenMetrics.outputText"], ["imageGenerationOutputImageTokens", "tokenMetrics.outputImage"],
    ["imageGenerationTotalTokens", "total"],
  ] as const;
  return <div className="grid gap-5" data-token-details>
    <UsageSection title={t("tokenDetails")}>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3 lg:grid-cols-4">
        {upstreamCredits != null ? <UsageField label={t("lineTypes.UPSTREAM_CREDITS")}><span className="font-mono">{t("pricing.creditUnit", { count: upstreamCredits })}</span></UsageField> : null}
        {metrics.map(([key, label], index) => {
          const value = key === "cacheReadTokens" ? source.cacheReadTokens : source[key];
          return index < 3 || value != null ? <UsageField key={key} label={t(label)}><span className="font-mono">{usageNumber(value, locale)}</span></UsageField> : null;
        })}
        <UsageField label={t("cacheHitRate")}><span className="font-mono" title={t("cacheFormula")}>{cacheRate(source)}</span></UsageField>
      </dl>
    </UsageSection>
    {images.some(([key]) => source[key] != null && (source[key] ?? 0) > 0) ? <UsageSection title={t("imageGenerationTokens")}>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3 lg:grid-cols-4">
        {images.map(([key, label]) => source[key] != null ? <UsageField key={key} label={t(label)}><span className="font-mono">{usageNumber(source[key], locale)}</span></UsageField> : null)}
      </dl>
    </UsageSection> : null}
  </div>;
}

export function UsageRouteDetails({ detail, record }: { detail: UsageDetail | null; record: UsageRecord }) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const label = (group: string, value: string | null | undefined) => value ? t(`${group}.${value}`, { defaultValue: value }) : "-";
  const attempts = detail?.routeAttempts ?? [];
  const latencies = detail?.latencies ?? [];
  const transport = observedUpstreamTransport(record);
  return <div className="grid gap-5">
    <UsageSection title={t("routeDetails")}>
      <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-2 lg:grid-cols-3">
        <UsageField label={t("channel")}>{record.channel?.name ?? "-"}{record.plan?.name ? ` / ${record.plan.name}` : ""}</UsageField>
        <UsageField label={t("routeMode")}>{label("routeModes", detail?.routeSelectionMode)}</UsageField>
        <UsageField label={t("routeReason")}>{label("routeReasons", detail?.routeSelectionReason)}</UsageField>
        {transport ? <>
          <UsageField label={t("transportPolicy")}>{label("transportPolicies", transport.policyMode)}</UsageField>
          <UsageField label={t("transportAttempted")}>{label("transports", transport.attempted)}</UsageField>
          <UsageField label={t("transportFinal")}>{transport.httpVersion ?? label("transports", transport.finalTransport)}</UsageField>
          {transport.responseContentType ? <UsageField label={t("upstreamResponseFormat")}>{upstreamResponseFormatName(transport.responseContentType)}</UsageField> : null}
          {transport.websocketFailureReason ? <UsageField label={t("failure")}>{transport.websocketFailureReason}</UsageField> : null}
        </> : null}
      </dl>
    </UsageSection>
    <UsageSection title={t("attempts")}>
      {attempts.length ? <>
        <Table className="min-w-[750px] text-xs">
          <TableHeader><TableRow><TableHead>{t("attempts")}</TableHead><TableHead>{t("statusLabel")}</TableHead><TableHead>{t("routeEvidence.platformError")}</TableHead><TableHead>{t("routeEvidence.upstreamError")}</TableHead><TableHead>{t("routeEvidence.transmission")}</TableHead><TableHead>{t("created")}</TableHead></TableRow></TableHeader>
          <TableBody>{attempts.map(attempt => {
            const preUpstream = ([
              ApiErrorCode.ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUEST_JSON_INVALID,
              ApiErrorCode.ATTESTED_WORKER_PROTOCOL_SCHEMA_REQUIRED_FIELD_MISSING,
            ] as readonly string[]).includes(attempt.errorCode ?? "");
            const transmission = preUpstream ? t("routeEvidence.notRequested") : attempt.upstreamStatusCode ? `HTTP ${attempt.upstreamStatusCode}` : t(attempt.upstreamErrorCode || attempt.upstreamBody != null ? "routeEvidence.recorded" : "routeEvidence.notRecorded");
            return <TableRow key={attempt.routeAttemptId}>
              <TableCell><div className="font-medium">#{attempt.attemptNo}</div><div className="mt-1 font-mono text-muted-foreground">{attempt.endpointType}</div></TableCell>
              <TableCell><Badge variant={usageTone(attempt.status)}>{label("status", attempt.status)}</Badge></TableCell>
              <TableCell className="max-w-64 whitespace-normal break-all font-mono">{attempt.errorCode ?? "-"}</TableCell>
              <TableCell className="max-w-48 whitespace-normal break-all font-mono">{attempt.upstreamErrorCode ?? "-"}</TableCell>
              <TableCell>{transmission}</TableCell><TableCell>{usageTime(attempt.startedTime, locale)}</TableCell>
            </TableRow>;
          })}</TableBody>
        </Table>
        {attempts.map(attempt => <details key={`${attempt.routeAttemptId}-evidence`} className="mt-3 min-w-0 border-t pt-3" open={Boolean(attempt.errorCode)}>
          <summary className="cursor-pointer text-xs font-medium">{t("routeEvidence.attempt", { attempt: attempt.attemptNo })}</summary>
          <dl className="my-4 grid gap-x-8 gap-y-3 sm:grid-cols-2">
            <UsageField label={t("routeEvidence.account")}><UsageCopyValue value={attempt.partnerLlmAccountKey} /></UsageField>
            <UsageField label={t("updated")}>{usageTime(attempt.finishedTime, locale)}</UsageField>
            <UsageField label={t("routeEvidence.committed")}>{t(attempt.downstreamCommitted ? "yes" : "no")}</UsageField>
          </dl>
          {attempt.errorReason ? <p className="mb-3 whitespace-pre-wrap break-words text-xs leading-5">{attempt.errorReason}</p> : null}
          {attempt.diagnostic ? <UsageProof title={t("routeEvidence.diagnostic")} value={attempt.diagnostic} /> : null}
          {attempt.upstreamBody != null ? <UsageProof title={t("routeEvidence.upstreamBody")} value={attempt.upstreamBody} /> : null}
        </details>)}
      </> : <p className="text-sm text-muted-foreground">{t("noAttempts")}</p>}
    </UsageSection>
    <UsageSection title={t("latencies")}>
      {latencies.length ? latencies.map((latency, index) => {
        const valid = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);
        const first = [latency.relayFirstContentAfterBodyEndMillis, latency.relayFirstContentLatencyMillis, latency.attestedWorkerFirstEmitChunkLatencyMillis, latency.attestedWorkerUpstreamFirstChunkLatencyMillis].find(valid);
        const elapsed = valid(latency.relayAttemptFinishedTime) && valid(latency.relaySessionStartTime) ? Math.max(0, latency.relayAttemptFinishedTime - latency.relaySessionStartTime) : null;
        const total = valid(latency.attestedWorkerAttemptTotalLatencyMillis) ? latency.attestedWorkerAttemptTotalLatencyMillis : elapsed;
        return <div key={latency.routeAttemptId ?? index} className="border-b py-3 first:pt-0 last:border-b-0">
          <h4 className="mb-3 text-xs font-medium">{t("routeEvidence.attempt", { attempt: latency.attemptNo ?? index + 1 })}</h4>
          <dl className="grid grid-cols-2 gap-4">
            <UsageField label={t("latencySummary.firstResponse")}>{first == null ? "-" : `${usageNumber(first, locale)} ms`}</UsageField>
            <UsageField label={t("latencySummary.total")}>{total == null ? "-" : `${usageNumber(total, locale)} ms`}</UsageField>
          </dl>
          <details className="mt-3"><summary className="cursor-pointer text-xs text-muted-foreground">{t("latencySummary.stages")}</summary>
            <dl className="mt-3 grid grid-cols-2 gap-x-6 gap-y-3 sm:grid-cols-3">
              {Object.entries(latency).filter(([key, value]) => (key.endsWith("LatencyMillis") || key === "relayFirstContentAfterBodyEndMillis") && valid(value)).map(([key, value]) => <UsageField key={key} label={label("latencyStages", key)}>{usageNumber(value as number, locale)} ms</UsageField>)}
            </dl>
          </details>
        </div>;
      }) : <p className="text-sm text-muted-foreground">{t("latencySummary.empty")}</p>}
      <UsageProof title={t("rawLatencies")} value={latencies} />
    </UsageSection>
  </div>;
}

export function UsageReceiptDetails({ receipt, record, plaintextVisible }: { receipt: UsageReceipt | null | undefined; record: UsageRecord; plaintextVisible?: boolean }) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const label = (group: string, value: string | null | undefined) => value ? t(`${group}.${value}`, { defaultValue: value }) : "-";
  if (!receipt) return <div className="flex min-h-48 flex-col items-center justify-center gap-3 text-sm text-muted-foreground"><ShieldCheck className="size-7" />{t("noReceipt")}</div>;
  let outbound: UsageReceiptUpstream | undefined;
  let operation: string | undefined;
  let observed: { speed?: string; serviceTier?: string } | undefined;
  let cpaBinarySha256: string | undefined;
  try {
    const signed = JSON.parse(receipt.signedReceiptJson ?? "null");
    outbound = signed?.payload?.upstream;
    operation = signed?.payload?.executedOperation;
    observed = signed?.payload?.observed;
    cpaBinarySha256 = signed?.payload?.cpaBinarySha256;
  } catch { /* Old receipts may have no outbound evidence. */ }
  const billedTier = record.billedServiceTier?.trim() || record.chargeBreakdown?.serviceTier?.trim() || null;
  const claude = operation === EXECUTED_OPERATION.CLAUDE_MESSAGES;
  const upstreamEchoTier = (claude ? observed?.speed : receipt.serviceTier ?? record.actualServiceTier)?.trim() || null;
  const isCodexEchoMismatch = Boolean(
    !claude && billedTier &&
    (billedTier === SERVICE_TIER.FAST || billedTier === SERVICE_TIER.ULTRAFAST) &&
    (!upstreamEchoTier || ([SERVICE_TIER.DEFAULT, SERVICE_TIER.AUTO, SERVICE_TIER.STANDARD] as readonly string[]).includes(upstreamEchoTier.toLowerCase())),
  );
  return <div className="grid gap-5" data-receipt-details>
    <UsageSection title={t("localReceipt")}>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Badge variant={plaintextVisible ? "destructive" : "success"}>{t(plaintextVisible ? "receiptDetails.plaintextVisible" : "receiptDetails.plaintextHidden")}</Badge>
        {receipt.verifiedTier ? <Badge variant="outline">{t("receiptDetails.verifiedTier")}: {receipt.verifiedTier}</Badge> : null}
      </div>
      {isCodexEchoMismatch ? (
        <p className="mb-4 rounded-md border border-border/70 bg-muted/40 px-3 py-2 text-xs text-muted-foreground">
          {t("serviceTierCodexEchoNote", { upstream: upstreamEchoTier ?? t("serviceTierUnprovided") })}
        </p>
      ) : null}
      <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-2 lg:grid-cols-3">
        <UsageField label={t("receivedAt")}>{usageTime(receipt.receivedAt, locale)}</UsageField>
        <UsageField label={t("usageFormat")}>{receipt.usageFormat || "-"}</UsageField>
        <UsageField label={t(claude ? "sentCapacity" : "sentServiceTier")}>{outbound?.sentServiceTier?.trim() ? label("serviceTiers", outbound.sentServiceTier) : "-"}</UsageField>
        {claude ? <>
          <UsageField label={t("actualCapacity")}>{observed?.serviceTier || t("serviceTierUnprovided")}</UsageField>
          <UsageField label={t("sentSpeed")}>{label("serviceTiers", outbound?.sentSpeed)}</UsageField>
        </> : null}
        <UsageField label={t(claude ? "actualSpeed" : "upstreamServiceTier")}>{upstreamEchoTier ? label("serviceTiers", upstreamEchoTier) : t("serviceTierUnprovided")}</UsageField>
        <UsageField label={t("clientOs")}>{label("platforms", receipt.clientOperatingSystem ?? record.clientOperatingSystem)}</UsageField>
        <UsageField label={t("workerOs")}>{label("platforms", record.workerFingerprintPlatform)}</UsageField>
        <UsageField label={t("cwd")}>{label("cwdStatuses", record.cwdExtractionStatus)}</UsageField>
        <UsageField label={t("pathMapping")}>{label("mappingStatuses", receipt.pathMappingStatus)}</UsageField>
        <UsageField label={t("upstreamModel")}>{receipt.upstreamResponseModel ?? record.upstreamResponseModel ?? "-"}</UsageField>
        <UsageField label={t("outboundUrl")}><UsageCopyValue value={outbound?.url} /></UsageField>
        <UsageField label={t("allowedOutboundDomains")}>
          {outbound?.allowedDomains?.length ? (
            <div className="flex flex-wrap gap-1.5 pt-0.5">
              {outbound.allowedDomains.map((domain) => (
                <Badge key={domain} variant="outline" className="font-mono text-[11px] font-normal">
                  {domain}
                </Badge>
              ))}
            </div>
          ) : "-"}
        </UsageField>
        <UsageField label={t("sentModel")}>{outbound?.sentModel ?? "-"}</UsageField>
        <UsageField label={t("outboundResult")}>{outbound ? outbound.responseReceived ? `HTTP ${outbound.status ?? "-"}` : t("outboundNoResponse") : "-"}</UsageField>
        <UsageField label={t("executionProtocol")}>{operation ?? "-"}</UsageField>
        <UsageField label={t("executionConfigHash")}><UsageCopyValue value={outbound?.executionConfigSha256} /></UsageField>
        {cpaBinarySha256 ? <UsageField label={t("cpaBinarySha256")}><UsageCopyValue value={cpaBinarySha256} /></UsageField> : null}
      </dl>
    </UsageSection>
    <UsageTokenDetails source={receipt} chargeBreakdown={record.chargeBreakdown} />
    <UsageSection title={t("receiptDetails.verification")}>
      <UsageProof title={t("signedReceipt")} value={receipt.signedReceiptJson} />
      <UsageProof title={t("rawUsage")} value={receipt.rawUsageJson} />
      <UsageProof title={t("normalizedUsage")} value={receipt.usageJson} />
      <UsageProof title={t("receiptDetails.publicKey")} value={receipt.usageSigningPublicKeyB64} />
      <UsageProof title={t("receiptDetails.signature")} value={receipt.signatureB64} />
      <UsageProof title={t("receiptDetails.hash")} value={receipt.signedReceiptSha256} />
    </UsageSection>
  </div>;
}
