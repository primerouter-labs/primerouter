import { useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, CheckCircle2, Clock3, LoaderCircle, Play, Server, XCircle } from "lucide-react";
import {
  PartnerWebApiError,
  partnerLlmAccountConnectionTestOptions,
  streamPartnerLlmAccountConnectionTest,
  type PartnerLlmAccountConnectionTestOptions,
  type PartnerLlmAccountConnectionTestResult,
  type PartnerLlmAccountLifecycleView
} from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { CopyTextButton } from "../../components/ui/copy-text-button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "../../components/ui/dialog";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import { ModelPicker } from "../../components/ui/model-picker";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import {
  ACCOUNT_CONNECTION_TEST_MODE,
  CONNECTION_TEST_STREAM_STAGE,
} from "../../constants/domain";
import {
  accountStatusValueLabel,
  deploymentSynchronizationLabel,
  effectiveAuthStatus,
  statusValueTone,
  workerCredentialLoadStatus,
  workerRuntimeStatus
} from "../../domain/account-lifecycle";
import { effortLevelLabel, groupModelsByEffortVariant } from "../../domain/model-effort-variants";
import {
  displayApiErrorMessage,
  displayErrorCode,
  displayErrorIdentity,
  tryDisplayErrorIdentity
} from "../../domain/partner-web-errors";
import { llmProviderLabel, requireLlmProviderCode, type Translate } from "../../domain/llm-provider";
import { cn } from "../../lib/utils";
import {
  cleanText,
  isAccountAccessBlockErrorCode,
  isIdentityVerificationErrorCode,
  isSameText,
  isTosViolationErrorCode,
  isUnclassifiedErrorCode
} from "./account-error-presentation";
import { formatUpstreamBody } from "./format-upstream-body";

type AccountConnectionTestDialogProps = {
  providerChannels: import("../../api").LlmProviderChannelTreeView[];
  row: PartnerLlmAccountLifecycleView | null;
  t: Translate;
  onClose: () => void;
  onUpdated: () => Promise<void>;
};

export function AccountConnectionTestDialog({ row, providerChannels, t, onClose, onUpdated }: AccountConnectionTestDialogProps) {
  const registrationId = row?.remote?.credentialRegistrationId ?? "";
  const [options, setOptions] = useState<PartnerLlmAccountConnectionTestOptions | null>(null);
  const [model, setModel] = useState("");
  const [apiMode, setApiMode] = useState("");
  const [loading, setLoading] = useState(false);
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<PartnerLlmAccountConnectionTestResult | null>(null);
  const [streamStage, setStreamStage] = useState<string | null>(null);
  const [streamedText, setStreamedText] = useState("");
  const [livePingLatencyMillis, setLivePingLatencyMillis] = useState<number | null>(null);
  const [optionsError, setOptionsError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const abortControllerRef = useRef<AbortController | null>(null);
  const outputRef = useRef<HTMLPreElement | null>(null);

  useEffect(() => {
    if (!registrationId) return;
    let active = true;
    abortControllerRef.current?.abort();
    abortControllerRef.current = null;
    setLoading(true);
    setOptions(null);
    setResult(null);
    setStreamStage(null);
    setStreamedText("");
    setLivePingLatencyMillis(null);
    setOptionsError(null);
    setError(null);
    setRefreshError(null);
    setModel("");
    setApiMode("");
    void partnerLlmAccountConnectionTestOptions(registrationId)
      .then((next) => {
        if (!active) return;
        const groups = groupModelsByEffortVariant(next.models);
        const initialGroup = groups.find((group) =>
          group.variants.some((item) => item.model === next.defaultModel)
        ) ?? groups[0];
        setOptions(next);
        setModel(initialGroup ? initialGroup.defaultVariant.model : next.defaultModel);
        setApiMode(next.defaultMode);
      })
      .catch((cause) => {
        if (!active) return;
        setOptionsError(cause instanceof PartnerWebApiError && cause.remoteError
          ? displayErrorIdentity(cause.remoteError)
          : displayApiErrorMessage(cause));
      })
      .finally(() => active && setLoading(false));
    return () => {
      active = false;
      abortControllerRef.current?.abort();
      abortControllerRef.current = null;
    };
  }, [registrationId]);

  useEffect(() => {
    if (outputRef.current) {
      outputRef.current.scrollTop = outputRef.current.scrollHeight;
    }
  }, [streamedText]);

  const modelGroups = useMemo(
    () => groupModelsByEffortVariant(options?.models ?? []),
    [options]
  );
  const selectedGroup = useMemo(
    () => modelGroups.find((group) => group.variants.some((item) => item.model === model)) ?? null,
    [model, modelGroups]
  );

  if (!row?.remote) return null;

  async function runTest() {
    if (!model || !apiMode || testing) return;
    abortControllerRef.current?.abort();
    const controller = new AbortController();
    abortControllerRef.current = controller;
    setTesting(true);
    setResult(null);
    setStreamStage(CONNECTION_TEST_STREAM_STAGE.QUEUED);
    setStreamedText("");
    setLivePingLatencyMillis(null);
    setError(null);
    setRefreshError(null);
    try {
      const nextResult = await streamPartnerLlmAccountConnectionTest(
        registrationId,
        model,
        apiMode,
        {
          signal: controller.signal,
          onStage: (event) => {
            setStreamStage(event.stage);
            if (event.pingLatencyMillis != null) {
              setLivePingLatencyMillis(event.pingLatencyMillis);
            }
          },
          onDelta: (event) => {
            setStreamStage(CONNECTION_TEST_STREAM_STAGE.STREAMING);
            setStreamedText((current) => current + event.text);
          },
          onResult: (finalResult) => {
            setResult(finalResult);
          },
        }
      );
      setResult(nextResult);
    } catch (cause) {
      if (cause instanceof DOMException && cause.name === "AbortError") return;
      setError(displayApiErrorMessage(cause));
    } finally {
      if (abortControllerRef.current === controller) {
        abortControllerRef.current = null;
      }
      try {
        await onUpdated();
      } catch (cause) {
        setRefreshError(displayApiErrorMessage(cause));
      }
      setTesting(false);
    }
  }

  const provider = row.remote.llmProviderName?.trim()
    || llmProviderLabel(requireLlmProviderCode(row.llmProviderCode), t, providerChannels);
  const authStatus = effectiveAuthStatus(row);
  const workerLoad = workerCredentialLoadStatus(row, t);
  const workerStatus = workerRuntimeStatus(row, t);
  const failure = optionsError
    ? t("accounts:connectionTestOptionsFailedOutput", { reason: optionsError })
    : error;
  const stageStatusLabel = streamStage === CONNECTION_TEST_STREAM_STAGE.STREAMING
    ? t("accounts:connectionTestStageStreaming")
    : streamStage === CONNECTION_TEST_STREAM_STAGE.THINKING
      ? t("accounts:connectionTestStageThinking")
      : streamStage === CONNECTION_TEST_STREAM_STAGE.CONNECTED
        ? t("accounts:connectionTestStageConnected")
        : streamStage === CONNECTION_TEST_STREAM_STAGE.CONNECTING
          ? t("accounts:connectionTestStageConnecting")
          : streamStage === CONNECTION_TEST_STREAM_STAGE.QUEUED
            ? t("accounts:connectionTestStageQueued")
            : t("accounts:connectionTestRunning");
  const statusLabel = loading ? t("accounts:connectionTestOptionsLoading")
    : optionsError ? t("accounts:connectionTestOptionsFailed")
    : testing ? stageStatusLabel
    : result ? t(result.successful ? "accounts:connectionTestSucceeded" : "accounts:connectionTestFailed")
    : error ? t("accounts:connectionTestRequestFailed")
    : t("accounts:connectionTestReady");
  const excerpt = result?.responseExcerpt?.trim() || streamedText.trim();
  const failedResult = result && !result.successful ? result : null;
  const failedErrorCode = cleanText(failedResult?.errorCode);
  const failedBizCode = failedResult?.bizCode ?? null;
  const failedTranslated = failedResult
    ? tryDisplayErrorIdentity({ errorCode: failedResult.errorCode, bizCode: failedResult.bizCode })
    : null;
  const failedRawMessage = cleanText(failedResult?.message);
  const failedUpstreamStatusCode = failedResult?.upstreamStatusCode ?? null;
  const failedUpstreamErrorCode = cleanText(failedResult?.upstreamErrorCode);
  const failedUpstreamBody = failedResult?.upstreamBody != null
    ? formatUpstreamBody(failedResult.upstreamBody, failedResult.upstreamStatusCode)
    : null;
  const failedIdentityVerification = failedResult
    ? isIdentityVerificationErrorCode(failedResult.errorCode, failedResult.bizCode)
    : false;
  const failedTosViolation = failedResult
    ? isTosViolationErrorCode(failedResult.errorCode, failedResult.bizCode)
    : false;
  const failedAccountAccessBlocked = failedResult
    ? isAccountAccessBlockErrorCode(failedResult.errorCode, failedResult.bizCode)
    : false;
  const failedUnclassified = failedResult
    ? isUnclassifiedErrorCode(failedResult.errorCode, failedResult.bizCode)
    : false;
  const failedHeadline = failedResult
    ? failedTranslated
      ?? (failedUnclassified ? t("accounts:errorReasonUnclassified") : null)
      ?? (failedIdentityVerification ? t("accounts:errorReasonIdentityVerification") : null)
      ?? (failedTosViolation ? t("accounts:errorReasonTosViolation") : null)
      ?? failedRawMessage
      ?? (failedErrorCode ? displayErrorCode(failedErrorCode) : displayErrorIdentity({ errorCode: null, bizCode: null }))
    : null;
  const failedGuidance = failedIdentityVerification
    ? t("accounts:actionRecoverIdentityVerification")
    : failedTosViolation
      ? t("accounts:actionRecoverTosViolation")
      : failedAccountAccessBlocked
        ? t("accounts:actionRecoverAccountAccess")
        : null;
  const failedDistinctMessage = failedRawMessage && !isSameText(failedRawMessage, failedHeadline)
    ? failedRawMessage
    : null;
  const showFailedDiagnostics = Boolean(
    failedResult
    && (
      failedErrorCode
      || failedBizCode != null
      || failedUpstreamStatusCode != null
      || failedUpstreamErrorCode
      || failedDistinctMessage
      || failedUpstreamBody != null
      || failedIdentityVerification
      || failedTosViolation
      || failedAccountAccessBlocked
      || failedUnclassified
    )
  );
  const displayStreamText = testing && streamedText ? streamedText : null;
  const output = failedResult
    ? [failedHeadline, excerpt].filter(Boolean).join("\n\n")
    : displayStreamText ?? (excerpt || (testing ? t("accounts:connectionTestRunningOutput") : t("accounts:connectionTestReadyOutput")));
  const displayedPingLatencyMillis = result?.pingLatencyMillis ?? livePingLatencyMillis;

  return (
    <Dialog open onOpenChange={(open) => !open && !testing && onClose()}>
      <DialogContent className="flex w-[calc(100%-2rem)] max-w-2xl flex-col p-0" closeLabel={t("common:close")}>
        <div className="border-b border-border/70 px-5 py-4 pr-14">
          <DialogTitle>{t("accounts:connectionTestTitle")}</DialogTitle>
          <DialogDescription className="mt-1">{t("accounts:connectionTestDescription")}</DialogDescription>
        </div>

        <div className="min-h-0 space-y-4 overflow-auto p-5">
          <div className="flex min-w-0 items-center gap-3 border-b border-border/70 pb-4">
            <div className="flex size-10 shrink-0 items-center justify-center rounded-md bg-primary text-primary-foreground">
              <Play className="size-5" />
            </div>
            <div className="min-w-0 flex-1">
              <div className="truncate text-sm font-semibold">{row.displayName}</div>
              <div className="mt-0.5 truncate text-xs text-muted-foreground">
                {provider} · {row.remote.accountEmail || row.remote.credentialHint || row.remote.upstreamAccountId}
              </div>
            </div>
            <div className="flex shrink-0 flex-wrap justify-end gap-2">
              <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("accounts:tableAuthStatus")}
                <Badge tone={statusValueTone(authStatus)}>{accountStatusValueLabel(authStatus, t)}</Badge>
              </span>
              <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("accounts:tableWorkerRuntimeStatus")}
                <Badge tone={workerStatus.tone}>{workerStatus.label}</Badge>
                {workerStatus.detail ? <span>{workerStatus.detail}</span> : null}
              </span>
              <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                {t("accounts:tableWorkerCredentialStatus")}
                <Badge tone={workerLoad.tone}>{workerLoad.label}</Badge>
              </span>
              <span className="text-xs text-muted-foreground">
                {t("accounts:deploymentSynchronization", { state: deploymentSynchronizationLabel(row, t) })}
              </span>
            </div>
          </div>

          {refreshError ? <p className="break-words text-xs text-destructive">{t("accounts:statusRefreshFailed", { reason: refreshError })}</p> : null}
          <div className="grid gap-4 sm:grid-cols-2">
            <div className="grid min-w-0 gap-1.5 text-xs font-medium">
              <span>{t("accounts:connectionTestModel")}</span>
              <ModelPicker
                value={selectedGroup?.key ?? ""}
                onValueChange={(groupKey) => {
                  const nextGroup = modelGroups.find((group) => group.key === groupKey);
                  if (nextGroup) setModel(nextGroup.defaultVariant.model);
                }}
                options={modelGroups.map((group) => ({
                  value: group.key,
                  displayName: group.displayName,
                  modelId: group.modelId,
                  subtitle: group.aggregated
                    ? group.variants.map((variant) => effortLevelLabel(variant.effortVariant?.effort ?? "")).join(" · ")
                    : undefined,
                  keywords: group.variants.map((variant) => variant.model).join(" "),
                }))}
                placeholder={t("accounts:connectionTestSelectModel")}
                searchPlaceholder={t("common:searchModelPlaceholder")}
                emptyLabel={t("common:noMatchingModels")}
                ariaLabel={t("accounts:connectionTestModel")}
                disabled={loading || testing || !options}
              />
              {selectedGroup ? (
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1 font-normal">
                  <ModelIdCopy
                    modelId={selectedGroup.modelId}
                    copyLabel={t("common:copyModelId")}
                    copiedLabel={t("common:copied")}
                  />
                  {selectedGroup.aggregated && model && model !== selectedGroup.modelId ? (
                    <span className="inline-flex min-w-0 items-center gap-1 text-[11px] text-muted-foreground">
                      <span>· {t("accounts:connectionTestExactModel")}:</span>
                      <ModelIdCopy
                        modelId={model}
                        copyLabel={t("common:copyModelId")}
                        copiedLabel={t("common:copied")}
                      />
                    </span>
                  ) : null}
                </div>
              ) : null}
              {selectedGroup?.aggregated ? (
                <div className="mt-0.5 flex flex-wrap items-center gap-1.5 font-normal">
                  <span className="text-[11px] text-muted-foreground">{t("accounts:connectionTestEffort")}:</span>
                  {selectedGroup.variants.map((variant) => {
                    const active = variant.model === model;
                    const effortLabel = effortLevelLabel(variant.effortVariant?.effort ?? "");
                    return (
                      <button
                        key={variant.model}
                        type="button"
                        disabled={loading || testing}
                        aria-pressed={active}
                        title={variant.model}
                        onClick={() => setModel(variant.model)}
                        className={cn(
                          "inline-flex h-6 items-center rounded-full border px-2 text-[11px] font-medium transition-colors",
                          "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50",
                          active
                            ? "border-foreground bg-foreground text-background"
                            : "border-border bg-background text-muted-foreground hover:bg-muted hover:text-foreground"
                        )}
                      >
                        {effortLabel}
                      </button>
                    );
                  })}
                </div>
              ) : null}
            </div>
            <label className="grid min-w-0 content-start gap-1.5 text-xs font-medium">
              {t("accounts:connectionTestMode")}
              <Select value={apiMode} onValueChange={setApiMode} disabled={loading || testing || !options}>
                <SelectTrigger><SelectValue placeholder={t("accounts:connectionTestSelectMode")} /></SelectTrigger>
                <SelectContent>
                  {options?.modes.map((mode) => (
                    <SelectItem key={mode} value={mode}>{connectionTestModeLabel(mode, t)}</SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </label>
          </div>

          <div className="min-h-48 rounded-md border border-slate-700 bg-slate-950 p-4 font-mono text-xs leading-6 text-slate-200">
            <div className="mb-2 flex items-center gap-2 text-slate-400">
              {loading || testing ? <LoaderCircle className="size-4 animate-spin" /> : result?.successful ? <CheckCircle2 className="size-4 text-emerald-400" /> : result || failure ? <XCircle className="size-4 text-red-400" /> : <Play className="size-4" />}
              <span>{statusLabel}</span>
            </div>
            {failure ? (
              <div className="flex gap-2 text-red-300"><AlertCircle className="mt-1 size-4 shrink-0" /><span className="whitespace-pre-line break-words">{failure}</span></div>
            ) : (
              <pre ref={outputRef} className="max-h-60 overflow-auto whitespace-pre-wrap break-words font-mono">
                {output}
                {testing && streamedText ? (
                  <span aria-hidden="true" className="ml-0.5 inline-block h-3.5 w-1.5 animate-pulse bg-emerald-400 align-middle" />
                ) : null}
              </pre>
            )}
          </div>

          {showFailedDiagnostics ? (
            <div className={cn(
              "select-text space-y-3 rounded-md border p-3.5 text-xs",
              failedUnclassified
                ? "border-amber-500/40 bg-amber-500/5"
                : "border-border/70 bg-muted/10"
            )}>
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 text-[11px] text-muted-foreground">
                {failedUnclassified ? (
                  <Badge tone="warning" className="px-1.5 py-0 text-[11px]">
                    {t("accounts:problemKindUnclassified")}
                  </Badge>
                ) : null}
                {failedIdentityVerification ? (
                  <Badge tone="danger" className="px-1.5 py-0 text-[11px]">
                    {t("accounts:problemKindIdentityVerification")}
                  </Badge>
                ) : null}
                {failedTosViolation ? (
                  <Badge tone="danger" className="px-1.5 py-0 text-[11px]">
                    {t("accounts:problemKindTosViolation")}
                  </Badge>
                ) : null}
                {failedErrorCode || failedBizCode != null ? (
                  <code className="break-all rounded bg-muted/60 px-1.5 py-0.5 font-mono text-foreground/90">
                    {failedErrorCode ?? ""}
                    {failedBizCode != null ? (failedErrorCode ? ` (#${failedBizCode})` : `#${failedBizCode}`) : ""}
                  </code>
                ) : null}
                {failedUpstreamStatusCode != null ? (
                  <Badge
                    tone={failedUpstreamStatusCode >= 400 ? "danger" : "neutral"}
                    className="px-1.5 py-0 font-mono text-[11px]"
                  >
                    HTTP {failedUpstreamStatusCode}
                  </Badge>
                ) : null}
                {failedUpstreamErrorCode ? (
                  <span className="inline-flex min-w-0 items-center gap-1">
                    <span>{t("accounts:upstreamErrorCode")}:</span>
                    <code className="break-all rounded bg-muted/60 px-1.5 py-0.5 font-mono text-foreground">
                      {failedUpstreamErrorCode}
                    </code>
                  </span>
                ) : null}
              </div>

              {failedGuidance ? (
                <div className="rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs leading-5 text-amber-800 dark:text-amber-200">
                  {failedGuidance}
                </div>
              ) : null}

              {failedDistinctMessage ? (
                <section className="min-w-0">
                  <div className="mb-1.5 flex items-center justify-between gap-2">
                    <h3 className="text-xs font-semibold text-muted-foreground">{t("accounts:accountCommandRawError")}</h3>
                    <CopyTextButton
                      text={failedDistinctMessage}
                      copyLabel={t("common:copy")}
                      copiedLabel={t("common:copied")}
                      showLabel
                    />
                  </div>
                  <pre className="max-h-36 w-full min-w-0 max-w-full select-text overflow-x-hidden overflow-y-auto rounded-md border border-border/70 bg-muted/20 p-3 whitespace-pre-wrap break-words font-mono text-xs leading-5 text-foreground">
                    {failedDistinctMessage}
                  </pre>
                </section>
              ) : null}

              {failedUpstreamBody != null ? (
                <section className="min-w-0">
                  <div className="mb-1.5 flex items-center justify-between gap-2">
                    <h3 className="text-xs font-semibold text-muted-foreground">{t("accounts:upstreamBody")}</h3>
                    {failedUpstreamBody ? (
                      <CopyTextButton
                        text={failedUpstreamBody}
                        copyLabel={t("common:copy")}
                        copiedLabel={t("common:copied")}
                        showLabel
                      />
                    ) : null}
                  </div>
                  <pre className="max-h-56 w-full min-w-0 max-w-full select-text overflow-x-hidden overflow-y-auto rounded-md border border-border/70 bg-muted/20 p-3 whitespace-pre-wrap break-all [overflow-wrap:anywhere] font-mono text-xs leading-5 text-foreground">
                    {failedUpstreamBody || t("accounts:noUpstreamBody")}
                  </pre>
                </section>
              ) : null}
            </div>
          ) : null}

          <div className="flex flex-wrap items-center gap-x-5 gap-y-2 text-xs text-muted-foreground">
            <span className="inline-flex items-center gap-1.5"><Server className="size-3.5" />{t("accounts:connectionTestPrompt")}: "hi"</span>
            {result ? <span className="inline-flex items-center gap-1.5"><Clock3 className="size-3.5" />{t("accounts:connectionTestTotalLatency")}: {result.latencyMillis} ms</span> : null}
            {displayedPingLatencyMillis != null ? <span>{t("accounts:connectionTestPingLatency")}: {displayedPingLatencyMillis} ms</span> : null}
            {result ? <span>{t("accounts:connectionTestFirstContentLatency")}: {result.firstContentLatencyMillis} ms</span> : null}
          </div>
        </div>

        <DialogFooter className="border-t border-border/70 px-5 py-4">
          <Button variant="outline" onClick={onClose} disabled={testing}>{t("common:close")}</Button>
          <Button onClick={() => void runTest()} disabled={loading || testing || !options || !model || !apiMode}>
            {testing ? <LoaderCircle className="size-4 animate-spin" /> : <Play className="size-4" />}
            {result ? t("accounts:connectionTestAgain") : t("accounts:connectionTestStart")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function connectionTestModeLabel(mode: string, t: Translate) {
  if (mode === ACCOUNT_CONNECTION_TEST_MODE.MESSAGES) return t("accounts:connectionTestModeMessages");
  if (mode === ACCOUNT_CONNECTION_TEST_MODE.CHAT_COMPLETIONS) return t("accounts:connectionTestModeChatCompletions");
  return t("accounts:connectionTestModeResponses");
}
