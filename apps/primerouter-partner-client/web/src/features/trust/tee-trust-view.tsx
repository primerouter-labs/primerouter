import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  ArrowUpRight,
  Boxes,
  Check,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Clock,
  Copy,
  GitCommitHorizontal,
  ListTree,
  Loader2,
  Monitor,
  RefreshCcw,
  ShieldCheck,
  ShieldOff,
  Terminal
} from "lucide-react";
import {
  saveTeeTrustPolicy,
  teeTrustReleaseHistory,
  teeTrustStatus,
  type CpaTrustPolicy,
  type TeeTrustPolicyUpdateRequest,
  type TeeTrustProfile,
  type TeeTrustStatus,
  type TrustReleaseHistoryKind,
  type TrustReleaseHistoryPage,
  type TrustReleaseHistoryPageItem,
  type TrustReleaseHistoryStatusFilter
} from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { Switch } from "../../components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import type { Translate } from "../../domain/llm-provider";
import { formatLocaleDateTime } from "../../i18n/format";

import {
  TEE_PROFILE_KIND,
  FILTER_ALL,
  TEE_REGISTRY_ERROR_CODE,
  TEE_TRUST_MODE,
  TEE_TRUST_PROFILE_STATE,
  TEE_TRUST_TAB,
  TRUST_RELEASE_HISTORY_KIND,
  TRUST_RELEASE_STATUS,
  type TeeTrustProfileState,
  type TeeTrustTab,
} from "../../constants/domain";
import { CpaReleaseInfoDialog, ReleaseInfoDialog, TeeTrustOverview, type StalePolicySummary } from "./TeeTrustOverview";

type Props = { t: Translate; onError: (error: unknown) => void };
type TrustState = TeeTrustProfileState;

type CpaDetailTarget = {
  sourceLabel: string;
  releaseId?: string | null;
  version: string;
  buildVersion?: string | null;
  status: string;
  gitCommit: string;
  binarySha256: string;
  timestampMs: number | null;
  timestampLabel: string;
  createdAtMs?: number | null;
  lastObservedAtUnix?: number | null;
  previousObservedSha256?: string | null;
};

const PAGE_SIZE_OPTIONS = [10, 20, 50] as const;

export function TeeTrustView({ t, onError }: Props) {
  const [activeTab, setActiveTab] = useState<TeeTrustTab>(TEE_TRUST_TAB.RUNTIME);
  const [status, setStatus] = useState<TeeTrustStatus | null>(null);
  const [statusBusy, setStatusBusy] = useState(false);
  const [clearingStale, setClearingStale] = useState(false);
  const [releaseInfoOpen, setReleaseInfoOpen] = useState(false);
  const [cpaReleaseInfoOpen, setCpaReleaseInfoOpen] = useState(false);
  const [selectedProfileId, setSelectedProfileId] = useState<string | null>(null);
  const [selectedCpaDetail, setSelectedCpaDetail] = useState<CpaDetailTarget | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const [historyKind, setHistoryKind] = useState<TrustReleaseHistoryKind>(TRUST_RELEASE_HISTORY_KIND.ALL);
  const [historyStatus, setHistoryStatus] = useState<TrustReleaseHistoryStatusFilter>("");
  const [historyPageNo, setHistoryPageNo] = useState(1);
  const [historyPageSize, setHistoryPageSize] = useState<number>(20);
  const [historyRefreshKey, setHistoryRefreshKey] = useState(0);
  const [historyPage, setHistoryPage] = useState<TrustReleaseHistoryPage | null>(null);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [selectedHistoryItem, setSelectedHistoryItem] = useState<TrustReleaseHistoryPageItem | null>(null);

  const refreshStatus = useCallback(async () => {
    setStatusBusy(true);
    try {
      setStatus(await teeTrustStatus());
    } catch (error) {
      onError(error);
    } finally {
      setStatusBusy(false);
    }
  }, [onError]);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus]);

  useEffect(() => {
    if (activeTab !== TEE_TRUST_TAB.HISTORY) return;
    let cancelled = false;
    setHistoryLoading(true);
    void teeTrustReleaseHistory({
      kind: historyKind,
      status: historyStatus,
      pageNo: historyPageNo,
      pageSize: historyPageSize
    })
      .then((page) => {
        if (!cancelled) setHistoryPage(page);
      })
      .catch((error) => {
        if (!cancelled) onError(error);
      })
      .finally(() => {
        if (!cancelled) setHistoryLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [activeTab, historyKind, historyStatus, historyPageNo, historyPageSize, historyRefreshKey, onError]);

  async function updatePolicy(update: TeeTrustPolicyUpdateRequest) {
    setStatusBusy(true);
    try {
      setStatus(await saveTeeTrustPolicy(update));
    } catch (error) {
      onError(error);
    } finally {
      setStatusBusy(false);
    }
  }

  async function copyValue(key: string, value: string) {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((current) => (current === key ? null : current));
      }, 1800);
    } catch (error) {
      onError(error);
    }
  }

  const registryVerified = status?.registry.verified === true;
  const trustAllTee = status?.policy.mode !== TEE_TRUST_MODE.MANUAL_ALLOWLIST;
  const trustAllCpa = status?.cpaPolicy?.mode !== TEE_TRUST_MODE.MANUAL_ALLOWLIST;
  const selectedProfile = status?.profiles.find((profile) => profile.id === selectedProfileId) ?? null;

  const activeCpaReleases = useMemo(
    () => (status?.cpaReleases ?? []).filter((item) => item.status.trim().toUpperCase() === TRUST_RELEASE_STATUS.ACTIVE),
    [status?.cpaReleases]
  );

  const cpaRuntime = status?.cpaRuntime ?? null;
  const activeCpaSha = cpaRuntime?.activeBinarySha256?.trim() || activeCpaReleases[0]?.binarySha256?.trim() || null;
  const observedCpaSha = cpaRuntime?.observedBinarySha256?.trim() || null;
  const activeCpaShaLower = activeCpaSha?.toLowerCase() ?? null;
  const observedCpaShaLower = observedCpaSha?.toLowerCase() ?? null;
  const cpaHasMismatch = Boolean(
    cpaRuntime?.hotSwapDetected ||
      (activeCpaShaLower && observedCpaShaLower && activeCpaShaLower !== observedCpaShaLower)
  );
  const cpaMatched = Boolean(
    activeCpaShaLower && observedCpaShaLower && activeCpaShaLower === observedCpaShaLower && !cpaRuntime?.hotSwapDetected
  );

  const activeCpaPrimaryRelease = useMemo(() => {
    if (!activeCpaShaLower) return activeCpaReleases[0] ?? null;
    return activeCpaReleases.find((item) => item.binarySha256.trim().toLowerCase() === activeCpaShaLower) ?? activeCpaReleases[0] ?? null;
  }, [activeCpaReleases, activeCpaShaLower]);

  const extraActiveCpaReleases = useMemo(() => {
    if (!activeCpaShaLower) return [];
    return activeCpaReleases.filter((item) => item.binarySha256.trim().toLowerCase() !== activeCpaShaLower);
  }, [activeCpaReleases, activeCpaShaLower]);

  const cpaReleaseCount = useMemo(() => {
    const shas = new Set<string>();
    for (const item of activeCpaReleases) {
      const sha = item.binarySha256.trim().toLowerCase();
      if (sha) shas.add(sha);
    }
    if (activeCpaShaLower) shas.add(activeCpaShaLower);
    if (observedCpaShaLower) shas.add(observedCpaShaLower);
    return shas.size;
  }, [activeCpaReleases, activeCpaShaLower, observedCpaShaLower]);

  const staleAnalysis = useMemo(() => {
    const empty: { summary: StalePolicySummary; validTeeIds: Set<string>; validCpaShas: Set<string>; checkTee: boolean; checkCpa: boolean } = {
      summary: { totalCount: 0, teeCount: 0, cpaCount: 0 },
      validTeeIds: new Set<string>(),
      validCpaShas: new Set<string>(),
      checkTee: false,
      checkCpa: false
    };
    if (!status) return empty;

    const checkTee = status.registry.verified === true;
    const validTeeIds = new Set(status.profiles.map((profile) => profile.id));
    const staleTeeIds = new Set<string>();
    if (checkTee) {
      for (const id of [...status.policy.trustedProfileIds, ...status.policy.blockedProfileIds]) {
        if (!validTeeIds.has(id)) staleTeeIds.add(id);
      }
    }

    const checkCpa = status.cpaRuntime?.available === true;
    const validCpaShas = new Set<string>();
    for (const release of activeCpaReleases) {
      const sha = release.binarySha256.trim().toLowerCase();
      if (sha) validCpaShas.add(sha);
    }
    if (activeCpaShaLower) validCpaShas.add(activeCpaShaLower);
    if (observedCpaShaLower) validCpaShas.add(observedCpaShaLower);

    const staleCpaShas = new Set<string>();
    if (checkCpa) {
      for (const sha of [...status.cpaPolicy.trustedCpaSha256s, ...status.cpaPolicy.blockedCpaSha256s]) {
        const normalized = sha.trim().toLowerCase();
        if (normalized && !validCpaShas.has(normalized)) staleCpaShas.add(normalized);
      }
    }

    return {
      summary: {
        totalCount: staleTeeIds.size + staleCpaShas.size,
        teeCount: staleTeeIds.size,
        cpaCount: staleCpaShas.size
      },
      validTeeIds,
      validCpaShas,
      checkTee,
      checkCpa
    };
  }, [status, activeCpaReleases, activeCpaShaLower, observedCpaShaLower]);

  async function clearStaleRules() {
    if (!status || staleAnalysis.summary.totalCount === 0) return;
    setClearingStale(true);
    try {
      const update: TeeTrustPolicyUpdateRequest = {};
      if (staleAnalysis.checkTee && staleAnalysis.summary.teeCount > 0) {
        update.policy = {
          ...status.policy,
          trustedProfileIds: status.policy.trustedProfileIds.filter((id) => staleAnalysis.validTeeIds.has(id)),
          blockedProfileIds: status.policy.blockedProfileIds.filter((id) => staleAnalysis.validTeeIds.has(id))
        };
      }
      if (staleAnalysis.checkCpa && staleAnalysis.summary.cpaCount > 0) {
        update.cpaPolicy = {
          ...status.cpaPolicy,
          trustedCpaSha256s: status.cpaPolicy.trustedCpaSha256s.filter((sha) =>
            staleAnalysis.validCpaShas.has(sha.trim().toLowerCase())
          ),
          blockedCpaSha256s: status.cpaPolicy.blockedCpaSha256s.filter((sha) =>
            staleAnalysis.validCpaShas.has(sha.trim().toLowerCase())
          )
        };
      }
      await updatePolicy(update);
    } finally {
      setClearingStale(false);
    }
  }

  function handleRefresh() {
    if (activeTab === TEE_TRUST_TAB.HISTORY) {
      setHistoryRefreshKey((value) => value + 1);
    } else {
      void refreshStatus();
    }
  }

  const cpaAlignmentBadge = useMemo(() => {
    const effectiveState = cpaRuntime?.state ?? null;
    if (effectiveState === TEE_TRUST_PROFILE_STATE.BLOCKED) {
      return {
        toneClass: "bg-destructive/10 text-destructive",
        icon: ShieldOff,
        label: t("trust:cpaAlignmentBlocked")
      };
    }
    if (cpaHasMismatch) {
      return {
        toneClass: "bg-amber-500/15 text-amber-700 dark:text-amber-400",
        icon: AlertTriangle,
        label: t("trust:cpaAlignmentChanged")
      };
    }
    if (cpaMatched) {
      return {
        toneClass: "bg-emerald-500/10 text-emerald-700 dark:text-emerald-400",
        icon: CheckCircle2,
        label: t("trust:cpaAlignmentMatched")
      };
    }
    if (activeCpaSha && !observedCpaSha) {
      return {
        toneClass: "bg-muted text-muted-foreground",
        icon: Clock,
        label: t("trust:cpaAlignmentAwaiting")
      };
    }
    if (!activeCpaSha && observedCpaSha) {
      return {
        toneClass: "bg-amber-500/15 text-amber-700 dark:text-amber-400",
        icon: Boxes,
        label: t("trust:cpaAlignmentObservedOnly")
      };
    }
    return {
      toneClass: "bg-muted text-muted-foreground",
      icon: Boxes,
      label: t("trust:cpaAlignmentUnavailable")
    };
  }, [cpaRuntime?.state, cpaHasMismatch, cpaMatched, activeCpaSha, observedCpaSha, t]);

  const CpaAlignmentIcon = cpaAlignmentBadge.icon;
  const activeTabBusy = activeTab === TEE_TRUST_TAB.HISTORY ? historyLoading : statusBusy;

  const historyTotal = historyPage?.total ?? 0;
  const historyTotalPages = Math.max(1, historyPage?.totalPages ?? 1);
  const historyRangeFrom = historyTotal === 0 ? 0 : (historyPageNo - 1) * historyPageSize + 1;
  const historyRangeTo = historyTotal === 0 ? 0 : Math.min(historyTotal, historyPageNo * historyPageSize);

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border/70 bg-card shadow-sm">
      <TeeTrustOverview
        status={status}
        busy={activeTabBusy}
        activeTab={activeTab}
        onTabChange={setActiveTab}
        staleSummary={staleAnalysis.summary}
        clearingStale={clearingStale}
        onClearStaleRules={() => void clearStaleRules()}
        t={(key, options) => t(`trust:${key}`, options)}
        onRefresh={handleRefresh}
      />

      {activeTab === TEE_TRUST_TAB.RUNTIME ? (
        <div className="min-h-0 flex-1 overflow-y-auto">
          {!status && statusBusy ? (
            <div className="grid place-items-center py-20">
              <Loader2 className="size-6 animate-spin text-muted-foreground" />
            </div>
          ) : (
            <div className="space-y-5 p-5">
              {/* Worker TEE Runtime Card */}
              <section className="overflow-hidden rounded-lg border bg-background/50">
                <div className="flex items-start justify-between gap-4 border-b bg-card px-4 py-3.5">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <ShieldCheck className="size-4 shrink-0 text-muted-foreground" />
                      <h3 className="text-sm font-semibold">{t("trust:workerTeeSectionTitle")}</h3>
                      <span
                        className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium ${
                          registryVerified
                            ? "bg-emerald-500/10 text-emerald-700 dark:text-emerald-400"
                            : "bg-muted text-muted-foreground"
                        }`}
                      >
                        {!status && statusBusy ? (
                          <Loader2 className="size-3 animate-spin" />
                        ) : registryVerified ? (
                          <CheckCircle2 className="size-3" />
                        ) : (
                          <ShieldOff className="size-3" />
                        )}
                        {t(
                          !status && statusBusy
                            ? "trust:overviewLoading"
                            : registryVerified
                              ? "trust:overviewSignatureVerified"
                              : "trust:registryUnverified"
                        )}
                      </span>
                    </div>
                    <p className="mt-1 text-xs leading-5 text-muted-foreground">
                      {t(trustAllTee ? "trust:overviewAutomatic" : "trust:overviewManual")}
                    </p>
                  </div>
                  <Switch
                    id="tee-trust-all"
                    disabled={statusBusy || !status || !registryVerified}
                    checked={trustAllTee}
                    aria-label={t("trust:trustAll")}
                    onCheckedChange={(checked) =>
                      status &&
                      void updatePolicy({
                        policy: {
                          ...status.policy,
                          mode: checked ? TEE_TRUST_MODE.TRUST_REGISTRY_ALL : TEE_TRUST_MODE.MANUAL_ALLOWLIST
                        }
                      })
                    }
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/20 px-4 py-2 text-xs text-muted-foreground">
                  <div className="flex flex-wrap items-center gap-3">
                    {status ? (
                      <>
                        <span>{t("trust:overviewEnvironmentCount", { count: status.registry.profileCount })}</span>
                        <span className="text-border">·</span>
                        <span>{t("trust:freshness", { seconds: status.attestationMaxAgeSeconds })}</span>
                      </>
                    ) : null}
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-6 gap-1 px-1.5 text-xs text-muted-foreground shadow-none hover:text-foreground"
                    disabled={!status}
                    onClick={() => setReleaseInfoOpen(true)}
                  >
                    {t("trust:overviewRelease")}
                    <ArrowUpRight className="size-3" />
                  </Button>
                </div>

                {status && !registryVerified ? (
                  <RegistryUnavailableState status={status} busy={statusBusy} t={t} onRefresh={refreshStatus} />
                ) : status?.profiles.length ? (
                  <ul className="divide-y" aria-label={t("trust:environmentList")}>
                    {status.profiles.map((profile) => {
                      const name = profile.teeProfile === TEE_PROFILE_KIND.SEV_SNP ? profile.teeProfileLabel : t("trust:localEnvironment");
                      return (
                        <li
                          key={profile.id}
                          className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-5"
                        >
                          <div className="flex min-w-0 items-start gap-3">
                            <span className="mt-0.5 text-muted-foreground">
                              {profile.teeProfile === TEE_PROFILE_KIND.SEV_SNP ? <ShieldCheck className="size-4" /> : <Monitor className="size-4" />}
                            </span>
                            <div className="min-w-0">
                              <div className="flex flex-wrap items-center gap-2">
                                <span className="text-sm font-medium">{name}</span>
                                <Badge tone="neutral" className="font-mono text-[11px]">
                                  {profile.attestedWorkerVersion || "—"}
                                </Badge>
                                {profile.gitCommit ? (
                                  <CopyChip
                                    value={profile.gitCommit}
                                    display={profile.gitCommit.slice(0, 10)}
                                    copied={copiedKey === `worker-commit-${profile.id}`}
                                    icon={<GitCommitHorizontal className="size-3" />}
                                    onCopy={() => void copyValue(`worker-commit-${profile.id}`, profile.gitCommit!)}
                                  />
                                ) : null}
                              </div>
                              <p className="mt-1 text-xs leading-5 text-muted-foreground">
                                {profile.teeProfile === TEE_PROFILE_KIND.SEV_SNP ? profile.evidenceFormatLabel : t("trust:localEvidence")}
                                <span className="mx-2 text-border">·</span>
                                {t("trust:identityClaimCount", { count: profile.claimCount })}
                              </p>
                            </div>
                          </div>
                          <div className="flex shrink-0 flex-wrap items-center gap-4 pl-7 sm:pl-0">
                            <Button
                              size="sm"
                              variant="ghost"
                              className="h-8 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                              onClick={() => setSelectedProfileId(profile.id)}
                            >
                              <ListTree className="size-3.5" />
                              {t("trust:claimsAndBuild")}
                            </Button>
                            <div className="flex items-center gap-3 border-l pl-4">
                              <span className={`text-xs ${stateColor(profile.state)}`}>{t(`trust:state.${profile.state}`)}</span>
                              <Switch
                                disabled={statusBusy || !registryVerified}
                                checked={profile.state === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                aria-label={t("trust:allowEnvironment", { name, version: profile.attestedWorkerVersion })}
                                onCheckedChange={(checked) => void toggleProfile(status, profile, checked, updatePolicy)}
                              />
                            </div>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                ) : (
                  <div className="px-6 py-10 text-center text-sm text-muted-foreground">{t("trust:empty")}</div>
                )}
              </section>

              {/* CPA Sidecar Runtime Card (Symmetric with Worker TEE) */}
              <section className="overflow-hidden rounded-lg border bg-background/50">
                <div className="flex items-start justify-between gap-4 border-b bg-card px-4 py-3.5">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <Boxes className="size-4 shrink-0 text-muted-foreground" />
                      <h3 className="text-sm font-semibold">{t("trust:cpaSectionTitle")}</h3>
                      <span
                        className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium ${cpaAlignmentBadge.toneClass}`}
                      >
                        <CpaAlignmentIcon className="size-3" />
                        {cpaAlignmentBadge.label}
                      </span>
                    </div>
                    <p className="mt-1 text-xs leading-5 text-muted-foreground">
                      {t(trustAllCpa ? "trust:cpaOverviewAutomatic" : "trust:cpaOverviewManual")}
                    </p>
                  </div>
                  <Switch
                    id="cpa-trust-all"
                    disabled={statusBusy || !status}
                    checked={trustAllCpa}
                    aria-label={t("trust:cpaTrustAll")}
                    onCheckedChange={(checked) =>
                      status &&
                      void updatePolicy({
                        cpaPolicy: {
                          ...status.cpaPolicy,
                          mode: checked ? TEE_TRUST_MODE.TRUST_REGISTRY_ALL : TEE_TRUST_MODE.MANUAL_ALLOWLIST
                        }
                      })
                    }
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/20 px-4 py-2 text-xs text-muted-foreground">
                  <div className="flex flex-wrap items-center gap-3">
                    {status ? (
                      <>
                        <span>{t("trust:cpaReleaseCount", { count: cpaReleaseCount })}</span>
                        <span className="text-border">·</span>
                        <span>{t("trust:cpaAttestationMethod")}</span>
                        <span className="text-border">·</span>
                        {cpaRuntime?.lastObservedAtUnix ? (
                          <span className="tabular-nums">
                            {t("trust:cpaLastObservedAt", { time: formatMillis(cpaRuntime.lastObservedAtUnix * 1000) })}
                          </span>
                        ) : (
                          <span>{t("trust:cpaNotObservedYet")}</span>
                        )}
                      </>
                    ) : null}
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-6 gap-1 px-1.5 text-xs text-muted-foreground shadow-none hover:text-foreground"
                    disabled={!status}
                    onClick={() => setCpaReleaseInfoOpen(true)}
                  >
                    {t("trust:overviewRelease")}
                    <ArrowUpRight className="size-3" />
                  </Button>
                </div>

                {cpaHasMismatch && status ? (
                  <div className="space-y-3 p-4">
                    <p className="text-xs leading-5 text-muted-foreground">{t("trust:cpaDiffNotice")}</p>
                    <div className="grid gap-4 md:grid-cols-2">
                      {/* Left: Platform Active Release */}
                      <CpaDiffColumn
                        title={t("trust:cpaActiveRelease")}
                        badgeTone="active"
                        badgeLabel={t("trust:releaseStatus.ACTIVE")}
                        version={cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || "—"}
                        gitCommit={cpaRuntime?.activeGitCommit || activeCpaPrimaryRelease?.gitCommit || ""}
                        sha256={activeCpaSha}
                        timestampText={
                          cpaRuntime?.activatedAtUnixMillis
                            ? t("trust:cpaActivatedAt", { time: formatMillis(cpaRuntime.activatedAtUnixMillis) })
                            : null
                        }
                        trustState={activeCpaSha ? cpaTrustStateForSha(status.cpaPolicy, activeCpaSha) : null}
                        busy={statusBusy}
                        copiedKey={copiedKey}
                        keyPrefix="cpa-diff-active"
                        onCopy={copyValue}
                        onInspect={() =>
                          activeCpaSha &&
                          setSelectedCpaDetail({
                            sourceLabel: t("trust:cpaActiveRelease"),
                            releaseId: activeCpaPrimaryRelease?.releaseId ?? null,
                            version: cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || "—",
                            buildVersion: cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || null,
                            status: TRUST_RELEASE_STATUS.ACTIVE,
                            gitCommit: cpaRuntime?.activeGitCommit || activeCpaPrimaryRelease?.gitCommit || "",
                            binarySha256: activeCpaSha,
                            timestampMs: cpaRuntime?.activatedAtUnixMillis ?? activeCpaPrimaryRelease?.activatedAtUnixMillis ?? null,
                            timestampLabel: t("trust:historyPublishedAtLabel"),
                            createdAtMs: activeCpaPrimaryRelease?.createdAtUnixMillis ?? null,
                            lastObservedAtUnix: null
                          })
                        }
                        onToggle={(checked) =>
                          activeCpaSha && void toggleCpaRelease(status, activeCpaSha, checked, updatePolicy)
                        }
                        t={t}
                      />

                      {/* Right: Observed Worker Runtime */}
                      <CpaDiffColumn
                        title={t("trust:cpaObservedRuntime")}
                        badgeTone="changed"
                        badgeLabel={t("trust:cpaAlignmentChanged")}
                        version={cpaRuntime?.observedVersion || t("trust:observedVersionFallback")}
                        gitCommit={cpaRuntime?.observedGitCommit || ""}
                        sha256={observedCpaSha}
                        timestampText={
                          cpaRuntime?.lastObservedAtUnix
                            ? t("trust:cpaLastObservedAt", { time: formatMillis(cpaRuntime.lastObservedAtUnix * 1000) })
                            : null
                        }
                        previousSha256={cpaRuntime?.previousObservedBinarySha256}
                        trustState={observedCpaSha ? cpaTrustStateForSha(status.cpaPolicy, observedCpaSha) : null}
                        busy={statusBusy}
                        copiedKey={copiedKey}
                        keyPrefix="cpa-diff-observed"
                        highlightAmber
                        onCopy={copyValue}
                        onInspect={() =>
                          observedCpaSha &&
                          setSelectedCpaDetail({
                            sourceLabel: t("trust:cpaObservedRuntime"),
                            releaseId: null,
                            version: cpaRuntime?.observedVersion || t("trust:observedVersionFallback"),
                            buildVersion: cpaRuntime?.observedVersion || null,
                            status: TRUST_RELEASE_STATUS.OBSERVED,
                            gitCommit: cpaRuntime?.observedGitCommit || "",
                            binarySha256: observedCpaSha,
                            timestampMs: cpaRuntime?.lastObservedAtUnix ? cpaRuntime.lastObservedAtUnix * 1000 : null,
                            timestampLabel: t("trust:cpaObservedRuntime"),
                            createdAtMs: null,
                            lastObservedAtUnix: cpaRuntime?.lastObservedAtUnix ?? null,
                            previousObservedSha256: cpaRuntime?.previousObservedBinarySha256
                          })
                        }
                        onToggle={(checked) =>
                          observedCpaSha && void toggleCpaRelease(status, observedCpaSha, checked, updatePolicy)
                        }
                        t={t}
                      />
                    </div>
                  </div>
                ) : (activeCpaSha || observedCpaSha) && status ? (
                  <ul className="divide-y">
                    {(() => {
                      const primarySha = activeCpaSha || observedCpaSha!;
                      const isActive = Boolean(activeCpaSha);
                      const primaryVersion = isActive
                        ? cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || "—"
                        : cpaRuntime?.observedVersion || t("trust:observedVersionFallback");
                      const primaryCommit = isActive
                        ? cpaRuntime?.activeGitCommit || activeCpaPrimaryRelease?.gitCommit || ""
                        : cpaRuntime?.observedGitCommit || "";
                      const primaryState = cpaTrustStateForSha(status.cpaPolicy, primarySha);
                      const activatedAtMs = cpaRuntime?.activatedAtUnixMillis ?? activeCpaPrimaryRelease?.activatedAtUnixMillis ?? null;
                      return (
                        <li className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-5">
                          <div className="flex min-w-0 items-start gap-3">
                            <span className="mt-0.5 text-muted-foreground">
                              <Boxes className="size-4" />
                            </span>
                            <div className="min-w-0">
                              <div className="flex flex-wrap items-center gap-2">
                                <span className="text-sm font-medium">{primaryVersion}</span>
                                <LifecycleStatusBadge status={isActive ? TRUST_RELEASE_STATUS.ACTIVE : TRUST_RELEASE_STATUS.OBSERVED} t={t} />
                                {primaryCommit ? (
                                  <CopyChip
                                    value={primaryCommit}
                                    display={primaryCommit.slice(0, 10)}
                                    copied={copiedKey === `cpa-commit-${primarySha}`}
                                    icon={<GitCommitHorizontal className="size-3" />}
                                    onCopy={() => void copyValue(`cpa-commit-${primarySha}`, primaryCommit)}
                                  />
                                ) : null}
                                <CopyChip
                                  value={primarySha}
                                  display={shortDigest(primarySha)}
                                  copied={copiedKey === `cpa-sha-${primarySha}`}
                                  onCopy={() => void copyValue(`cpa-sha-${primarySha}`, primarySha)}
                                />
                              </div>
                              <p className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs leading-5 text-muted-foreground">
                                {cpaMatched ? (
                                  <span className="inline-flex items-center gap-1 text-emerald-700 dark:text-emerald-400">
                                    <CheckCircle2 className="size-3" />
                                    {t("trust:cpaRuntimeVerifiedMatch")}
                                  </span>
                                ) : isActive ? (
                                  <span className="inline-flex items-center gap-1">
                                    <Clock className="size-3" />
                                    {t("trust:cpaAwaitingObservationNote")}
                                  </span>
                                ) : (
                                  <span>{t("trust:cpaObservedRuntime")}</span>
                                )}
                                {activatedAtMs ? (
                                  <>
                                    <span className="text-border">·</span>
                                    <span className="tabular-nums">
                                      {t("trust:cpaActivatedAt", { time: formatMillis(activatedAtMs) })}
                                    </span>
                                  </>
                                ) : null}
                              </p>
                            </div>
                          </div>
                          <div className="flex shrink-0 flex-wrap items-center gap-4 pl-7 sm:pl-0">
                            <Button
                              size="sm"
                              variant="ghost"
                              className="h-8 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                              onClick={() =>
                                setSelectedCpaDetail({
                                  sourceLabel: isActive ? t("trust:cpaActiveRelease") : t("trust:cpaObservedRuntime"),
                                  releaseId: isActive ? activeCpaPrimaryRelease?.releaseId ?? null : null,
                                  version: primaryVersion,
                                  buildVersion: isActive
                                    ? cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || null
                                    : cpaRuntime?.observedVersion || null,
                                  status: isActive ? TRUST_RELEASE_STATUS.ACTIVE : TRUST_RELEASE_STATUS.OBSERVED,
                                  gitCommit: primaryCommit,
                                  binarySha256: primarySha,
                                  timestampMs: isActive
                                    ? activatedAtMs
                                    : cpaRuntime?.lastObservedAtUnix
                                      ? cpaRuntime.lastObservedAtUnix * 1000
                                      : null,
                                  timestampLabel: isActive ? t("trust:historyPublishedAtLabel") : t("trust:cpaObservedRuntime"),
                                  createdAtMs: isActive ? activeCpaPrimaryRelease?.createdAtUnixMillis ?? null : null,
                                  lastObservedAtUnix: cpaRuntime?.lastObservedAtUnix ?? null
                                })
                              }
                            >
                              <Terminal className="size-3.5" />
                              {t("trust:cpaBuildAndRepro")}
                            </Button>
                            <div className="flex items-center gap-3 border-l pl-4">
                              <span className={`text-xs ${stateColor(primaryState)}`}>{t(`trust:state.${primaryState}`)}</span>
                              <Switch
                                disabled={statusBusy}
                                checked={primaryState === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                aria-label={t("trust:allowCpaVersion", { version: primaryVersion })}
                                onCheckedChange={(checked) => void toggleCpaRelease(status, primarySha, checked, updatePolicy)}
                              />
                            </div>
                          </div>
                        </li>
                      );
                    })()}

                    {extraActiveCpaReleases.map((item) => {
                      const itemState = item.state ?? cpaTrustStateForSha(status.cpaPolicy, item.binarySha256);
                      return (
                        <li
                          key={`${item.releaseId}-${item.binarySha256}`}
                          className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-5"
                        >
                          <div className="flex min-w-0 items-start gap-3">
                            <span className="mt-0.5 text-muted-foreground">
                              <Boxes className="size-4" />
                            </span>
                            <div className="min-w-0">
                              <div className="flex flex-wrap items-center gap-2">
                                <span className="text-sm font-medium">{item.version}</span>
                                <LifecycleStatusBadge status={item.status} t={t} />
                                {item.gitCommit ? (
                                  <CopyChip
                                    value={item.gitCommit}
                                    display={item.gitCommit.slice(0, 10)}
                                    copied={copiedKey === `cpa-commit-${item.binarySha256}`}
                                    icon={<GitCommitHorizontal className="size-3" />}
                                    onCopy={() => void copyValue(`cpa-commit-${item.binarySha256}`, item.gitCommit)}
                                  />
                                ) : null}
                                <CopyChip
                                  value={item.binarySha256}
                                  display={shortDigest(item.binarySha256)}
                                  copied={copiedKey === `cpa-sha-${item.binarySha256}`}
                                  onCopy={() => void copyValue(`cpa-sha-${item.binarySha256}`, item.binarySha256)}
                                />
                              </div>
                            </div>
                          </div>
                          <div className="flex shrink-0 flex-wrap items-center gap-4 pl-7 sm:pl-0">
                            <Button
                              size="sm"
                              variant="ghost"
                              className="h-8 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                              onClick={() =>
                                setSelectedCpaDetail({
                                  sourceLabel: t("trust:cpaActiveRelease"),
                                  releaseId: item.releaseId,
                                  version: item.version,
                                  buildVersion: item.version,
                                  status: item.status,
                                  gitCommit: item.gitCommit,
                                  binarySha256: item.binarySha256,
                                  timestampMs: item.activatedAtUnixMillis ?? item.createdAtUnixMillis,
                                  timestampLabel: t("trust:historyPublishedAtLabel"),
                                  createdAtMs: item.createdAtUnixMillis,
                                  lastObservedAtUnix: null
                                })
                              }
                            >
                              <Terminal className="size-3.5" />
                              {t("trust:cpaBuildAndRepro")}
                            </Button>
                            <div className="flex items-center gap-3 border-l pl-4">
                              <span className={`text-xs ${stateColor(itemState)}`}>{t(`trust:state.${itemState}`)}</span>
                              <Switch
                                disabled={statusBusy}
                                checked={itemState === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                aria-label={t("trust:allowCpaVersion", { version: item.version })}
                                onCheckedChange={(checked) =>
                                  void toggleCpaRelease(status, item.binarySha256, checked, updatePolicy)
                                }
                              />
                            </div>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                ) : (
                  <div className="px-6 py-10 text-center text-xs text-muted-foreground">{t("trust:cpaEmpty")}</div>
                )}
              </section>
            </div>
          )}
        </div>
      ) : (
        /* Tab 2: Release History (Lazy Loaded + Real Backend Pagination) */
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex flex-wrap items-center justify-between gap-3 border-b bg-muted/15 px-5 py-3">
            <div className="flex flex-wrap items-center gap-2.5">
              <div className="flex items-center gap-0.5 rounded-md border bg-background p-0.5 text-xs">
                {([
                  TRUST_RELEASE_HISTORY_KIND.ALL,
                  TRUST_RELEASE_HISTORY_KIND.TEE,
                  TRUST_RELEASE_HISTORY_KIND.CPA
                ] as const).map((kind) => (
                  <button
                    key={kind}
                    type="button"
                    onClick={() => {
                      setHistoryKind(kind);
                      setHistoryPageNo(1);
                    }}
                    className={`rounded px-2.5 py-1 font-medium transition-colors ${
                      historyKind === kind
                        ? "bg-primary text-primary-foreground"
                        : "text-muted-foreground hover:text-foreground"
                    }`}
                  >
                    {t(`trust:timelineFilter.${kind}`)}
                  </button>
                ))}
              </div>

              <div className="flex items-center gap-0.5 rounded-md border bg-background p-0.5 text-xs">
                {(
                  [
                    { value: "", labelKey: "trust:historyStatusFilter.all" },
                    { value: TRUST_RELEASE_STATUS.ACTIVE, labelKey: "trust:historyStatusFilter.ACTIVE" },
                    { value: TRUST_RELEASE_STATUS.RETIRED, labelKey: "trust:historyStatusFilter.RETIRED" }
                  ] as const
                ).map((option) => (
                  <button
                    key={option.value || FILTER_ALL}
                    type="button"
                    onClick={() => {
                      setHistoryStatus(option.value);
                      setHistoryPageNo(1);
                    }}
                    className={`rounded px-2.5 py-1 font-medium transition-colors ${
                      historyStatus === option.value
                        ? "bg-secondary text-secondary-foreground"
                        : "text-muted-foreground hover:text-foreground"
                    }`}
                  >
                    {t(option.labelKey)}
                  </button>
                ))}
              </div>
            </div>

            <Badge tone="neutral" className="tabular-nums text-[11px]">
              {t("trust:historyTotalCount", { count: historyTotal })}
            </Badge>
          </div>

          <div className="min-h-0 flex-1 overflow-auto">
            {historyLoading && !historyPage ? (
              <div className="grid place-items-center py-20">
                <Loader2 className="size-6 animate-spin text-muted-foreground" />
              </div>
            ) : historyPage?.items.length ? (
              <div className={historyLoading ? "opacity-60 transition-opacity" : undefined}>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead className="pl-5">{t("trust:historyColRelease")}</TableHead>
                      <TableHead>{t("trust:historyColStatus")}</TableHead>
                      <TableHead>{t("trust:historyColCommit")}</TableHead>
                      <TableHead>{t("trust:historyColDigest")}</TableHead>
                      <TableHead>{t("trust:historyColTime")}</TableHead>
                      <TableHead className="pr-5 text-right">{t("trust:historyColActions")}</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {historyPage.items.map((item) => {
                      const isTee = item.kind.toLowerCase() === TRUST_RELEASE_HISTORY_KIND.TEE;
                      const rowKey = `${item.kind}-${item.releaseId}-${item.releaseSequence ?? "0"}-${item.digest}`;
                      const commit = item.gitCommit?.trim() || "";
                      const buildCommand = isTee ? workerBuildCommand(commit) : cpaBuildCommand(commit, item.version);
                      const digestLabel = isTee ? t("trust:bundleSha256Label") : t("trust:binarySha256Label");
                      return (
                        <TableRow key={rowKey}>
                          <TableCell className="pl-5">
                            <div className="flex flex-wrap items-center gap-2">
                              <Badge tone={isTee ? "success" : "neutral"} className="text-[11px]">
                                {isTee
                                  ? item.releaseSequence != null
                                    ? `${t("trust:timelineKindTee")} #${item.releaseSequence}`
                                    : t("trust:timelineKindTee")
                                  : t("trust:timelineKindCpa")}
                              </Badge>
                              <span className="font-mono text-xs font-medium text-foreground">{item.version || "—"}</span>
                            </div>
                          </TableCell>
                          <TableCell>
                            <LifecycleStatusBadge status={item.status} t={t} />
                          </TableCell>
                          <TableCell>
                            {commit ? (
                              <CopyChip
                                value={commit}
                                display={commit.slice(0, 10)}
                                copied={copiedKey === `hist-commit-${rowKey}`}
                                icon={<GitCommitHorizontal className="size-3" />}
                                onCopy={() => void copyValue(`hist-commit-${rowKey}`, commit)}
                              />
                            ) : (
                              <span className="font-mono text-xs text-muted-foreground">—</span>
                            )}
                          </TableCell>
                          <TableCell>
                            <div className="space-y-0.5">
                              <div className="text-[10px] text-muted-foreground">{digestLabel}</div>
                              <CopyChip
                                value={item.digest}
                                display={shortDigest(item.digest)}
                                copied={copiedKey === `hist-sha-${rowKey}`}
                                onCopy={() => void copyValue(`hist-sha-${rowKey}`, item.digest)}
                              />
                            </div>
                          </TableCell>
                          <TableCell className="whitespace-nowrap text-xs tabular-nums text-muted-foreground">
                            {formatMillis(item.timestampUnixMillis)}
                          </TableCell>
                          <TableCell className="pr-5 text-right">
                            <div className="inline-flex items-center justify-end gap-1">
                              <Button
                                size="sm"
                                variant="ghost"
                                className="h-7 gap-1 px-2 text-xs text-muted-foreground shadow-none"
                                onClick={() => void copyValue(`hist-cmd-${rowKey}`, buildCommand)}
                              >
                                {copiedKey === `hist-cmd-${rowKey}` ? (
                                  <Check className="size-3 text-emerald-600" />
                                ) : (
                                  <Copy className="size-3" />
                                )}
                                {t(copiedKey === `hist-cmd-${rowKey}` ? "trust:copied" : "trust:copyVerifyCommand")}
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                className="h-7 gap-1 px-2 text-xs text-muted-foreground shadow-none"
                                onClick={() => setSelectedHistoryItem(item)}
                              >
                                <Terminal className="size-3" />
                                {t("trust:historyReproDetails")}
                              </Button>
                            </div>
                          </TableCell>
                        </TableRow>
                      );
                    })}
                  </TableBody>
                </Table>
              </div>
            ) : (
              <div className="grid min-h-56 place-items-center px-6 py-12 text-center text-xs text-muted-foreground">
                {t("trust:releaseTimelineEmpty")}
              </div>
            )}
          </div>

          {/* Pagination Footer */}
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-t bg-card px-5 py-2.5 text-xs">
            <span className="tabular-nums text-muted-foreground">
              {historyTotal > 0
                ? t("trust:paginationRange", { from: historyRangeFrom, to: historyRangeTo, total: historyTotal })
                : t("trust:paginationEmpty")}
            </span>

            <div className="flex flex-wrap items-center gap-3">
              <div className="flex items-center gap-1.5">
                <Select
                  value={String(historyPageSize)}
                  onValueChange={(value) => {
                    const nextSize = Number(value);
                    if (Number.isFinite(nextSize) && nextSize > 0) {
                      setHistoryPageSize(nextSize);
                      setHistoryPageNo(1);
                    }
                  }}
                >
                  <SelectTrigger
                    aria-label={t("trust:paginationPageSizeLabel")}
                    className="h-7 w-auto min-w-[6.5rem] gap-1.5 px-2.5 text-xs shadow-none"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {PAGE_SIZE_OPTIONS.map((size) => (
                      <SelectItem key={size} value={String(size)} className="text-xs">
                        {t("trust:paginationPageSize", { size })}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              <span className="tabular-nums text-muted-foreground">
                {t("trust:paginationPage", { page: historyPageNo, pages: historyTotalPages })}
              </span>

              <div className="flex items-center gap-1">
                <Button
                  size="sm"
                  variant="outline"
                  className="h-7 gap-1 px-2 text-xs shadow-none"
                  disabled={historyPageNo <= 1 || historyLoading}
                  onClick={() => setHistoryPageNo((page) => Math.max(1, page - 1))}
                >
                  <ChevronLeft className="size-3.5" />
                  {t("common:previous")}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="h-7 gap-1 px-2 text-xs shadow-none"
                  disabled={historyPageNo >= historyTotalPages || historyLoading || historyTotal === 0}
                  onClick={() => setHistoryPageNo((page) => Math.min(historyTotalPages, page + 1))}
                >
                  {t("common:next")}
                  <ChevronRight className="size-3.5" />
                </Button>
              </div>
            </div>
          </div>
        </div>
      )}

      <ReleaseInfoDialog
        open={releaseInfoOpen}
        onOpenChange={setReleaseInfoOpen}
        status={status}
        t={(key, options) => t(`trust:${key}`, options)}
        formatTime={formatPublishedAt}
      />

      <CpaReleaseInfoDialog
        open={cpaReleaseInfoOpen}
        onOpenChange={setCpaReleaseInfoOpen}
        status={status}
        activeRelease={activeCpaPrimaryRelease}
        alignmentLabel={cpaAlignmentBadge.label}
        t={(key, options) => t(`trust:${key}`, options)}
        formatMillis={formatMillis}
      />

      {selectedProfile ? (
        <ClaimDetailsDialog
          profile={selectedProfile}
          copiedKey={copiedKey}
          t={t}
          onCopy={copyValue}
          onClose={() => {
            setSelectedProfileId(null);
            setCopiedKey(null);
          }}
        />
      ) : null}

      {selectedCpaDetail ? (
        <CpaDetailsDialog
          detail={selectedCpaDetail}
          copiedKey={copiedKey}
          t={t}
          onCopy={copyValue}
          onClose={() => {
            setSelectedCpaDetail(null);
            setCopiedKey(null);
          }}
        />
      ) : null}

      {selectedHistoryItem ? (
        <ReleaseHistoryDetailsDialog
          item={selectedHistoryItem}
          copiedKey={copiedKey}
          t={t}
          onCopy={copyValue}
          onClose={() => {
            setSelectedHistoryItem(null);
            setCopiedKey(null);
          }}
        />
      ) : null}
    </section>
  );
}

function CpaDiffColumn({
  title,
  badgeTone,
  badgeLabel,
  version,
  gitCommit,
  sha256,
  timestampText,
  previousSha256,
  trustState,
  busy,
  copiedKey,
  keyPrefix,
  highlightAmber,
  onCopy,
  onInspect,
  onToggle,
  t
}: {
  title: string;
  badgeTone: "active" | "changed";
  badgeLabel: string;
  version: string;
  gitCommit: string;
  sha256: string | null;
  timestampText: string | null;
  previousSha256?: string | null;
  trustState: TrustState | null;
  busy: boolean;
  copiedKey: string | null;
  keyPrefix: string;
  highlightAmber?: boolean;
  onCopy: (key: string, value: string) => Promise<void>;
  onInspect: () => void;
  onToggle: (checked: boolean) => void;
  t: Translate;
}) {
  return (
    <div
      className={`flex flex-col justify-between gap-3 rounded-lg border p-3.5 ${
        highlightAmber ? "border-amber-500/40 bg-amber-500/5" : "bg-card"
      }`}
    >
      <div className="space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-semibold text-foreground">{title}</span>
          <span
            className={`inline-flex items-center rounded-full px-2 py-0.5 text-[11px] font-medium ${
              badgeTone === "active"
                ? "bg-emerald-500/10 text-emerald-700 dark:text-emerald-400"
                : "bg-amber-500/15 text-amber-700 dark:text-amber-400"
            }`}
          >
            {badgeLabel}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Badge tone="neutral" className="font-mono text-[11px]">
            {version}
          </Badge>
          {gitCommit ? (
            <CopyChip
              value={gitCommit}
              display={gitCommit.slice(0, 10)}
              copied={copiedKey === `${keyPrefix}-commit`}
              icon={<GitCommitHorizontal className="size-3" />}
              onCopy={() => void onCopy(`${keyPrefix}-commit`, gitCommit)}
            />
          ) : null}
        </div>

        <div className="space-y-1 text-xs">
          <div className="text-[11px] text-muted-foreground">{t("trust:binarySha256Label")}</div>
          {sha256 ? (
            <CopyChip
              value={sha256}
              display={shortDigest(sha256)}
              copied={copiedKey === `${keyPrefix}-sha`}
              onCopy={() => void onCopy(`${keyPrefix}-sha`, sha256)}
            />
          ) : (
            <span className="font-mono text-muted-foreground">—</span>
          )}
        </div>

        {previousSha256 ? (
          <div className="space-y-0.5 text-[11px] text-muted-foreground">
            <span>{t("trust:cpaPreviousObservedSha")}: </span>
            <span className="font-mono">{shortDigest(previousSha256)}</span>
          </div>
        ) : null}

        {timestampText ? <div className="text-[11px] tabular-nums text-muted-foreground">{timestampText}</div> : null}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-2.5">
        <Button
          size="sm"
          variant="ghost"
          className="h-7 gap-1 px-2 text-xs text-muted-foreground shadow-none"
          disabled={!sha256}
          onClick={onInspect}
        >
          <Terminal className="size-3.5" />
          {t("trust:cpaBuildAndRepro")}
        </Button>

        {trustState && sha256 ? (
          <div className="flex items-center gap-2.5">
            <span className={`text-xs ${stateColor(trustState)}`}>{t(`trust:state.${trustState}`)}</span>
            <Switch
              disabled={busy}
              checked={trustState === TEE_TRUST_PROFILE_STATE.TRUSTED}
              aria-label={t("trust:allowCpaVersion", { version })}
              onCheckedChange={onToggle}
            />
          </div>
        ) : null}
      </div>
    </div>
  );
}

function CopyChip({
  value,
  display,
  copied,
  icon,
  onCopy
}: {
  value: string;
  display: string;
  copied: boolean;
  icon?: React.ReactNode;
  onCopy: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onCopy}
      className="inline-flex items-center gap-1 rounded border bg-muted/50 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground transition-colors hover:text-foreground"
      title={value}
    >
      {icon}
      <span>{display}</span>
      {copied ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}
    </button>
  );
}

function LifecycleStatusBadge({ status, t }: { status: string; t: Translate }) {
  const normalized = status.trim().toUpperCase();
  const label = formatReleaseStatus(status, t);
  if (normalized === TRUST_RELEASE_STATUS.ACTIVE) {
    return (
      <span className="inline-flex items-center rounded-full border border-emerald-500/20 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-400">
        {label}
      </span>
    );
  }
  if (normalized === TRUST_RELEASE_STATUS.REVOKED) {
    return (
      <span className="inline-flex items-center rounded-full border border-destructive/20 bg-destructive/10 px-2 py-0.5 text-[11px] font-medium text-destructive">
        {label}
      </span>
    );
  }
  return (
    <span className="inline-flex items-center rounded-full border border-transparent bg-muted px-2 py-0.5 text-[11px] font-medium text-muted-foreground">
      {label}
    </span>
  );
}

function DigestLine({
  label,
  value,
  copied,
  onCopy
}: {
  label: string;
  value?: string | null;
  copied: boolean;
  onCopy: () => void;
}) {
  return (
    <div className="min-w-0 space-y-0.5">
      <div className="text-[11px] text-muted-foreground">{label}</div>
      <div className="flex items-center gap-1.5">
        <span className="break-all font-mono text-xs text-foreground" title={value || ""}>
          {value || "—"}
        </span>
        {value ? (
          <button type="button" onClick={onCopy} className="shrink-0 text-muted-foreground hover:text-foreground">
            {copied ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}
          </button>
        ) : null}
      </div>
    </div>
  );
}

function ClaimDetailsDialog({
  profile,
  copiedKey,
  t,
  onCopy,
  onClose
}: {
  profile: TeeTrustProfile;
  copiedKey: string | null;
  t: Translate;
  onCopy: (key: string, value: string) => Promise<void>;
  onClose: () => void;
}) {
  const claimsText = profile.claims.map((claim) => `${claim.name}=${claim.value}`).join("\n");
  const copied = copiedKey === `${profile.id}:all`;
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-3xl flex-col gap-0 p-0" closeLabel={t("trust:overviewClose")}>
        <div className="shrink-0 border-b px-5 py-4 pr-14">
          <DialogTitle>{t("trust:claimsAndBuild")}</DialogTitle>
          <DialogDescription className="mt-1 text-xs">
            {t("trust:claimsDetailsDescription", {
              tee: profile.teeProfile === TEE_PROFILE_KIND.SEV_SNP ? profile.teeProfileLabel : t("trust:localEnvironment"),
              version: profile.attestedWorkerVersion
            })}
          </DialogDescription>
        </div>
        <div className="min-h-0 space-y-5 overflow-y-auto p-5">
          <div className="grid gap-3 rounded-lg border bg-muted/20 p-3.5 sm:grid-cols-2">
            <DigestLine
              label={t("trust:gitCommitLabel")}
              value={profile.gitCommit}
              copied={copiedKey === `${profile.id}:commit`}
              onCopy={() => profile.gitCommit && void onCopy(`${profile.id}:commit`, profile.gitCommit)}
            />
            <DigestLine
              label={t("trust:evidenceFormat")}
              value={profile.evidenceFormatLabel}
              copied={false}
              onCopy={() => undefined}
            />
          </div>

          <div className="rounded-lg border bg-card p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="flex items-center gap-1.5 text-xs font-medium">
                <Terminal className="size-3.5 text-muted-foreground" />
                {t("trust:reproducibleWorkerTitle")}
              </span>
              <Button
                size="sm"
                variant="ghost"
                className="h-7 gap-1 px-2 text-xs shadow-none"
                onClick={() => void onCopy(`${profile.id}:build`, workerBuildCommand(profile.gitCommit || ""))}
              >
                {copiedKey === `${profile.id}:build` ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                {t(copiedKey === `${profile.id}:build` ? "trust:copied" : "trust:copyVerifyCommand")}
              </Button>
            </div>
            <code className="mt-2 block break-all rounded border bg-muted/40 px-3 py-2 font-mono text-[11px] leading-5 text-muted-foreground">
              {workerBuildCommand(profile.gitCommit || "")}
            </code>
          </div>

          <div className="overflow-hidden rounded-lg border">
            <div className="border-b bg-muted/30 px-3.5 py-2 text-xs font-medium text-muted-foreground">
              {t("trust:signedClaimsDescription")}
            </div>
            <div className="divide-y">
              {profile.claims.length ? (
                profile.claims.map((claim) => {
                  const key = `${profile.id}:claim:${claim.name}`;
                  return (
                    <div key={claim.name} className="flex flex-col gap-1.5 px-3.5 py-2.5 sm:flex-row sm:items-center sm:justify-between sm:gap-4">
                      <span className="shrink-0 font-mono text-xs font-medium text-foreground">{claim.name}</span>
                      <div className="flex min-w-0 items-center gap-2">
                        <span className="break-all font-mono text-xs text-muted-foreground">{claim.value}</span>
                        <Button
                          size="icon"
                          variant="ghost"
                          className="size-6 shrink-0 shadow-none"
                          aria-label={t("trust:copyClaimValue")}
                          onClick={() => void onCopy(key, claim.value)}
                        >
                          {copiedKey === key ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}
                        </Button>
                      </div>
                    </div>
                  );
                })
              ) : (
                <div className="px-3.5 py-6 text-center text-xs text-muted-foreground">—</div>
              )}
            </div>
          </div>
        </div>
        <div className="flex shrink-0 items-center justify-between gap-3 border-t px-5 py-3">
          <Button
            size="sm"
            variant="ghost"
            className="gap-1.5 text-xs shadow-none"
            disabled={!claimsText}
            onClick={() => void onCopy(`${profile.id}:all`, claimsText)}
          >
            {copied ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
            {t(copied ? "trust:copiedAllClaims" : "trust:copyAllClaims")}
          </Button>
          <DialogClose asChild>
            <Button size="sm" variant="outline" className="shadow-none">{t("trust:overviewClose")}</Button>
          </DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function CpaDetailsDialog({
  detail,
  copiedKey,
  t,
  onCopy,
  onClose
}: {
  detail: CpaDetailTarget;
  copiedKey: string | null;
  t: Translate;
  onCopy: (key: string, value: string) => Promise<void>;
  onClose: () => void;
}) {
  const buildCmd = cpaBuildCommand(detail.gitCommit, detail.buildVersion);
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-2xl flex-col gap-0 p-0" closeLabel={t("trust:overviewClose")}>
        <div className="shrink-0 border-b px-5 py-4 pr-14">
          <DialogTitle>{t("trust:cpaBuildAndRepro")}</DialogTitle>
          <DialogDescription className="mt-1 text-xs">
            {t("trust:cpaBuildDetailsDescription", { source: detail.sourceLabel, version: detail.version })}
          </DialogDescription>
        </div>
        <div className="min-h-0 space-y-4 overflow-y-auto p-5">
          <div className="grid gap-3.5 rounded-lg border bg-muted/20 p-4 sm:grid-cols-2">
            <div>
              <div className="text-[11px] text-muted-foreground">{t("trust:historyColStatus")}</div>
              <div className="mt-1">
                <LifecycleStatusBadge status={detail.status} t={t} />
              </div>
            </div>
            {detail.releaseId ? (
              <div>
                <div className="text-[11px] text-muted-foreground">{t("trust:historyReleaseIdLabel")}</div>
                <div className="mt-1 break-all font-mono text-xs text-foreground">{detail.releaseId}</div>
              </div>
            ) : null}
            {detail.createdAtMs ? (
              <div>
                <div className="text-[11px] text-muted-foreground">{t("trust:cpaCreatedAtLabel")}</div>
                <div className="mt-1 text-xs tabular-nums text-foreground">{formatMillis(detail.createdAtMs)}</div>
              </div>
            ) : null}
            <div>
              <div className="text-[11px] text-muted-foreground">{detail.timestampLabel}</div>
              <div className="mt-1 text-xs tabular-nums text-foreground">
                {detail.timestampMs ? formatMillis(detail.timestampMs) : "—"}
              </div>
            </div>
            {detail.lastObservedAtUnix && detail.status !== TRUST_RELEASE_STATUS.OBSERVED ? (
              <div>
                <div className="text-[11px] text-muted-foreground">{t("trust:cpaLastObservedLabel")}</div>
                <div className="mt-1 text-xs tabular-nums text-foreground">
                  {formatMillis(detail.lastObservedAtUnix * 1000)}
                </div>
              </div>
            ) : null}
            <div className="sm:col-span-2">
              <DigestLine
                label={t("trust:gitCommitLabel")}
                value={detail.gitCommit}
                copied={copiedKey === "cpa-detail-commit"}
                onCopy={() => detail.gitCommit && void onCopy("cpa-detail-commit", detail.gitCommit)}
              />
            </div>
            <div className="sm:col-span-2">
              <DigestLine
                label={t("trust:binarySha256Label")}
                value={detail.binarySha256}
                copied={copiedKey === "cpa-detail-sha"}
                onCopy={() => void onCopy("cpa-detail-sha", detail.binarySha256)}
              />
            </div>
            {detail.previousObservedSha256 ? (
              <div className="sm:col-span-2">
                <DigestLine
                  label={t("trust:cpaPreviousObservedSha")}
                  value={detail.previousObservedSha256}
                  copied={copiedKey === "cpa-detail-prev-sha"}
                  onCopy={() => void onCopy("cpa-detail-prev-sha", detail.previousObservedSha256!)}
                />
              </div>
            ) : null}
          </div>

          <div className="rounded-lg border bg-card p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="flex items-center gap-1.5 text-xs font-medium">
                <Terminal className="size-3.5 text-muted-foreground" />
                {t("trust:reproducibleCpaTitle")}
              </span>
              <Button
                size="sm"
                variant="ghost"
                className="h-7 gap-1 px-2 text-xs shadow-none"
                onClick={() => void onCopy("cpa-detail-cmd", buildCmd)}
              >
                {copiedKey === "cpa-detail-cmd" ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                {t(copiedKey === "cpa-detail-cmd" ? "trust:copied" : "trust:copyVerifyCommand")}
              </Button>
            </div>
            <code className="mt-2 block break-all rounded border bg-muted/40 px-3 py-2 font-mono text-[11px] leading-5 text-muted-foreground">
              {buildCmd}
            </code>
          </div>
        </div>
        <div className="flex shrink-0 justify-end border-t px-5 py-3">
          <DialogClose asChild>
            <Button size="sm" variant="outline" className="shadow-none">{t("trust:overviewClose")}</Button>
          </DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function ReleaseHistoryDetailsDialog({
  item,
  copiedKey,
  t,
  onCopy,
  onClose
}: {
  item: TrustReleaseHistoryPageItem;
  copiedKey: string | null;
  t: Translate;
  onCopy: (key: string, value: string) => Promise<void>;
  onClose: () => void;
}) {
  const isTee = item.kind.toLowerCase() === TRUST_RELEASE_HISTORY_KIND.TEE;
  const commit = item.gitCommit?.trim() || "";
  const buildCmd = isTee ? workerBuildCommand(commit) : cpaBuildCommand(commit, item.version);
  const kindLabel = isTee
    ? item.releaseSequence != null
      ? `${t("trust:timelineKindTee")} #${item.releaseSequence}`
      : t("trust:timelineKindTee")
    : t("trust:timelineKindCpa");

  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-2xl flex-col gap-0 p-0" closeLabel={t("trust:overviewClose")}>
        <div className="shrink-0 border-b px-5 py-4 pr-14">
          <DialogTitle>{t("trust:historyDetailsTitle")}</DialogTitle>
          <DialogDescription className="mt-1 flex flex-wrap items-center gap-2 text-xs">
            <span>{kindLabel}</span>
            <span>·</span>
            <span className="font-mono">{item.version}</span>
          </DialogDescription>
        </div>
        <div className="min-h-0 space-y-4 overflow-y-auto p-5">
          <div className="grid gap-3.5 rounded-lg border bg-muted/20 p-4 sm:grid-cols-2">
            <div>
              <div className="text-[11px] text-muted-foreground">{t("trust:historyColStatus")}</div>
              <div className="mt-1">
                <LifecycleStatusBadge status={item.status} t={t} />
              </div>
            </div>
            <div>
              <div className="text-[11px] text-muted-foreground">{t("trust:historyReleaseIdLabel")}</div>
              <div className="mt-1 break-all font-mono text-xs text-foreground">{item.releaseId}</div>
            </div>
            {item.releaseSequence != null ? (
              <div>
                <div className="text-[11px] text-muted-foreground">{t("trust:historySequenceLabel")}</div>
                <div className="mt-1 font-mono text-xs text-foreground">#{item.releaseSequence}</div>
              </div>
            ) : null}
            <div>
              <div className="text-[11px] text-muted-foreground">{t("trust:historyIssuedAtLabel")}</div>
              <div className="mt-1 text-xs tabular-nums text-foreground">
                {item.issuedAtUnixMillis ? formatMillis(item.issuedAtUnixMillis) : "—"}
              </div>
            </div>
            <div>
              <div className="text-[11px] text-muted-foreground">{t("trust:historyPublishedAtLabel")}</div>
              <div className="mt-1 text-xs tabular-nums text-foreground">
                {item.publishedAtUnixMillis ? formatMillis(item.publishedAtUnixMillis) : formatMillis(item.timestampUnixMillis)}
              </div>
            </div>
            <div className="sm:col-span-2">
              <DigestLine
                label={t("trust:gitCommitLabel")}
                value={commit}
                copied={copiedKey === "hist-detail-commit"}
                onCopy={() => commit && void onCopy("hist-detail-commit", commit)}
              />
            </div>
            <div className="sm:col-span-2">
              <DigestLine
                label={isTee ? t("trust:bundleSha256Label") : t("trust:binarySha256Label")}
                value={item.digest}
                copied={copiedKey === "hist-detail-digest"}
                onCopy={() => void onCopy("hist-detail-digest", item.digest)}
              />
            </div>
            {item.registrySha256 ? (
              <div className="sm:col-span-2">
                <DigestLine
                  label={t("trust:historyRegistrySha256Label")}
                  value={item.registrySha256}
                  copied={copiedKey === "hist-detail-registry-sha"}
                  onCopy={() => void onCopy("hist-detail-registry-sha", item.registrySha256!)}
                />
              </div>
            ) : null}
          </div>

          <div className="rounded-lg border bg-card p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="flex items-center gap-1.5 text-xs font-medium">
                <Terminal className="size-3.5 text-muted-foreground" />
                {t(isTee ? "trust:reproducibleWorkerTitle" : "trust:reproducibleCpaTitle")}
              </span>
              <Button
                size="sm"
                variant="ghost"
                className="h-7 gap-1 px-2 text-xs shadow-none"
                onClick={() => void onCopy("hist-detail-cmd", buildCmd)}
              >
                {copiedKey === "hist-detail-cmd" ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                {t(copiedKey === "hist-detail-cmd" ? "trust:copied" : "trust:copyVerifyCommand")}
              </Button>
            </div>
            <code className="mt-2 block break-all rounded border bg-muted/40 px-3 py-2 font-mono text-[11px] leading-5 text-muted-foreground">
              {buildCmd}
            </code>
          </div>
        </div>
        <div className="flex shrink-0 justify-end border-t px-5 py-3">
          <DialogClose asChild>
            <Button size="sm" variant="outline" className="shadow-none">{t("trust:overviewClose")}</Button>
          </DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function RegistryUnavailableState({
  status,
  busy,
  t,
  onRefresh
}: {
  status: TeeTrustStatus;
  busy: boolean;
  t: Translate;
  onRefresh: () => Promise<void>;
}) {
  const errorCode = status.registry.errorCode ?? TEE_REGISTRY_ERROR_CODE.REGISTRY_UNAVAILABLE;
  return (
    <div className="grid min-h-44 place-items-center px-6 py-8 text-center">
      <div className="max-w-lg">
        <span className="mx-auto flex size-9 items-center justify-center rounded-md bg-destructive/10 text-destructive">
          <AlertTriangle className="size-4" />
        </span>
        <h3 className="mt-3 text-sm font-semibold">{t(`trust:errors.${errorCode}.title`)}</h3>
        <p className="mt-1 text-xs leading-5 text-muted-foreground">{t(`trust:errors.${errorCode}.description`)}</p>
        <Button className="mt-4" size="sm" variant="outline" disabled={busy} onClick={() => void onRefresh()}>
          <RefreshCcw className={busy ? "animate-spin" : undefined} />
          {t("common:refresh")}
        </Button>
      </div>
    </div>
  );
}

function cpaTrustStateForSha(cpaPolicy: CpaTrustPolicy, sha256: string): TrustState {
  const target = sha256.trim().toLowerCase();
  if (!target) return TEE_TRUST_PROFILE_STATE.UNTRUSTED;
  if (cpaPolicy.blockedCpaSha256s.some((value) => value.trim().toLowerCase() === target)) {
    return TEE_TRUST_PROFILE_STATE.BLOCKED;
  }
  if (cpaPolicy.mode === TEE_TRUST_MODE.TRUST_REGISTRY_ALL) {
    return TEE_TRUST_PROFILE_STATE.TRUSTED;
  }
  if (cpaPolicy.trustedCpaSha256s.some((value) => value.trim().toLowerCase() === target)) {
    return TEE_TRUST_PROFILE_STATE.TRUSTED;
  }
  return TEE_TRUST_PROFILE_STATE.UNTRUSTED;
}

function toggleProfile(
  status: TeeTrustStatus,
  profile: TeeTrustProfile,
  checked: boolean,
  save: (update: TeeTrustPolicyUpdateRequest) => Promise<void>
) {
  const policy = status.policy;
  if (policy.mode === TEE_TRUST_MODE.MANUAL_ALLOWLIST) {
    return save({
      policy: {
        ...policy,
        trustedProfileIds: checked
          ? unique([...policy.trustedProfileIds, profile.id])
          : policy.trustedProfileIds.filter((id) => id !== profile.id),
        blockedProfileIds: policy.blockedProfileIds.filter((id) => id !== profile.id)
      }
    });
  }
  return save({
    policy: {
      ...policy,
      blockedProfileIds: checked
        ? policy.blockedProfileIds.filter((id) => id !== profile.id)
        : unique([...policy.blockedProfileIds, profile.id])
    }
  });
}

function toggleCpaRelease(
  status: TeeTrustStatus,
  sha256: string,
  checked: boolean,
  save: (update: TeeTrustPolicyUpdateRequest) => Promise<void>
) {
  const normalized = sha256.trim().toLowerCase();
  const cpaPolicy = status.cpaPolicy;
  if (cpaPolicy.mode === TEE_TRUST_MODE.MANUAL_ALLOWLIST) {
    return save({
      cpaPolicy: {
        ...cpaPolicy,
        trustedCpaSha256s: checked
          ? unique([...cpaPolicy.trustedCpaSha256s, normalized])
          : cpaPolicy.trustedCpaSha256s.filter((value) => value.trim().toLowerCase() !== normalized),
        blockedCpaSha256s: cpaPolicy.blockedCpaSha256s.filter((value) => value.trim().toLowerCase() !== normalized)
      }
    });
  }
  return save({
    cpaPolicy: {
      ...cpaPolicy,
      blockedCpaSha256s: checked
        ? cpaPolicy.blockedCpaSha256s.filter((value) => value.trim().toLowerCase() !== normalized)
        : unique([...cpaPolicy.blockedCpaSha256s, normalized])
    }
  });
}

const KNOWN_RELEASE_STATUSES = new Set<string>([
  TRUST_RELEASE_STATUS.OBSERVED,
  TRUST_RELEASE_STATUS.ACTIVE,
  TRUST_RELEASE_STATUS.UPLOADED,
  TRUST_RELEASE_STATUS.DEPRECATED,
  TRUST_RELEASE_STATUS.RETIRED,
  TRUST_RELEASE_STATUS.PUBLISHED,
  TRUST_RELEASE_STATUS.REVOKED,
  TRUST_RELEASE_STATUS.DRAFT,
  TRUST_RELEASE_STATUS.CANDIDATE
]);

function formatReleaseStatus(status: string, t: Translate) {
  const normalized = status.trim().toUpperCase();
  if (KNOWN_RELEASE_STATUSES.has(normalized)) {
    return t(`trust:releaseStatus.${normalized}`);
  }
  return status;
}

function stateColor(state: TrustState) {
  if (state === TEE_TRUST_PROFILE_STATE.TRUSTED) return "text-emerald-700 dark:text-emerald-400";
  if (state === TEE_TRUST_PROFILE_STATE.BLOCKED) return "text-destructive";
  return "text-muted-foreground";
}

function shortDigest(value?: string | null) {
  const trimmed = value?.trim();
  if (!trimmed) return "—";
  if (trimmed.length <= 20) return trimmed;
  return `${trimmed.slice(0, 12)}...${trimmed.slice(-8)}`;
}

function formatPublishedAt(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return formatLocaleDateTime(date, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit"
  });
}

function formatMillis(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "—";
  return formatLocaleDateTime(new Date(value), {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit"
  });
}

function workerBuildCommand(gitCommit: string) {
  const ref = gitCommit.trim() || "<worker-git-commit>";
  return `git checkout ${ref} && ./scripts/build/worker/build-primerouter-snp-attested-worker-appliance-docker.sh`;
}

function cpaBuildCommand(gitCommit: string, version?: string | null) {
  const ref = gitCommit.trim() || "<cpa-git-commit>";
  const ver = version?.trim() || "<cpa-version>";
  return `git checkout ${ref} && CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath -buildvcs=false -ldflags="-s -w -buildid= -X main.version=${ver} -X main.gitCommit=${ref}" -o primerouter-cpa-sidecar ./cmd/primerouter-cpa-sidecar && sha256sum primerouter-cpa-sidecar`;
}

function unique(values: string[]) {
  return Array.from(new Set(values.map((value) => value.trim()).filter(Boolean)));
}
