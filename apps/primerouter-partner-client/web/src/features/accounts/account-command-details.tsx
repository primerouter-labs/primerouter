import { OperationFailureHistory } from "../operations/operation-failure-history";
import type { FailureRecord, OperationContext } from "../../i18n/generated/resolve-error";
import { AlertCircle, Eye } from "lucide-react";
import { useEffect, useState } from "react";
import { credentialProvisionEvidence, type AccountCommandView, type CredentialProvisionEvidence } from "../../api";
import { OPERATION_CONTEXT_NAME } from "../../constants/domain";
import { displayApiErrorMessage, tryFailureMessage } from "../../domain/partner-web-errors";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { CopyTextButton } from "../../components/ui/copy-text-button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from "../../components/ui/dialog";
import type { Translate } from "../../domain/llm-provider";
import { failureMessage } from "../../i18n/generated/resolve-error";
import i18n from "../../i18n";
import { cleanText, isSameText } from "./account-error-presentation";
import { formatTime } from "./account-error-history-dialog";
import { formatUpstreamBody } from "./format-upstream-body";

function formatCommandContext(context: OperationContext): string {
  const primary = [context.operation, context.phase].filter(Boolean).join(" / ");
  const ids = [context.requestId, context.attemptId].filter(Boolean).join(" · ");
  return [primary, ids].filter(Boolean).join(" · ");
}

function formatMaybeJsonMessage(value: string): string {
  const trimmed = value.trim();
  if ((trimmed.startsWith("{") && trimmed.endsWith("}")) || (trimmed.startsWith("[") && trimmed.endsWith("]"))) {
    return formatUpstreamBody(trimmed);
  }
  return trimmed;
}

function resolveCommandStepHeadline(record: FailureRecord): string {
  return tryFailureMessage(record) ?? cleanText(record.identity.message) ?? failureMessage(i18n.resolvedLanguage, record);
}

export function AccountCommandDetails({ command, label, t }: { command: AccountCommandView; label: string; t: Translate }) {
  const latestFailure = command.operationHistory.attempts.slice().reverse().find(attempt => attempt.failure)?.failure;
  const records = (failure: FailureRecord): FailureRecord[] => [failure, ...(failure.causes ?? []).flatMap(records)];
  const failures = latestFailure ? records(latestFailure).map((failure, index) => ({
    title: t(index === 0 ? "accounts:accountCommandLocalError" : "accounts:accountCommandRemoteError"),
    record: failure, ...failure.identity
  })) : [];
  const cause = failures[failures.length - 1];
  const provisionId = failures.flatMap(({ record }) => record.contexts ?? [])
    .find(context => context.operation === OPERATION_CONTEXT_NAME.CREDENTIAL_PROVISION && context.requestId)?.requestId;

  const causeHeadline = cause ? resolveCommandStepHeadline(cause.record) : null;
  const causeRawMessage = cleanText(cause?.message);
  const allContexts = [...new Map(
    failures
      .flatMap(({ record }) => record.contexts ?? [])
      .map((context) => [formatCommandContext(context), context] as const)
      .filter(([key]) => Boolean(key))
  ).values()];
  const causeParamEntries = Object.entries(cause?.record.params ?? {})
    .filter(([, value]) => value != null && String(value).trim().length > 0);
  const distinctRawMessages = [...new Set(
    [causeRawMessage, ...failures.map((step) => cleanText(step.message))]
      .filter((value): value is string => Boolean(value))
  )];
  const showRawErrorSection = Boolean(
    cause && (
      !provisionId
      || (causeRawMessage && !isSameText(causeRawMessage, causeHeadline))
      || Boolean(cause.protocolCode)
      || causeParamEntries.length > 0
      || allContexts.some((context) => context.operation !== OPERATION_CONTEXT_NAME.CREDENTIAL_PROVISION)
    )
  );
  const rawErrorCopyText = cause ? [
    causeHeadline,
    [
      cause.errorCode ? `${cause.errorCode}${cause.bizCode != null ? ` (#${cause.bizCode})` : ""}` : null,
      cause.httpCode ? `HTTP ${cause.httpCode}` : null,
      cause.protocolCode ? `${t("accounts:remoteErrorCode")}: ${cause.protocolCode}` : null
    ].filter(Boolean).join(" · "),
    allContexts.length
      ? `${t("accounts:commandOperationContext")}: ${allContexts.map(formatCommandContext).join("; ")}`
      : null,
    causeParamEntries.length
      ? causeParamEntries.map(([key, value]) => `${key}=${String(value)}`).join(", ")
      : null,
    distinctRawMessages.length
      ? `${t("accounts:accountCommandRawError")}:\n${distinctRawMessages.map(formatMaybeJsonMessage).join("\n\n")}`
      : null
  ].filter(Boolean).join("\n\n") : "";

  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button variant="ghost" size="icon" className="size-7 shrink-0" title={t("common:details")} aria-label={t("common:details")}>
          <Eye className="size-4" />
        </Button>
      </DialogTrigger>
      <DialogContent className="flex max-h-[min(48rem,calc(100dvh-3rem))] max-w-2xl flex-col gap-0 overflow-hidden p-0" closeLabel={t("common:close")}>
        <DialogHeader className="shrink-0 border-b px-6 py-5 pr-16">
          <DialogTitle>{t("accounts:accountCommandDetails")}</DialogTitle>
          <DialogDescription className="flex items-center gap-2 pt-1">
            {failures.length ? <AlertCircle className="size-4 shrink-0 text-destructive" aria-hidden="true" /> : null}
            <span className="min-w-0 break-words">{label}</span>
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-0 overflow-y-auto overscroll-contain px-6 py-5">
          {cause ? (
            <div className="mb-4 flex select-text items-start gap-3 rounded-lg border border-destructive/20 bg-destructive/5 p-3 text-sm">
              <AlertCircle className="mt-0.5 size-4 shrink-0 text-destructive" />
              <div className="min-w-0 flex-1 space-y-1">
                <p className="whitespace-pre-wrap break-words leading-5">{causeHeadline}</p>
                {cause.errorCode ? (
                  <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 font-mono text-[11px] text-muted-foreground">
                    <code className="break-all">{cause.errorCode}</code>
                    {cause.bizCode != null ? <span>#{cause.bizCode}</span> : null}
                    {cause.protocolCode ? <code className="break-all">{cause.protocolCode}</code> : null}
                  </div>
                ) : null}
              </div>
              {cause.httpCode ? <Badge tone="danger" className="shrink-0">HTTP {cause.httpCode}</Badge> : null}
            </div>
          ) : null}
          {provisionId ? <ProvisionEvidence key={provisionId} provisionId={provisionId} t={t} /> : null}
          {cause && showRawErrorSection ? (
            <section className="mb-4 select-text rounded-lg border p-3 text-sm">
              <div className="flex items-center justify-between gap-2">
                <h3 className="font-medium">{t("accounts:accountCommandRawError")}</h3>
                {rawErrorCopyText ? (
                  <CopyTextButton
                    text={rawErrorCopyText}
                    copyLabel={t("common:copy")}
                    copiedLabel={t("common:copied")}
                    showLabel
                  />
                ) : null}
              </div>
              <dl className="mt-2 flex flex-wrap gap-x-6 gap-y-2">
                {cause.errorCode ? (
                  <Field
                    label={t("accounts:errorCode")}
                    value={cause.bizCode != null ? `${cause.errorCode} (#${cause.bizCode})` : cause.errorCode}
                    mono
                  />
                ) : null}
                {cause.httpCode ? (
                  <Field label={t("accounts:upstreamStatus")} value={`HTTP ${cause.httpCode}`} mono />
                ) : null}
                {cause.protocolCode ? (
                  <Field label={t("accounts:remoteErrorCode")} value={cause.protocolCode} mono />
                ) : null}
                {allContexts.length ? (
                  <Field
                    label={t("accounts:commandOperationContext")}
                    value={allContexts.map(formatCommandContext).join(" · ")}
                    mono
                  />
                ) : null}
              </dl>
              {causeParamEntries.length ? (
                <div className="mt-2 flex flex-wrap gap-1.5">
                  {causeParamEntries.map(([key, value]) => (
                    <code
                      key={key}
                      className="break-all rounded bg-muted/60 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground"
                    >
                      {key}={String(value)}
                    </code>
                  ))}
                </div>
              ) : null}
              {distinctRawMessages.length ? (
                <pre className="mt-3 max-h-56 select-text overflow-y-auto whitespace-pre-wrap break-words rounded-md bg-muted/50 p-3 font-mono text-xs leading-5">
                  {distinctRawMessages.map(formatMaybeJsonMessage).join("\n\n")}
                </pre>
              ) : null}
            </section>
          ) : null}
          <dl className="grid grid-cols-1 gap-x-6 gap-y-4 rounded-lg border bg-muted/30 p-4 text-sm sm:grid-cols-2">
            <Field label={t("accounts:accountCommandRecoveryLabel")} value={t(`accounts:accountCommandRecovery.${command.recovery}`)} />
            <Field label={t("accounts:accountCommandAttempts")} value={String(command.attemptCount)} />
            <Field label={t("accounts:accountCommandNextAttempt")} value={command.nextAttemptAt ? formatTime(new Date(command.nextAttemptAt * 1000).toISOString()) : "—"} />
            <Field label={t("accounts:accountCommandId")} value={command.commandId} mono className="sm:col-span-2" />
          </dl>
          <OperationFailureHistory history={command.operationHistory} />
          {failures.length ? (
            <details className="mt-4 select-text rounded-lg border p-3 text-sm">
              <summary className="cursor-pointer font-medium">{t("accounts:accountCommandChain")}</summary>
              <ol className="mt-3 space-y-3">
                {failures.map((step, i) => {
                  const stepHeadline = resolveCommandStepHeadline(step.record);
                  const stepRawMessage = cleanText(step.message);
                  const stepContexts = (step.record.contexts ?? []).map(formatCommandContext).filter(Boolean);
                  return (
                    <li key={i} className="rounded-lg border bg-card p-4">
                      <div className="flex items-center gap-2 text-xs font-medium text-muted-foreground">
                        <span className="inline-flex size-5 shrink-0 items-center justify-center rounded-full bg-muted font-mono text-[10px]">{i + 1}</span>
                        <span className="min-w-0 flex-1">{step.title}</span>
                        {step.httpCode ? <Badge tone={step.httpCode >= 400 ? "danger" : "neutral"} className="px-2 py-0 text-[11px]">HTTP {step.httpCode}</Badge> : null}
                      </div>
                      <p className="mt-3 whitespace-pre-wrap break-words text-sm leading-6">{stepHeadline}</p>
                      {stepRawMessage && !isSameText(stepRawMessage, stepHeadline) ? (
                        <pre className="mt-2 max-h-40 select-text overflow-y-auto whitespace-pre-wrap break-words rounded bg-muted/50 px-2.5 py-2 font-mono text-xs leading-5 text-foreground">
                          {formatMaybeJsonMessage(stepRawMessage)}
                        </pre>
                      ) : null}
                      <div className="mt-2 flex flex-wrap items-baseline gap-x-2 gap-y-1 font-mono text-[11px] leading-5 text-muted-foreground">
                        {step.errorCode ? <code className="min-w-0 break-all">{step.errorCode}</code> : null}
                        {step.bizCode != null ? <span className="shrink-0">#{step.bizCode}</span> : null}
                        {step.protocolCode ? <code className="min-w-0 break-all">{step.protocolCode}</code> : null}
                      </div>
                      {stepContexts.length ? (
                        <div className="mt-1.5 break-all font-mono text-[11px] text-muted-foreground">
                          {stepContexts.join(" · ")}
                        </div>
                      ) : null}
                    </li>
                  );
                })}
              </ol>
            </details>
          ) : null}
        </div>
        <div className="flex shrink-0 justify-end border-t px-6 py-3">
          <DialogClose asChild><Button variant="outline" size="sm">{t("common:close")}</Button></DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function ProvisionEvidence({ provisionId, t }: { provisionId: string; t: Translate }) {
  const [result, setResult] = useState<{ evidence: CredentialProvisionEvidence } | { error: string } | null>(null);

  useEffect(() => {
    let current = true;
    credentialProvisionEvidence(provisionId).then(
      evidence => { if (current) setResult({ evidence }); },
      error => { if (current) setResult({ error: displayApiErrorMessage(error) }); },
    );
    return () => { current = false; };
  }, [provisionId]);

  const formattedBody = result && "evidence" in result && result.evidence.upstreamBody
    ? formatUpstreamBody(result.evidence.upstreamBody, result.evidence.upstreamStatusCode)
    : null;

  return (
    <section className="mb-4 select-text rounded-lg border p-3 text-sm">
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-medium">{t("accounts:upstreamBody")}</h3>
        {formattedBody ? (
          <CopyTextButton
            text={formattedBody}
            copyLabel={t("common:copy")}
            copiedLabel={t("common:copied")}
            showLabel
          />
        ) : null}
      </div>
      {!result ? (
        <p className="mt-2 text-muted-foreground">{t("common:loading")}</p>
      ) : "error" in result ? (
        <p className="mt-2 text-destructive">{result.error}</p>
      ) : (
        <>
          <dl className="mt-2 flex flex-wrap gap-x-6 gap-y-2">
            {result.evidence.upstreamStatusCode ? <Field label={t("accounts:upstreamStatus")} value={`HTTP ${result.evidence.upstreamStatusCode}`} mono /> : null}
            {result.evidence.upstreamErrorCode ? <Field label={t("accounts:upstreamErrorCode")} value={result.evidence.upstreamErrorCode} mono /> : null}
          </dl>
          {formattedBody ? (
            <pre className="mt-3 max-h-64 select-text overflow-y-auto whitespace-pre-wrap break-words rounded-md bg-muted/50 p-3 font-mono text-xs">{formattedBody}</pre>
          ) : (
            <p className="mt-2 text-muted-foreground">{t("accounts:noUpstreamBody")}</p>
          )}
        </>
      )}
    </section>
  );
}

function Field({ label, value, mono = false, className = "" }: { label: string; value: string; mono?: boolean; className?: string }) {
  return <div className={`min-w-0 ${className}`}><dt className="text-xs text-muted-foreground">{label}</dt><dd className={`mt-1 break-words leading-5 ${mono ? "break-all font-mono text-xs" : "font-medium"}`}>{value}</dd></div>;
}
