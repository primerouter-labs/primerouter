import { useEffect, useMemo, useRef, useState } from "react";
import {
  Boxes,
  CheckCircle2,
  ChevronDown,
  CircleDot,
  LoaderCircle,
  Play,
  Search,
  ShieldAlert,
  XCircle
} from "lucide-react";
import {
  partnerLlmAccountConnectionTestOptions,
  testPartnerLlmAccountConnection,
  type PartnerLlmAccountCapabilityView,
  type PartnerLlmAccountConnectionTestOptions,
  type PartnerLlmAccountModelCapabilityView,
  type PartnerLlmAccountProblem
} from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { CopyTextButton } from "../../components/ui/copy-text-button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle
} from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import {
  CAPABILITY_FILTER,
  MODEL_CAPABILITY_STATUS,
  type CapabilityFilter,
} from "../../constants/domain";
import { formatIsoTime } from "../../domain/account-lifecycle";
import type { Translate } from "../../domain/llm-provider";
import {
  effortLevelLabel,
  groupModelsByEffortVariant,
  type EffortModelGroup
} from "../../domain/model-effort-variants";
import {
  displayApiErrorMessage,
  displayErrorIdentity,
  tryDisplayErrorIdentity
} from "../../domain/partner-web-errors";
import { formatLocaleDateTime } from "../../i18n/format";
import { cn } from "../../lib/utils";
import {
  cleanText,
  findMatchingProblemForModels,
  isSameText,
  resolveModelErrorPresentation,
  type ModelErrorPresentation
} from "./account-error-presentation";

type VerificationOutcome = {
  successful: boolean;
  message: string;
};

type AccountModelCapabilitiesDialogProps = {
  accountName: string;
  capability: PartnerLlmAccountCapabilityView | null;
  currentProblems?: PartnerLlmAccountProblem[];
  credentialRegistrationId: string;
  open: boolean;
  t: Translate;
  onCapabilitiesChanged: () => Promise<void>;
  onClose: () => void;
};

export function AccountModelCapabilitiesDialog({
  accountName,
  capability,
  currentProblems = [],
  credentialRegistrationId,
  open,
  t,
  onCapabilitiesChanged,
  onClose
}: AccountModelCapabilitiesDialogProps) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<CapabilityFilter>(CAPABILITY_FILTER.ALL);
  const [options, setOptions] = useState<PartnerLlmAccountConnectionTestOptions | null>(null);
  const [optionsLoading, setOptionsLoading] = useState(false);
  const [optionsError, setOptionsError] = useState<string | null>(null);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [testingModel, setTestingModel] = useState<string | null>(null);
  const [testingGroupKey, setTestingGroupKey] = useState<string | null>(null);
  const [groupProgress, setGroupProgress] = useState<{ completed: number; total: number } | null>(null);
  const [bulkProgress, setBulkProgress] = useState<{ completed: number; total: number } | null>(null);
  const [outcomes, setOutcomes] = useState<Record<string, VerificationOutcome>>({});
  const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({});
  const activeSessionRef = useRef(0);
  const models = capability?.models ?? [];
  const restrictedModels = models.filter(isRestrictedModel);
  const counts = capabilityCounts(models);
  const busy = Boolean(testingModel || testingGroupKey || groupProgress || bulkProgress);
  const testableModels = useMemo(
    () => new Set(options?.models.map((item) => item.model) ?? []),
    [options]
  );
  const modelGroups = useMemo(
    () => groupModelsByEffortVariant(models),
    [models]
  );
  const filteredGroups = useMemo(() => {
    const normalizedQuery = query.trim().toLocaleLowerCase();
    return modelGroups.filter((group) => {
      if (!group.variants.some((variant) => matchesFilter(variant, filter))) return false;
      if (!normalizedQuery) return true;
      const fields = [
        group.displayName,
        group.modelId,
        ...group.variants.flatMap((variant) => [
          variant.displayName,
          variant.model,
          variant.reason,
          variant.errorCode
        ])
      ];
      return fields
        .filter(Boolean)
        .some((value) => value!.toLocaleLowerCase().includes(normalizedQuery));
    });
  }, [filter, modelGroups, query]);

  useEffect(() => {
    const session = ++activeSessionRef.current;
    if (!open || !credentialRegistrationId) {
      return () => {
        if (activeSessionRef.current === session) activeSessionRef.current += 1;
      };
    }
    let active = true;
    setOptionsLoading(true);
    setOptions(null);
    setOptionsError(null);
    setRefreshError(null);
    setOutcomes({});
    setExpandedGroups({});
    setGroupProgress(null);
    setBulkProgress(null);
    setTestingModel(null);
    setTestingGroupKey(null);
    void partnerLlmAccountConnectionTestOptions(credentialRegistrationId)
      .then((next) => active && setOptions(next))
      .catch((cause) => active && setOptionsError(displayApiErrorMessage(cause)))
      .finally(() => active && setOptionsLoading(false));
    return () => {
      active = false;
      if (activeSessionRef.current === session) activeSessionRef.current += 1;
    };
  }, [credentialRegistrationId, open]);

  async function refreshCapabilities(session: number) {
    try {
      await onCapabilitiesChanged();
      if (activeSessionRef.current === session) setRefreshError(null);
    } catch (cause) {
      if (activeSessionRef.current === session) setRefreshError(displayApiErrorMessage(cause));
    }
  }

  async function verifyModel(model: string) {
    if (!options || busy || !testableModels.has(model)) return;
    const session = activeSessionRef.current;
    setTestingModel(model);
    setRefreshError(null);
    try {
      await executeVerification(model, options.defaultMode, session);
      if (activeSessionRef.current !== session) return;
      await refreshCapabilities(session);
    } finally {
      if (activeSessionRef.current === session) setTestingModel(null);
    }
  }

  async function verifyGroup(group: EffortModelGroup<PartnerLlmAccountModelCapabilityView>) {
    if (!options || busy) return;
    const targets = group.variants.filter((variant) => testableModels.has(variant.model));
    if (!targets.length) return;
    if (targets.length === 1) {
      await verifyModel(targets[0].model);
      return;
    }
    const session = activeSessionRef.current;
    setTestingGroupKey(group.key);
    setRefreshError(null);
    setGroupProgress({ completed: 0, total: targets.length });
    try {
      for (let index = 0; index < targets.length; index += 1) {
        if (activeSessionRef.current !== session) return;
        const model = targets[index].model;
        setTestingModel(model);
        await executeVerification(model, options.defaultMode, session);
        if (activeSessionRef.current !== session) return;
        setGroupProgress({ completed: index + 1, total: targets.length });
        await refreshCapabilities(session);
      }
    } finally {
      if (activeSessionRef.current === session) {
        setTestingModel(null);
        setTestingGroupKey(null);
        setGroupProgress(null);
      }
    }
  }

  async function verifyRestrictedModels() {
    if (!options || busy || !restrictedModels.length) return;
    const targets = restrictedModels.filter((model) => testableModels.has(model.model));
    if (!targets.length) return;
    const session = activeSessionRef.current;
    setRefreshError(null);
    setBulkProgress({ completed: 0, total: targets.length });
    try {
      for (let index = 0; index < targets.length; index += 1) {
        if (activeSessionRef.current !== session) return;
        const model = targets[index].model;
        setTestingModel(model);
        await executeVerification(model, options.defaultMode, session);
        if (activeSessionRef.current !== session) return;
        setBulkProgress({ completed: index + 1, total: targets.length });
        await refreshCapabilities(session);
      }
    } finally {
      if (activeSessionRef.current === session) {
        setTestingModel(null);
        setBulkProgress(null);
      }
    }
  }

  async function executeVerification(model: string, apiMode: string, session: number) {
    try {
      const result = await testPartnerLlmAccountConnection(
        credentialRegistrationId,
        model,
        apiMode
      );
      if (activeSessionRef.current !== session) return;
      const translated = tryDisplayErrorIdentity({ errorCode: result.errorCode, bizCode: result.bizCode });
      const rawMessage = cleanText(result.message);
      const failureDetails = [
        translated ?? rawMessage ?? displayErrorIdentity({ errorCode: result.errorCode, bizCode: result.bizCode }),
        translated && rawMessage && !isSameText(translated, rawMessage) ? rawMessage : null,
        result.upstreamStatusCode != null ? `HTTP ${result.upstreamStatusCode}` : null
      ].filter(Boolean).join(" · ");
      const message = result.successful
        ? t("accounts:modelVerificationSucceeded")
        : failureDetails;
      setOutcomes((current) => ({
        ...current,
        [model]: { successful: result.successful, message }
      }));
    } catch (cause) {
      if (activeSessionRef.current !== session) return;
      setOutcomes((current) => ({
        ...current,
        [model]: { successful: false, message: displayApiErrorMessage(cause) }
      }));
    }
  }

  return (
    <Dialog open={open} onOpenChange={(nextOpen) => !nextOpen && !busy && onClose()}>
      <DialogContent
        className="flex h-[min(48rem,calc(100dvh-2rem))] w-[calc(100%-2rem)] max-w-6xl flex-col p-0"
        closeLabel={t("common:close")}
      >
        <header className="flex min-h-20 items-start gap-3 border-b border-border/70 px-5 py-4 pr-14 sm:px-6">
          <div className="mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-md border border-border/70 bg-muted/30 text-muted-foreground">
            <Boxes className="size-4" />
          </div>
          <div className="min-w-0">
            <DialogTitle>{t("accounts:modelCapabilities")}</DialogTitle>
            <DialogDescription className="mt-1">
              {t("accounts:modelCapabilitiesDialogDescription", { account: accountName })}
            </DialogDescription>
            <div className="mt-2 text-xs text-muted-foreground">
              {capability
                ? t("accounts:modelCapabilitiesObservedAt", { time: formatIsoTime(capability.observedAt) })
                : t("accounts:modelCapabilitiesNotObserved")}
            </div>
          </div>
        </header>

        <div className="border-b border-border/70 bg-muted/10 px-5 py-4 sm:px-6">
          <div className="grid grid-cols-3 gap-1 sm:gap-3">
            <CapabilityMetric icon={CircleDot} label={t("accounts:modelCapabilitiesDiscovered")} value={counts.total} />
            <CapabilityMetric icon={CheckCircle2} label={t("accounts:modelCapabilitiesVerified")} value={counts.verified} tone="success" />
            <CapabilityMetric icon={ShieldAlert} label={t("accounts:modelCapabilitiesRestricted")} value={counts.restricted} tone={counts.restricted ? "danger" : "neutral"} />
          </div>

          <div className="mt-4 flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
            <div className="relative w-full lg:max-w-sm">
              <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
              <Input value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t("accounts:modelCapabilitiesSearchPlaceholder")} className="pl-9" />
            </div>
            <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
              <div className="grid grid-cols-2 rounded-md border border-border/70 bg-background p-1 sm:flex" aria-label={t("accounts:modelCapabilitiesFilterLabel")}>
                {capabilityFilters(t).map((item) => (
                  <button
                    key={item.value}
                    type="button"
                    onClick={() => setFilter(item.value)}
                    aria-pressed={filter === item.value}
                    className={cn(
                      "h-8 rounded px-3 text-xs font-medium text-muted-foreground outline-none transition-colors",
                      "hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring",
                      filter === item.value && "bg-foreground text-background shadow-sm hover:bg-foreground hover:text-background"
                    )}
                  >
                    {item.label}
                  </button>
                ))}
              </div>
              <Button
                size="sm"
                variant="outline"
                className="h-10"
                disabled={optionsLoading || busy || !restrictedModels.some((model) => testableModels.has(model.model))}
                onClick={() => void verifyRestrictedModels()}
              >
                {bulkProgress ? <LoaderCircle className="size-4 animate-spin" /> : <Play className="size-4" />}
                {bulkProgress
                  ? t("accounts:modelVerificationProgress", bulkProgress)
                  : t("accounts:modelVerifyAllRestricted")}
              </Button>
            </div>
          </div>
          <div className="mt-2 text-[11px] text-muted-foreground">
            {optionsError ?? t("accounts:modelVerificationRealRequestNotice")}
          </div>
          {refreshError ? (
            <div className="mt-1 text-xs text-destructive">
              {t("accounts:statusRefreshFailed", { reason: refreshError })}
            </div>
          ) : null}
        </div>

        <div className="min-h-0 flex-1 overflow-auto">
          {filteredGroups.length ? (
            <div>
              <div className="sticky top-0 z-10 hidden grid-cols-[minmax(15rem,1fr)_minmax(14rem,1fr)_8rem_8rem] gap-4 border-b border-border/70 bg-background/95 px-6 py-2.5 text-[11px] font-semibold uppercase text-muted-foreground backdrop-blur sm:grid">
                <span>{t("accounts:modelCapabilitiesModelColumn")}</span>
                <span>{t("accounts:modelCapabilitiesEvidenceColumn")}</span>
                <span className="text-right">{t("accounts:statusFields")}</span>
                <span className="text-right">{t("accounts:modelVerificationAction")}</span>
              </div>
              <div className="divide-y divide-border/60">
                {filteredGroups.map((group) =>
                  group.aggregated ? (
                    <ModelCapabilityGroupRow
                      key={group.key}
                      group={group}
                      currentProblems={currentProblems}
                      outcomes={outcomes}
                      testingModel={testingModel}
                      testingGroup={testingGroupKey === group.key}
                      groupProgress={testingGroupKey === group.key ? groupProgress : null}
                      testableModels={testableModels}
                      disabled={optionsLoading || busy}
                      expandedOverride={expandedGroups[group.key]}
                      t={t}
                      onToggleExpanded={(nextExpanded) =>
                        setExpandedGroups((current) => ({ ...current, [group.key]: nextExpanded }))
                      }
                      onVerifyGroup={() => void verifyGroup(group)}
                      onVerifyModel={(modelId) => void verifyModel(modelId)}
                    />
                  ) : (
                    <ModelCapabilityRow
                      key={group.defaultVariant.model}
                      model={group.defaultVariant}
                      currentProblems={currentProblems}
                      outcome={outcomes[group.defaultVariant.model]}
                      testing={testingModel === group.defaultVariant.model}
                      testable={testableModels.has(group.defaultVariant.model)}
                      disabled={optionsLoading || busy}
                      t={t}
                      onVerify={() => void verifyModel(group.defaultVariant.model)}
                    />
                  )
                )}
              </div>
            </div>
          ) : (
            <div className="flex min-h-56 items-center justify-center px-6 text-center text-sm text-muted-foreground">
              {models.length ? t("accounts:modelCapabilitiesNoMatches") : t("accounts:modelCapabilitiesEmpty")}
            </div>
          )}
        </div>

        <footer className="flex min-h-16 flex-col gap-2 border-t border-border/70 bg-muted/15 px-5 py-3 sm:flex-row sm:items-center sm:px-6">
          <span className="shrink-0 text-xs font-medium text-muted-foreground">{t("accounts:modelCapabilitiesEndpoints")}</span>
          {capability?.endpoints.length ? (
            <div className="flex min-w-0 flex-wrap gap-1.5">
              {capability.endpoints.map((endpoint) => (
                <Badge key={endpoint} tone="neutral" className="font-mono font-normal">{endpoint}</Badge>
              ))}
            </div>
          ) : <span className="text-xs text-muted-foreground">-</span>}
        </footer>
      </DialogContent>
    </Dialog>
  );
}

function CapabilityMetric({ icon: Icon, label, value, tone = "neutral" }: {
  icon: typeof CircleDot;
  label: string;
  value: number;
  tone?: "neutral" | "success" | "danger";
}) {
  return (
    <div className="flex min-w-0 items-center gap-2 border-l border-border px-2 py-1 first:border-l-0 sm:gap-3 sm:border-l-2 sm:px-3 sm:first:border-l-2">
      <Icon className={cn("size-4 shrink-0 text-muted-foreground", tone === "success" && "text-primary", tone === "danger" && "text-destructive")} />
      <div className="min-w-0">
        <div className="truncate text-[11px] text-muted-foreground sm:text-xs">{label}</div>
        <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-foreground sm:text-lg">{value}</div>
      </div>
    </div>
  );
}

function ModelCapabilityGroupRow({
  group,
  currentProblems,
  outcomes,
  testingModel,
  testingGroup,
  groupProgress,
  testableModels,
  disabled,
  expandedOverride,
  t,
  onToggleExpanded,
  onVerifyGroup,
  onVerifyModel
}: {
  group: EffortModelGroup<PartnerLlmAccountModelCapabilityView>;
  currentProblems: PartnerLlmAccountProblem[];
  outcomes: Record<string, VerificationOutcome>;
  testingModel: string | null;
  testingGroup: boolean;
  groupProgress: { completed: number; total: number } | null;
  testableModels: Set<string>;
  disabled: boolean;
  expandedOverride?: boolean;
  t: Translate;
  onToggleExpanded: (next: boolean) => void;
  onVerifyGroup: () => void;
  onVerifyModel: (modelId: string) => void;
}) {
  const distinctStatuses = new Set(group.variants.map((variant) => variant.status));
  const statusDivergent = distinctStatuses.size > 1;
  const hasDistinctErrors = new Set(
    group.variants.map((variant) => `${variant.errorCode ?? ""}|${variant.reason ?? ""}`)
  ).size > 1;
  const verifiedCount = group.variants.filter((variant) => variant.status === MODEL_CAPABILITY_STATUS.VERIFIED_AVAILABLE).length;
  const restrictedCount = group.variants.filter(isRestrictedModel).length;
  const discoveredCount = group.variants.filter((variant) => variant.status === MODEL_CAPABILITY_STATUS.DISCOVERED).length;
  const activeCircuitUntil = group.variants
    .map((variant) => (variant.openedUntil ? Date.parse(variant.openedUntil) : Number.NaN))
    .filter((millis) => Number.isFinite(millis) && millis > Date.now())
    .sort((left, right) => right - left)[0];
  const hasAnyOutcome = group.variants.some((variant) => Boolean(outcomes[variant.model]));
  const expanded = expandedOverride ?? (statusDivergent || hasDistinctErrors || Boolean(activeCircuitUntil) || hasAnyOutcome);
  const groupTestable = group.variants.some((variant) => testableModels.has(variant.model));
  const testingThisGroup = testingGroup || group.variants.some((variant) => variant.model === testingModel);
  const uniformStatus = statusDivergent ? null : group.variants[0].status;
  const latestVerifiedAt = group.variants
    .map((variant) => variant.lastVerifiedAt)
    .filter((value): value is string => Boolean(value))
    .sort((left, right) => Date.parse(right) - Date.parse(left))[0];
  const firstErrorVariant = group.variants.find((variant) => variant.errorCode || variant.reason)
    ?? (restrictedCount > 0 ? group.variants.find(isRestrictedModel) : undefined);
  const matchedProblem = firstErrorVariant
    ? findMatchingProblemForModels(
        currentProblems,
        group.variants.map((variant) => variant.model),
        group.modelId,
        group.variants.map((variant) => variant.errorCode)
      )
    : null;
  const errorPresentation = !statusDivergent && firstErrorVariant && (firstErrorVariant.errorCode || firstErrorVariant.reason || matchedProblem)
    ? resolveModelErrorPresentation(firstErrorVariant, matchedProblem, t)
    : null;
  const evidence = statusDivergent
    ? t("accounts:modelCapabilityVariantsSummary", {
        verified: verifiedCount,
        restricted: restrictedCount,
        discovered: discoveredCount
      })
    : latestVerifiedAt
      ? t("accounts:modelCapabilityLastVerified", { time: formatIsoTime(latestVerifiedAt) })
      : t("accounts:modelCapabilityAwaitingVerification");

  return (
    <div>
      <div className="grid gap-2 px-5 py-3.5 sm:grid-cols-[minmax(15rem,1fr)_minmax(14rem,1fr)_8rem_8rem] sm:items-center sm:gap-4 sm:px-6">
        <div className="min-w-0">
          <div className="truncate text-sm font-medium text-foreground" title={group.displayName}>{group.displayName}</div>
          <ModelIdCopy
            modelId={group.modelId}
            copyLabel={t("common:copyModelId")}
            copiedLabel={t("common:copied")}
            className="mt-1"
          />
          <div className="mt-1.5 flex flex-wrap items-center gap-1">
            {group.variants.map((variant) => {
              const effortLabel = effortLevelLabel(variant.effortVariant?.effort ?? "");
              return (
                <span
                  key={variant.model}
                  title={`${variant.model} · ${modelStatusLabel(variant.status, t)}`}
                  className="inline-flex items-center gap-1 rounded-full border border-border/70 bg-muted/40 px-2 py-0.5 text-[10px] font-medium text-muted-foreground"
                >
                  <span className={cn("size-1.5 rounded-full", modelStatusDotClass(variant.status))} />
                  {effortLabel}
                </span>
              );
            })}
            <button
              type="button"
              aria-expanded={expanded}
              onClick={() => onToggleExpanded(!expanded)}
              className="inline-flex items-center gap-0.5 rounded px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <ChevronDown className={cn("size-3 transition-transform", expanded && "rotate-180")} />
              <span>{t("accounts:modelCapabilityVariantsToggle", { count: group.variants.length })}</span>
            </button>
          </div>
        </div>
        <div className="min-w-0 text-xs leading-5 text-muted-foreground">
          {errorPresentation ? (
            <ModelErrorEvidenceBlock presentation={errorPresentation} t={t} />
          ) : (
            <div className="line-clamp-2" title={evidence}>{evidence}</div>
          )}
          {activeCircuitUntil ? (
            <div className="mt-1 text-[11px] font-medium text-amber-700 dark:text-amber-400">
              {t("accounts:modelCircuitUntil", { time: formatLocaleDateTime(activeCircuitUntil, { dateStyle: "medium", timeStyle: "medium" }) })}
            </div>
          ) : null}
        </div>
        <div className="flex justify-start sm:justify-end">
          {uniformStatus ? (
            <Badge tone={modelStatusTone(uniformStatus)}>{modelStatusLabel(uniformStatus, t)}</Badge>
          ) : (
            <Badge tone={restrictedCount > 0 ? "warning" : "neutral"}>
              {t("accounts:modelCapabilityStatusMixed")}
            </Badge>
          )}
        </div>
        <div className="flex justify-start sm:justify-end">
          <Button size="sm" variant="outline" className="h-8" disabled={disabled || !groupTestable} onClick={onVerifyGroup}>
            {testingThisGroup ? <LoaderCircle className="size-3.5 animate-spin" /> : <Play className="size-3.5" />}
            {groupProgress
              ? t("accounts:modelVerificationProgress", groupProgress)
              : testingThisGroup
                ? t("accounts:modelVerifying")
                : t("accounts:modelVerify")}
          </Button>
        </div>
      </div>
      {expanded ? (
        <div className="divide-y divide-border/50 border-t border-border/50 bg-muted/15">
          {group.variants.map((variant) => (
            <ModelCapabilityRow
              key={variant.model}
              model={variant}
              currentProblems={currentProblems}
              effortBadge={effortLevelLabel(variant.effortVariant?.effort ?? "")}
              outcome={outcomes[variant.model]}
              testing={testingModel === variant.model}
              testable={testableModels.has(variant.model)}
              disabled={disabled}
              nested
              t={t}
              onVerify={() => onVerifyModel(variant.model)}
            />
          ))}
        </div>
      ) : null}
    </div>
  );
}

function ModelCapabilityRow({ model, currentProblems, effortBadge, outcome, testing, testable, disabled, nested = false, t, onVerify }: {
  model: PartnerLlmAccountModelCapabilityView;
  currentProblems: PartnerLlmAccountProblem[];
  effortBadge?: string;
  outcome?: VerificationOutcome;
  testing: boolean;
  testable: boolean;
  disabled: boolean;
  nested?: boolean;
  t: Translate;
  onVerify: () => void;
}) {
  const matchedProblem = (model.errorCode || model.reason || isRestrictedModel(model))
    ? findMatchingProblemForModels(
        currentProblems,
        [model.model],
        model.effortVariant?.baseModel,
        [model.errorCode]
      )
    : null;
  const errorPresentation = (model.errorCode || model.reason || matchedProblem)
    ? resolveModelErrorPresentation(model, matchedProblem, t)
    : null;
  const evidence = model.lastVerifiedAt
    ? t("accounts:modelCapabilityLastVerified", { time: formatIsoTime(model.lastVerifiedAt) })
    : t("accounts:modelCapabilityAwaitingVerification");
  const openedUntilMillis = model.openedUntil ? Date.parse(model.openedUntil) : Number.NaN;
  const circuitActive = Number.isFinite(openedUntilMillis) && openedUntilMillis > Date.now();

  return (
    <div
      className={cn(
        "grid gap-2 px-5 py-3.5 sm:grid-cols-[minmax(15rem,1fr)_minmax(14rem,1fr)_8rem_8rem] sm:items-center sm:gap-4 sm:px-6",
        nested && "py-2.5 pl-8 sm:pl-10"
      )}
    >
      <div className="min-w-0">
        {nested ? (
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            {effortBadge ? (
              <Badge tone="neutral" className="px-2 py-0 text-[10px]">{effortBadge}</Badge>
            ) : null}
            <ModelIdCopy
              modelId={model.model}
              copyLabel={t("common:copyModelId")}
              copiedLabel={t("common:copied")}
              codeClassName="text-xs text-foreground"
            />
          </div>
        ) : (
          <>
            <div className="truncate text-sm font-medium text-foreground" title={model.displayName}>{model.displayName}</div>
            <ModelIdCopy
              modelId={model.model}
              copyLabel={t("common:copyModelId")}
              copiedLabel={t("common:copied")}
              className="mt-1"
            />
          </>
        )}
      </div>
      <div className="min-w-0 text-xs leading-5 text-muted-foreground">
        {errorPresentation ? (
          <ModelErrorEvidenceBlock presentation={errorPresentation} t={t} />
        ) : (
          <div className="line-clamp-2" title={evidence}>{evidence}</div>
        )}
        {circuitActive ? (
          <div className="mt-1 text-[11px] font-medium text-amber-700 dark:text-amber-400">
            {t("accounts:modelCircuitUntil", { time: formatLocaleDateTime(openedUntilMillis, { dateStyle: "medium", timeStyle: "medium" }) })}
          </div>
        ) : null}
        {outcome ? (
          <div className={cn("mt-1 flex items-start gap-1 text-[11px] font-medium", outcome.successful ? "text-emerald-700 dark:text-emerald-400" : "text-destructive")}>
            {outcome.successful ? <CheckCircle2 className="mt-0.5 size-3 shrink-0" /> : <XCircle className="mt-0.5 size-3 shrink-0" />}
            <span className="select-text whitespace-pre-wrap break-words">{outcome.message}</span>
          </div>
        ) : null}
      </div>
      <div className="flex justify-start sm:justify-end">
        <Badge tone={modelStatusTone(model.status)}>{modelStatusLabel(model.status, t)}</Badge>
      </div>
      <div className="flex justify-start sm:justify-end">
        <Button size="sm" variant="outline" className="h-8" disabled={disabled || !testable} onClick={onVerify}>
          {testing ? <LoaderCircle className="size-3.5 animate-spin" /> : <Play className="size-3.5" />}
          {testing ? t("accounts:modelVerifying") : t("accounts:modelVerify")}
        </Button>
      </div>
    </div>
  );
}

function ModelErrorEvidenceBlock({
  presentation,
  t
}: {
  presentation: ModelErrorPresentation;
  t: Translate;
}) {
  return (
    <div className="min-w-0 select-text space-y-1">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1 whitespace-pre-wrap break-words text-foreground/90">
          {presentation.headline}
        </div>
        <CopyTextButton
          text={presentation.copyText}
          copyLabel={t("common:copy")}
          copiedLabel={t("common:copied")}
          className="size-5"
        />
      </div>
      {presentation.rawReason ? (
        <div className="whitespace-pre-wrap break-words text-[11px] leading-4 text-muted-foreground">
          {presentation.rawReason}
        </div>
      ) : null}
      {presentation.problemMessage ? (
        <div className="whitespace-pre-wrap break-words font-mono text-[11px] leading-4 text-muted-foreground">
          {presentation.problemMessage}
        </div>
      ) : null}
      {presentation.errorCode || presentation.upstreamStatusCode != null || presentation.upstreamErrorCode ? (
        <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-[11px] text-muted-foreground">
          {presentation.errorCode ? (
            <code className="break-all rounded bg-muted/60 px-1 py-px font-mono text-[10px]">
              {presentation.errorCode}
            </code>
          ) : null}
          {presentation.upstreamStatusCode != null ? (
            <Badge
              tone={presentation.upstreamStatusCode >= 400 ? "danger" : "neutral"}
              className="px-1.5 py-0 font-mono text-[10px]"
            >
              HTTP {presentation.upstreamStatusCode}
            </Badge>
          ) : null}
          {presentation.upstreamErrorCode ? (
            <code className="break-all rounded bg-muted/60 px-1 py-px font-mono text-[10px] text-foreground/85">
              {presentation.upstreamErrorCode}
            </code>
          ) : null}
        </div>
      ) : null}
      {presentation.upstreamBody != null ? (
        <details className="mt-1 rounded border border-border/70 bg-muted/15">
          <summary className="flex cursor-pointer items-center justify-between gap-2 px-2 py-1 text-[11px] font-medium text-muted-foreground hover:text-foreground">
            <span>{t("accounts:upstreamBody")}</span>
            <CopyTextButton
              text={presentation.upstreamBody}
              copyLabel={t("common:copy")}
              copiedLabel={t("common:copied")}
              className="size-5"
            />
          </summary>
          <pre className="max-h-44 select-text overflow-y-auto border-t border-border/60 p-2 whitespace-pre-wrap break-all [overflow-wrap:anywhere] font-mono text-[11px] leading-4 text-foreground">
            {presentation.upstreamBody || t("accounts:noUpstreamBody")}
          </pre>
        </details>
      ) : null}
    </div>
  );
}

function isRestrictedModel(model: PartnerLlmAccountModelCapabilityView) {
  return model.status === MODEL_CAPABILITY_STATUS.RESTRICTED || model.status === MODEL_CAPABILITY_STATUS.UNAVAILABLE;
}

function capabilityCounts(models: PartnerLlmAccountModelCapabilityView[]) {
  return {
    total: models.length,
    verified: models.filter((model) => model.status === MODEL_CAPABILITY_STATUS.VERIFIED_AVAILABLE).length,
    restricted: models.filter(isRestrictedModel).length
  };
}

function matchesFilter(model: PartnerLlmAccountModelCapabilityView, filter: CapabilityFilter) {
  if (filter === CAPABILITY_FILTER.VERIFIED) return model.status === MODEL_CAPABILITY_STATUS.VERIFIED_AVAILABLE;
  if (filter === CAPABILITY_FILTER.RESTRICTED) return isRestrictedModel(model);
  if (filter === CAPABILITY_FILTER.DISCOVERED) return model.status === MODEL_CAPABILITY_STATUS.DISCOVERED;
  return true;
}

function capabilityFilters(t: Translate): Array<{ value: CapabilityFilter; label: string }> {
  return [
    { value: CAPABILITY_FILTER.ALL, label: t("accounts:modelCapabilitiesFilterAll") },
    { value: CAPABILITY_FILTER.VERIFIED, label: t("accounts:modelCapabilitiesFilterVerified") },
    { value: CAPABILITY_FILTER.RESTRICTED, label: t("accounts:modelCapabilitiesFilterRestricted") },
    { value: CAPABILITY_FILTER.DISCOVERED, label: t("accounts:modelCapabilitiesFilterDiscovered") }
  ];
}

function modelStatusTone(status: PartnerLlmAccountModelCapabilityView["status"]) {
  if (status === MODEL_CAPABILITY_STATUS.VERIFIED_AVAILABLE) return "success" as const;
  if (status === MODEL_CAPABILITY_STATUS.RESTRICTED) return "warning" as const;
  if (status === MODEL_CAPABILITY_STATUS.UNAVAILABLE) return "danger" as const;
  return "neutral" as const;
}

function modelStatusDotClass(status: PartnerLlmAccountModelCapabilityView["status"]) {
  if (status === MODEL_CAPABILITY_STATUS.VERIFIED_AVAILABLE) return "bg-emerald-500";
  if (status === MODEL_CAPABILITY_STATUS.RESTRICTED) return "bg-amber-500";
  if (status === MODEL_CAPABILITY_STATUS.UNAVAILABLE) return "bg-red-500";
  return "bg-muted-foreground/50";
}

function modelStatusLabel(status: PartnerLlmAccountModelCapabilityView["status"], t: Translate) {
  if (status === MODEL_CAPABILITY_STATUS.VERIFIED_AVAILABLE) return t("accounts:modelCapabilityStatusVerified");
  if (status === MODEL_CAPABILITY_STATUS.RESTRICTED) return t("accounts:modelCapabilityStatusRestricted");
  if (status === MODEL_CAPABILITY_STATUS.UNAVAILABLE) return t("accounts:modelCapabilityStatusUnavailable");
  return t("accounts:modelCapabilityStatusDiscovered");
}
