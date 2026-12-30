import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowUpRight,
  Boxes,
  Check,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  Clock,
  Copy,
  GitCommitHorizontal,
  History,
  ListTree,
  Loader2,
  RefreshCcw,
  ShieldCheck,
  ShieldOff,
  Terminal
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { Switch } from "../../components/ui/switch";
import {
  getTrustReleaseHistoryPage,
  type CpaTrustPolicy,
  type TeeTrustPolicyUpdate,
  type TeeTrustProfile,
  type TeeTrustProfileState,
  type TeeTrustStatus,
  type TrustReleaseHistoryItem,
  type TrustReleaseHistoryPage,
  type TrustReleaseHistoryQuery,
  type TrustReleaseHistoryStatusFilter
} from "../../shared/api/client";
import { ClientEmptyState, ClientSurface } from "../../shared/ui/Workspace";
import {
  CPA_ALIGNMENT_KIND,
  FILTER_ALL_VALUE,
  TEE_TRUST_MODE,
  TEE_TRUST_PROFILE_STATE,
  TRUST_RELEASE_HISTORY_KIND,
  TRUST_RELEASE_STATUS,
  TRUST_TAB,
  type CpaAlignmentKind,
  type TrustTab,
} from "../../shared/constants/domain";
import { CpaReleaseInfoDialog, TeeReleaseInfoDialog, TeeTrustOverview } from "./TeeTrustOverview";

type CpaBuildDialogTarget = {
  sourceLabel: string;
  releaseId?: string | null;
  version: string;
  buildVersion?: string | null;
  gitCommit: string;
  binarySha256: string;
  status?: string;
  createdAtMs?: number | null;
  activatedAtMs?: number | null;
  lastObservedAtUnix?: number | null;
  previousObservedSha?: string | null;
};

const HISTORY_PAGE_SIZES = [10, 20, 50] as const;

export function TeeTrustPage({
  busy,
  status,
  onRefresh,
  onSilentRefresh,
  onSavePolicy
}: {
  busy: boolean;
  status: TeeTrustStatus | null;
  onRefresh: () => void;
  onSilentRefresh: () => void;
  onSavePolicy: (update: TeeTrustPolicyUpdate) => Promise<void>;
}) {
  const { t, i18n } = useTranslation("app");
  const translateTrust = useCallback(
    (key: string, options?: Record<string, unknown>) => t(`trust.${key}`, options),
    [t]
  );

  const [activeTab, setActiveTab] = useState<TrustTab>(TRUST_TAB.RUNTIME);
  const [releaseOpen, setReleaseOpen] = useState(false);
  const [cpaReleaseOpen, setCpaReleaseOpen] = useState(false);
  const [selectedProfileId, setSelectedProfileId] = useState<string | null>(null);
  const [cpaDetailTarget, setCpaDetailTarget] = useState<CpaBuildDialogTarget | null>(null);
  const [historyDetailItem, setHistoryDetailItem] = useState<TrustReleaseHistoryItem | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [copyFailed, setCopyFailed] = useState(false);

  const [historyQuery, setHistoryQuery] = useState<TrustReleaseHistoryQuery>({
    kind: TRUST_RELEASE_HISTORY_KIND.ALL,
    status: "",
    pageNo: 1,
    pageSize: 20
  });
  const [historyPage, setHistoryPage] = useState<TrustReleaseHistoryPage | null>(null);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [historyRefreshNonce, setHistoryRefreshNonce] = useState(0);
  const historyRequestSeq = useRef(0);

  const refreshState = useRef({ onSilentRefresh, busy });
  refreshState.current = { onSilentRefresh, busy };

  useEffect(() => {
    const timer = window.setInterval(() => {
      if (!document.hidden && !refreshState.current.busy) refreshState.current.onSilentRefresh();
    }, 30_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    if (activeTab !== TRUST_TAB.HISTORY) return;
    const seq = ++historyRequestSeq.current;
    setHistoryLoading(true);
    setHistoryError(null);
    void getTrustReleaseHistoryPage(historyQuery)
      .then(page => {
        if (historyRequestSeq.current !== seq) return;
        setHistoryPage(page);
      })
      .catch(error => {
        if (historyRequestSeq.current !== seq) return;
        setHistoryError(error instanceof Error ? error.message : String(error));
      })
      .finally(() => {
        if (historyRequestSeq.current === seq) setHistoryLoading(false);
      });
  }, [activeTab, historyQuery, historyRefreshNonce]);

  const verified = status?.registry.verified === true;
  const trustAllTee = status?.policy.mode !== TEE_TRUST_MODE.MANUAL_ALLOWLIST;
  const trustAllCpa = status?.cpaPolicy?.mode !== TEE_TRUST_MODE.MANUAL_ALLOWLIST;

  const selectedProfile = status?.profiles.find(profile => profile.id === selectedProfileId) ?? null;
  const claimsText = selectedProfile?.claims.map(claim => `${claim.name}=${claim.value}`).join("\n") ?? "";

  const activeCpaReleases = useMemo(
    () => (status?.cpaReleases ?? []).filter(item => item.status.trim().toUpperCase() === TRUST_RELEASE_STATUS.ACTIVE),
    [status?.cpaReleases]
  );

  const activeSha = status?.cpaRuntime?.activeBinarySha256?.trim() || "";
  const observedSha = status?.cpaRuntime?.observedBinarySha256?.trim() || "";
  const hasBothActiveAndObserved = Boolean(activeSha && observedSha);
  const cpaShasMatch = hasBothActiveAndObserved && activeSha.toLowerCase() === observedSha.toLowerCase();
  const cpaMismatch = hasBothActiveAndObserved && !cpaShasMatch;
  const hasCpaDiff = Boolean(status?.cpaRuntime?.hotSwapDetected || cpaMismatch);

  const staleTeeIds = useMemo(() => {
    if (!status || !verified) return [];
    const knownIds = new Set(status.profiles.map(profile => profile.id));
    return unique([
      ...(status.policy.trustedProfileIds ?? []),
      ...(status.policy.blockedProfileIds ?? [])
    ]).filter(id => !knownIds.has(id));
  }, [status, verified]);

  const staleCpaShas = useMemo(() => {
    if (!status) return [];
    const knownShas = new Set<string>();
    if (activeSha) knownShas.add(activeSha.toLowerCase());
    if (observedSha) knownShas.add(observedSha.toLowerCase());
    for (const release of activeCpaReleases) {
      const sha = release.binarySha256.trim().toLowerCase();
      if (sha) knownShas.add(sha);
    }
    if (knownShas.size === 0) return [];
    return unique([
      ...(status.cpaPolicy.trustedCpaSha256s ?? []),
      ...(status.cpaPolicy.blockedCpaSha256s ?? [])
    ]).filter(sha => !knownShas.has(sha.toLowerCase()));
  }, [status, activeSha, observedSha, activeCpaReleases]);

  const cpaAlignmentKind = useMemo<CpaAlignmentKind>(() => {
    if (!status?.cpaRuntime?.available) return CPA_ALIGNMENT_KIND.EMPTY;
    const observedState = observedSha && status.cpaPolicy
      ? cpaTrustStateForSha(status.cpaPolicy, observedSha)
      : status.cpaRuntime.state ?? TEE_TRUST_PROFILE_STATE.UNTRUSTED;
    const activeState = activeSha && status.cpaPolicy
      ? cpaTrustStateForSha(status.cpaPolicy, activeSha)
      : status.cpaRuntime.state ?? TEE_TRUST_PROFILE_STATE.UNTRUSTED;
    if (observedState === TEE_TRUST_PROFILE_STATE.BLOCKED || activeState === TEE_TRUST_PROFILE_STATE.BLOCKED) return CPA_ALIGNMENT_KIND.BLOCKED;
    if (hasCpaDiff) return CPA_ALIGNMENT_KIND.CHANGED;
    if (cpaShasMatch) return CPA_ALIGNMENT_KIND.ALIGNED;
    if (activeSha && !observedSha) return CPA_ALIGNMENT_KIND.WAITING;
    return CPA_ALIGNMENT_KIND.ALIGNED;
  }, [status, activeSha, observedSha, hasCpaDiff, cpaShasMatch]);

  const extraActiveCpaReleases = useMemo(() => {
    const primarySha = activeSha.toLowerCase();
    const obsLower = observedSha.toLowerCase();
    return activeCpaReleases.filter(item => {
      const sha = item.binarySha256.trim().toLowerCase();
      return sha !== primarySha && sha !== obsLower;
    });
  }, [activeCpaReleases, activeSha, observedSha]);

  const activeCpaPrimaryRelease = useMemo(() => {
    const primarySha = activeSha.toLowerCase();
    if (!primarySha) return activeCpaReleases[0] ?? null;
    return activeCpaReleases.find(item => item.binarySha256.trim().toLowerCase() === primarySha) ?? activeCpaReleases[0] ?? null;
  }, [activeCpaReleases, activeSha]);

  const cpaReleaseCount = useMemo(() => {
    const shas = new Set<string>();
    for (const item of activeCpaReleases) {
      const sha = item.binarySha256.trim().toLowerCase();
      if (sha) shas.add(sha);
    }
    if (activeSha) shas.add(activeSha.toLowerCase());
    if (observedSha) shas.add(observedSha.toLowerCase());
    return shas.size;
  }, [activeCpaReleases, activeSha, observedSha]);

  const cpaAlignmentLabel = useMemo(() => {
    if (cpaAlignmentKind === CPA_ALIGNMENT_KIND.BLOCKED) return t("trust.cpaAlignment.blocked");
    if (cpaAlignmentKind === CPA_ALIGNMENT_KIND.CHANGED) return t("trust.cpaAlignment.changed");
    if (cpaAlignmentKind === CPA_ALIGNMENT_KIND.ALIGNED) return t("trust.cpaAlignment.aligned");
    if (cpaAlignmentKind === CPA_ALIGNMENT_KIND.WAITING) return t("trust.cpaAlignment.waiting");
    return t("trust.cpaNotObservedYet");
  }, [cpaAlignmentKind, t]);

  async function copyValue(key: string, value: string) {
    setCopyFailed(false);
    try {
      await navigator.clipboard.writeText(value);
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey(current => (current === key ? null : current));
      }, 1800);
    } catch {
      setCopyFailed(true);
    }
  }

  function handleHeaderRefresh() {
    if (activeTab === TRUST_TAB.HISTORY) {
      setHistoryRefreshNonce(n => n + 1);
    } else {
      onRefresh();
    }
  }

  function handleCleanupStale() {
    if (!status) return;
    const staleTeeSet = new Set(staleTeeIds);
    const staleCpaSet = new Set(staleCpaShas.map(sha => sha.toLowerCase()));
    const update: TeeTrustPolicyUpdate = {};
    if (staleTeeSet.size > 0) {
      update.policy = {
        ...status.policy,
        trustedProfileIds: status.policy.trustedProfileIds.filter(id => !staleTeeSet.has(id)),
        blockedProfileIds: status.policy.blockedProfileIds.filter(id => !staleTeeSet.has(id))
      };
    }
    if (staleCpaSet.size > 0) {
      update.cpaPolicy = {
        ...status.cpaPolicy,
        trustedCpaSha256s: status.cpaPolicy.trustedCpaSha256s.filter(sha => !staleCpaSet.has(sha.toLowerCase())),
        blockedCpaSha256s: status.cpaPolicy.blockedCpaSha256s.filter(sha => !staleCpaSet.has(sha.toLowerCase()))
      };
    }
    if (update.policy || update.cpaPolicy) {
      void onSavePolicy(update);
    }
  }

  function toggleProfile(profile: TeeTrustProfile, checked: boolean) {
    if (!status || !verified) return;
    const policy = status.policy;
    void onSavePolicy({
      policy: policy.mode === TEE_TRUST_MODE.MANUAL_ALLOWLIST
        ? {
            ...policy,
            trustedProfileIds: checked
              ? unique([...policy.trustedProfileIds, profile.id])
              : policy.trustedProfileIds.filter(id => id !== profile.id),
            blockedProfileIds: policy.blockedProfileIds.filter(id => id !== profile.id)
          }
        : {
            ...policy,
            blockedProfileIds: checked
              ? policy.blockedProfileIds.filter(id => id !== profile.id)
              : unique([...policy.blockedProfileIds, profile.id])
          }
    });
  }

  function toggleCpaRelease(sha256: string, checked: boolean) {
    if (!status) return;
    const normalized = sha256.trim().toLowerCase();
    if (!normalized) return;
    const cpaPolicy = status.cpaPolicy;
    const withoutSha = (values: string[]) => values.filter(value => value.trim().toLowerCase() !== normalized);
    void onSavePolicy({
      cpaPolicy: cpaPolicy.mode === TEE_TRUST_MODE.MANUAL_ALLOWLIST
        ? {
            ...cpaPolicy,
            trustedCpaSha256s: checked
              ? unique([...withoutSha(cpaPolicy.trustedCpaSha256s), normalized])
              : withoutSha(cpaPolicy.trustedCpaSha256s),
            blockedCpaSha256s: withoutSha(cpaPolicy.blockedCpaSha256s)
          }
        : {
            ...cpaPolicy,
            blockedCpaSha256s: checked
              ? withoutSha(cpaPolicy.blockedCpaSha256s)
              : unique([...withoutSha(cpaPolicy.blockedCpaSha256s), normalized])
          }
    });
  }

  const totalHistoryItems = historyPage?.total ?? 0;
  const totalHistoryPages = Math.max(1, historyPage?.totalPages ?? 1);
  const currentHistoryPage = Math.min(historyQuery.pageNo, totalHistoryPages);
  const historyFirst = totalHistoryItems === 0 ? 0 : (currentHistoryPage - 1) * historyQuery.pageSize + 1;
  const historyLast = totalHistoryItems === 0 ? 0 : Math.min(totalHistoryItems, currentHistoryPage * historyQuery.pageSize);

  const unifiedCpaSha = activeSha || observedSha;
  const unifiedCpaVersion = status?.cpaRuntime?.activeVersion || status?.cpaRuntime?.observedVersion || "";
  const unifiedCpaCommit = status?.cpaRuntime?.activeGitCommit || status?.cpaRuntime?.observedGitCommit || "";
  const unifiedCpaState: TeeTrustProfileState = status?.cpaPolicy && unifiedCpaSha
    ? cpaTrustStateForSha(status.cpaPolicy, unifiedCpaSha)
    : status?.cpaRuntime?.state ?? TEE_TRUST_PROFILE_STATE.UNTRUSTED;

  const activeCpaState: TeeTrustProfileState = status?.cpaPolicy && activeSha
    ? cpaTrustStateForSha(status.cpaPolicy, activeSha)
    : TEE_TRUST_PROFILE_STATE.UNTRUSTED;
  const observedCpaState: TeeTrustProfileState = status?.cpaPolicy && observedSha
    ? cpaTrustStateForSha(status.cpaPolicy, observedSha)
    : TEE_TRUST_PROFILE_STATE.UNTRUSTED;

  return (
    <div className="client-page">
      <ClientSurface className="client-scroll-layout bg-card">
        <div className={activeTab === TRUST_TAB.HISTORY ? "client-controls" : "client-scroll-body"}>
          <TeeTrustOverview
            status={status}
            busy={busy}
            refreshBusy={activeTab === TRUST_TAB.HISTORY ? historyLoading : busy}
            t={translateTrust}
            onRefresh={handleHeaderRefresh}
            staleTeeIds={staleTeeIds}
            staleCpaShas={staleCpaShas}
            onCleanupStale={handleCleanupStale}
          />

          <div
            role="tablist"
            aria-label={t("trust.tabs.ariaLabel")}
            className="flex items-center gap-1 border-b bg-muted/15 px-5"
          >
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === TRUST_TAB.RUNTIME}
              onClick={() => setActiveTab(TRUST_TAB.RUNTIME)}
              className={`-mb-px inline-flex items-center gap-2 border-b-2 px-3 py-2.5 text-xs font-medium transition-colors ${
                activeTab === TRUST_TAB.RUNTIME
                  ? "border-primary text-foreground"
                  : "border-transparent text-muted-foreground hover:text-foreground"
              }`}
            >
              <ShieldCheck className="size-3.5" />
              {t("trust.tabs.runtime")}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === TRUST_TAB.HISTORY}
              onClick={() => setActiveTab(TRUST_TAB.HISTORY)}
              className={`-mb-px inline-flex items-center gap-2 border-b-2 px-3 py-2.5 text-xs font-medium transition-colors ${
                activeTab === TRUST_TAB.HISTORY
                  ? "border-primary text-foreground"
                  : "border-transparent text-muted-foreground hover:text-foreground"
              }`}
            >
              <History className="size-3.5" />
              {t("trust.tabs.history")}
            </button>
          </div>

          {activeTab === TRUST_TAB.RUNTIME ? (
            !status && busy ? (
              <div className="grid place-items-center py-20">
                <Loader2 className="size-6 animate-spin text-muted-foreground" />
              </div>
            ) : (
              <div className="space-y-5 p-5">
                {/* Worker TEE Runtime Card */}
                <section className="overflow-hidden rounded-lg border bg-background/50">
                  <div className="flex flex-wrap items-start justify-between gap-4 border-b bg-card px-4 py-3.5">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <ShieldCheck className="size-4 text-muted-foreground" />
                        <h3 className="text-sm font-semibold">{t("trust.workerTeeSectionTitle")}</h3>
                        <span
                          className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium ${
                            verified
                              ? "bg-emerald-500/10 text-emerald-700 dark:text-emerald-400"
                              : "bg-muted text-muted-foreground"
                          }`}
                        >
                          {!status && busy ? (
                            <Loader2 className="size-3 animate-spin" />
                          ) : verified ? (
                            <CheckCircle2 className="size-3" />
                          ) : (
                            <ShieldOff className="size-3" />
                          )}
                          {t(!status && busy ? "trust.overviewLoading" : verified ? "trust.overviewSignatureVerified" : "trust.registryUnverified")}
                        </span>
                      </div>
                      <p className="mt-1 text-xs leading-5 text-muted-foreground">
                        {t(trustAllTee ? "trust.overviewAutomatic" : "trust.overviewManual")}
                      </p>
                    </div>
                    <div className="flex shrink-0 items-center gap-2.5">
                      <label htmlFor="tee-trust-all" className="text-xs text-muted-foreground">
                        {t("trust.autoTrustLabel")}
                      </label>
                      <Switch
                        id="tee-trust-all"
                        disabled={busy || !status || !verified}
                        checked={trustAllTee}
                        aria-label={t("trust.trustAll")}
                        onCheckedChange={checked =>
                          status &&
                          void onSavePolicy({
                            policy: { ...status.policy, mode: checked ? TEE_TRUST_MODE.TRUST_REGISTRY_ALL : TEE_TRUST_MODE.MANUAL_ALLOWLIST }
                          })
                        }
                      />
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/20 px-4 py-2 text-xs text-muted-foreground">
                    <div className="flex flex-wrap items-center gap-3">
                      {status ? (
                        <>
                          <span>{t("trust.overviewEnvironmentCount", { count: status.registry.profileCount })}</span>
                          <span className="text-border">·</span>
                          <span>{t("trust.freshness", { seconds: status.attestationMaxAgeSeconds })}</span>
                        </>
                      ) : (
                        <span>{t("trust.workerTeeSectionSubtitle")}</span>
                      )}
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-6 gap-1 px-1.5 text-xs text-muted-foreground shadow-none hover:text-foreground"
                      disabled={!status}
                      onClick={() => setReleaseOpen(true)}
                    >
                      {t("trust.overviewRelease")}
                      <ArrowUpRight className="size-3" />
                    </Button>
                  </div>

                  {status && !verified ? (
                    <ClientEmptyState
                      title={t("trust.localUnverified")}
                      description={t("trust.localUnverifiedDescription")}
                      action={
                        <Button size="sm" variant="outline" disabled={busy} onClick={onRefresh}>
                          <RefreshCcw className={busy ? "animate-spin" : undefined} />
                          {t("trust.refresh")}
                        </Button>
                      }
                    />
                  ) : status?.profiles.length ? (
                    <ul className="divide-y" aria-label={t("trust.environmentList")}>
                      {status.profiles.map(profile => {
                        const name = profile.teeProfileLabel;
                        return (
                          <li
                            key={profile.id}
                            className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-5"
                          >
                            <div className="flex min-w-0 items-start gap-3">
                              <span className="mt-0.5 text-muted-foreground">
                                <ShieldCheck className="size-4" />
                              </span>
                              <div className="min-w-0">
                                <div className="flex flex-wrap items-center gap-2">
                                  <span className="text-sm font-medium">{name}</span>
                                  <Badge variant="outline" className="font-mono text-[11px]">
                                    {profile.attestedWorkerVersion || "—"}
                                  </Badge>
                                  {profile.gitCommit ? (
                                    <CopyCommitPill
                                      commit={profile.gitCommit}
                                      copied={copiedKey === `worker-commit-${profile.id}`}
                                      onCopy={() => void copyValue(`worker-commit-${profile.id}`, profile.gitCommit!)}
                                    />
                                  ) : null}
                                </div>
                                <p className="mt-1 text-xs leading-5 text-muted-foreground">
                                  {profile.evidenceFormatLabel}
                                  <span className="mx-2 text-border">·</span>
                                  {t("trust.identityClaimCount", { count: profile.claimCount })}
                                </p>
                              </div>
                            </div>
                            <div className="flex shrink-0 flex-wrap items-center gap-4 pl-7 sm:pl-0">
                              <Button
                                size="sm"
                                variant="ghost"
                                className="h-8 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                                onClick={() => {
                                  setSelectedProfileId(profile.id);
                                  setCopyFailed(false);
                                }}
                              >
                                <ListTree className="size-3.5" />
                                {t("trust.claimsAndBuild")}
                              </Button>
                              <div className="flex items-center gap-3 border-l pl-4">
                                <span className={`text-xs ${stateColor(profile.state)}`}>
                                  {t(`trust.state.${profile.state}`)}
                                </span>
                                <Switch
                                  disabled={busy || !verified}
                                  checked={profile.state === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                  aria-label={t("trust.allowEnvironment", {
                                    name,
                                    version: profile.attestedWorkerVersion
                                  })}
                                  onCheckedChange={checked => toggleProfile(profile, checked)}
                                />
                              </div>
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  ) : (
                    <ClientEmptyState
                      title={t(status ? "trust.emptyTitle" : "trust.readingTitle")}
                      description={t(status ? "trust.emptyDescription" : "trust.readingDescription")}
                    />
                  )}
                </section>

                {/* CPA Sidecar Runtime Card (Symmetric with Worker TEE) */}
                <section className="overflow-hidden rounded-lg border bg-background/50">
                  <div className="flex flex-wrap items-start justify-between gap-4 border-b bg-card px-4 py-3.5">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <Boxes className="size-4 text-muted-foreground" />
                        <h3 className="text-sm font-semibold">{t("trust.cpaSectionTitle")}</h3>
                        <CpaAlignmentBadge kind={cpaAlignmentKind} t={translateTrust} />
                      </div>
                      <p className="mt-1 text-xs leading-5 text-muted-foreground">
                        {t(trustAllCpa ? "trust.cpaOverviewAutomatic" : "trust.cpaOverviewManual")}
                      </p>
                    </div>
                    <div className="flex shrink-0 items-center gap-2.5">
                      <label htmlFor="cpa-trust-all" className="text-xs text-muted-foreground">
                        {t("trust.autoTrustLabel")}
                      </label>
                      <Switch
                        id="cpa-trust-all"
                        disabled={busy || !status}
                        checked={trustAllCpa}
                        aria-label={t("trust.cpaTrustAll")}
                        onCheckedChange={checked =>
                          status &&
                          void onSavePolicy({
                            cpaPolicy: {
                              ...status.cpaPolicy,
                              mode: checked ? TEE_TRUST_MODE.TRUST_REGISTRY_ALL : TEE_TRUST_MODE.MANUAL_ALLOWLIST
                            }
                          })
                        }
                      />
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/20 px-4 py-2 text-xs text-muted-foreground">
                    <div className="flex flex-wrap items-center gap-3">
                      {status ? (
                        <>
                          <span>{t("trust.cpaReleaseCount", { count: cpaReleaseCount })}</span>
                          <span className="text-border">·</span>
                          <span>{t("trust.cpaAttestationMethod")}</span>
                          <span className="text-border">·</span>
                          {status.cpaRuntime?.lastObservedAtUnix ? (
                            <span className="tabular-nums">
                              {t("trust.cpaLastObservedAt", {
                                time: formatMillis(status.cpaRuntime.lastObservedAtUnix * 1000, i18n.language)
                              })}
                            </span>
                          ) : (
                            <span>{t("trust.cpaNotObservedYet")}</span>
                          )}
                        </>
                      ) : (
                        <span>{t("trust.cpaSectionSubtitle")}</span>
                      )}
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-6 gap-1 px-1.5 text-xs text-muted-foreground shadow-none hover:text-foreground"
                      disabled={!status}
                      onClick={() => setCpaReleaseOpen(true)}
                    >
                      {t("trust.overviewRelease")}
                      <ArrowUpRight className="size-3" />
                    </Button>
                  </div>

                  {hasCpaDiff ? (
                    <div className="grid gap-3 p-4 md:grid-cols-2">
                      {/* Platform Active Column */}
                      <div className="flex flex-col justify-between gap-3 rounded-lg border bg-card p-4">
                        <div className="space-y-2.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-xs font-medium text-muted-foreground">
                              {t("trust.cpaActiveRelease")}
                            </span>
                            <div className="flex items-center gap-1.5">
                              {activeSha ? (
                                <Badge variant="outline" className="border-emerald-500/30 bg-emerald-500/10 text-[11px] text-emerald-700 dark:text-emerald-400">
                                  {t("trust.releaseStatus.ACTIVE")}
                                </Badge>
                              ) : null}
                              <Badge variant="outline" className="font-mono text-[11px]">
                                {status?.cpaRuntime?.activeVersion || "—"}
                              </Badge>
                            </div>
                          </div>
                          <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                            {status?.cpaRuntime?.activeGitCommit ? (
                              <CopyCommitPill
                                commit={status.cpaRuntime.activeGitCommit}
                                copied={copiedKey === "cpa-diff-active-commit"}
                                onCopy={() =>
                                  void copyValue("cpa-diff-active-commit", status.cpaRuntime.activeGitCommit!)
                                }
                              />
                            ) : null}
                            {activeSha ? (
                              <CopyDigestPill
                                label="SHA-256"
                                value={activeSha}
                                copied={copiedKey === "cpa-diff-active-sha"}
                                onCopy={() => void copyValue("cpa-diff-active-sha", activeSha)}
                              />
                            ) : (
                              <span>—</span>
                            )}
                          </div>
                        </div>

                        {activeSha ? (
                          <div className="flex flex-wrap items-center justify-between gap-3 border-t pt-3">
                            <Button
                              size="sm"
                              variant="ghost"
                              className="h-7 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                              onClick={() => {
                                setCopyFailed(false);
                                setCpaDetailTarget({
                                  sourceLabel: t("trust.cpaActiveRelease"),
                                  releaseId: activeCpaPrimaryRelease?.releaseId ?? null,
                                  version: status?.cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || "—",
                                  buildVersion: status?.cpaRuntime?.activeVersion || activeCpaPrimaryRelease?.version || null,
                                  gitCommit: status?.cpaRuntime?.activeGitCommit || activeCpaPrimaryRelease?.gitCommit || "",
                                  binarySha256: activeSha,
                                  status: TRUST_RELEASE_STATUS.ACTIVE,
                                  createdAtMs: activeCpaPrimaryRelease?.createdAtUnixMillis ?? null,
                                  activatedAtMs: status?.cpaRuntime?.activatedAtUnixMillis ?? activeCpaPrimaryRelease?.activatedAtUnixMillis ?? null
                                });
                              }}
                            >
                              <Terminal className="size-3.5" />
                              {t("trust.cpaBuildDetailsButton")}
                            </Button>
                            <div className="flex items-center gap-2.5">
                              <span className={`text-xs ${stateColor(activeCpaState)}`}>
                                {t(`trust.state.${activeCpaState}`)}
                              </span>
                              <Switch
                                disabled={busy}
                                checked={activeCpaState === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                aria-label={t("trust.allowCpaVersion", {
                                  version: status?.cpaRuntime?.activeVersion || activeSha.slice(0, 12)
                                })}
                                onCheckedChange={checked => toggleCpaRelease(activeSha, checked)}
                              />
                            </div>
                          </div>
                        ) : null}
                      </div>

                      {/* Observed Worker Runtime Column */}
                      <div className="flex flex-col justify-between gap-3 rounded-lg border border-amber-500/40 bg-amber-500/[0.03] p-4">
                        <div className="space-y-2.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-xs font-medium text-amber-800 dark:text-amber-300">
                              {t("trust.cpaObservedRuntime")}
                            </span>
                            <div className="flex items-center gap-1.5">
                              <Badge variant="outline" className="border-amber-500/30 bg-amber-500/15 text-[11px] text-amber-700 dark:text-amber-400">
                                {t("trust.releaseStatus.OBSERVED")}
                              </Badge>
                              <Badge variant="outline" className="font-mono text-[11px]">
                                {status?.cpaRuntime?.observedVersion || t("trust.observedVersionFallback")}
                              </Badge>
                            </div>
                          </div>
                          <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                            {status?.cpaRuntime?.observedGitCommit ? (
                              <CopyCommitPill
                                commit={status.cpaRuntime.observedGitCommit}
                                copied={copiedKey === "cpa-diff-obs-commit"}
                                onCopy={() =>
                                  void copyValue("cpa-diff-obs-commit", status.cpaRuntime.observedGitCommit!)
                                }
                              />
                            ) : null}
                            {observedSha ? (
                              <CopyDigestPill
                                label="SHA-256"
                                value={observedSha}
                                copied={copiedKey === "cpa-diff-obs-sha"}
                                onCopy={() => void copyValue("cpa-diff-obs-sha", observedSha)}
                              />
                            ) : (
                              <span>{t("trust.cpaNotObservedYet")}</span>
                            )}
                          </div>
                          {status?.cpaRuntime?.previousObservedBinarySha256 ? (
                            <p className="font-mono text-[11px] text-amber-800/80 dark:text-amber-300/80">
                              {t("trust.cpaPreviousObservedLabel")}: {shortDigest(status.cpaRuntime.previousObservedBinarySha256)}
                            </p>
                          ) : null}
                        </div>

                        {observedSha ? (
                          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-amber-500/20 pt-3">
                            <Button
                              size="sm"
                              variant="ghost"
                              className="h-7 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                              onClick={() => {
                                setCopyFailed(false);
                                setCpaDetailTarget({
                                  sourceLabel: t("trust.cpaObservedRuntime"),
                                  releaseId: null,
                                  version: status?.cpaRuntime?.observedVersion || t("trust.observedVersionFallback"),
                                  buildVersion: status?.cpaRuntime?.observedVersion || null,
                                  gitCommit: status?.cpaRuntime?.observedGitCommit || "",
                                  binarySha256: observedSha,
                                  status: TRUST_RELEASE_STATUS.OBSERVED,
                                  createdAtMs: null,
                                  lastObservedAtUnix: status?.cpaRuntime?.lastObservedAtUnix ?? null,
                                  previousObservedSha: status?.cpaRuntime?.previousObservedBinarySha256 ?? null
                                });
                              }}
                            >
                              <Terminal className="size-3.5" />
                              {t("trust.cpaBuildDetailsButton")}
                            </Button>
                            <div className="flex items-center gap-2.5">
                              <span className={`text-xs ${stateColor(observedCpaState)}`}>
                                {t(`trust.state.${observedCpaState}`)}
                              </span>
                              <Switch
                                disabled={busy}
                                checked={observedCpaState === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                aria-label={t("trust.allowCpaVersion", {
                                  version: status?.cpaRuntime?.observedVersion || observedSha.slice(0, 12)
                                })}
                                onCheckedChange={checked => toggleCpaRelease(observedSha, checked)}
                              />
                            </div>
                          </div>
                        ) : null}
                      </div>
                    </div>
                  ) : unifiedCpaSha ? (
                    <ul className="divide-y">
                      <li className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-5">
                        <div className="flex min-w-0 items-start gap-3">
                          <span className="mt-0.5 text-muted-foreground">
                            <Boxes className="size-4" />
                          </span>
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-sm font-medium">
                                {unifiedCpaVersion || t("trust.observedVersionFallback")}
                              </span>
                              <Badge
                                variant="outline"
                                className={`text-[11px] ${
                                  cpaShasMatch
                                    ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400"
                                    : "text-muted-foreground"
                                }`}
                              >
                                {cpaShasMatch
                                  ? t("trust.cpaAlignment.aligned")
                                  : activeSha
                                    ? t("trust.cpaAlignment.waiting")
                                    : t("trust.releaseStatus.OBSERVED")}
                              </Badge>
                              {unifiedCpaCommit ? (
                                <CopyCommitPill
                                  commit={unifiedCpaCommit}
                                  copied={copiedKey === `cpa-commit-${unifiedCpaSha}`}
                                  onCopy={() => void copyValue(`cpa-commit-${unifiedCpaSha}`, unifiedCpaCommit)}
                                />
                              ) : null}
                            </div>
                            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
                              <CopyDigestPill
                                label="SHA-256"
                                value={unifiedCpaSha}
                                copied={copiedKey === `cpa-sha-${unifiedCpaSha}`}
                                onCopy={() => void copyValue(`cpa-sha-${unifiedCpaSha}`, unifiedCpaSha)}
                              />
                              {status?.cpaRuntime?.activatedAtUnixMillis ? (
                                <>
                                  <span className="text-border">·</span>
                                  <span className="tabular-nums">
                                    {formatMillis(status.cpaRuntime.activatedAtUnixMillis, i18n.language)}
                                  </span>
                                </>
                              ) : null}
                            </div>
                          </div>
                        </div>
                        <div className="flex shrink-0 flex-wrap items-center gap-4 pl-7 sm:pl-0">
                          <Button
                            size="sm"
                            variant="ghost"
                            className="h-8 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
                            onClick={() => {
                              setCopyFailed(false);
                              setCpaDetailTarget({
                                sourceLabel: activeSha ? t("trust.cpaActiveRelease") : t("trust.cpaObservedRuntime"),
                                releaseId: activeSha ? activeCpaPrimaryRelease?.releaseId ?? null : null,
                                version: unifiedCpaVersion || t("trust.observedVersionFallback"),
                                buildVersion: unifiedCpaVersion || null,
                                gitCommit: unifiedCpaCommit,
                                binarySha256: unifiedCpaSha,
                                status: activeSha ? TRUST_RELEASE_STATUS.ACTIVE : TRUST_RELEASE_STATUS.OBSERVED,
                                createdAtMs: activeSha ? activeCpaPrimaryRelease?.createdAtUnixMillis ?? null : null,
                                activatedAtMs: status?.cpaRuntime?.activatedAtUnixMillis ?? activeCpaPrimaryRelease?.activatedAtUnixMillis ?? null,
                                lastObservedAtUnix: status?.cpaRuntime?.lastObservedAtUnix ?? null
                              });
                            }}
                          >
                            <Terminal className="size-3.5" />
                            {t("trust.cpaBuildDetailsButton")}
                          </Button>
                          <div className="flex items-center gap-3 border-l pl-4">
                            <span className={`text-xs ${stateColor(unifiedCpaState)}`}>
                              {t(`trust.state.${unifiedCpaState}`)}
                            </span>
                            <Switch
                              disabled={busy}
                              checked={unifiedCpaState === TEE_TRUST_PROFILE_STATE.TRUSTED}
                              aria-label={t("trust.allowCpaVersion", {
                                version: unifiedCpaVersion || unifiedCpaSha.slice(0, 12)
                              })}
                              onCheckedChange={checked => toggleCpaRelease(unifiedCpaSha, checked)}
                            />
                          </div>
                        </div>
                      </li>

                      {extraActiveCpaReleases.map(item => {
                        const rowState = status?.cpaPolicy
                          ? cpaTrustStateForSha(status.cpaPolicy, item.binarySha256)
                          : item.state ?? TEE_TRUST_PROFILE_STATE.UNTRUSTED;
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
                                  <Badge variant="outline" className="border-emerald-500/30 bg-emerald-500/10 text-[11px] text-emerald-700 dark:text-emerald-400">
                                    {t("trust.releaseStatus.ACTIVE")}
                                  </Badge>
                                  {item.gitCommit ? (
                                    <CopyCommitPill
                                      commit={item.gitCommit}
                                      copied={copiedKey === `cpa-commit-${item.binarySha256}`}
                                      onCopy={() => void copyValue(`cpa-commit-${item.binarySha256}`, item.gitCommit)}
                                    />
                                  ) : null}
                                </div>
                                <div className="mt-1 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                                  <CopyDigestPill
                                    label="SHA-256"
                                    value={item.binarySha256}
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
                                onClick={() => {
                                  setCopyFailed(false);
                                  setCpaDetailTarget({
                                    sourceLabel: t("trust.cpaActiveRelease"),
                                    releaseId: item.releaseId,
                                    version: item.version,
                                    buildVersion: item.version,
                                    gitCommit: item.gitCommit,
                                    binarySha256: item.binarySha256,
                                    status: item.status,
                                    createdAtMs: item.createdAtUnixMillis,
                                    activatedAtMs: item.activatedAtUnixMillis ?? item.createdAtUnixMillis
                                  });
                                }}
                              >
                                <Terminal className="size-3.5" />
                                {t("trust.cpaBuildDetailsButton")}
                              </Button>
                              <div className="flex items-center gap-3 border-l pl-4">
                                <span className={`text-xs ${stateColor(rowState)}`}>
                                  {t(`trust.state.${rowState}`)}
                                </span>
                                <Switch
                                  disabled={busy}
                                  checked={rowState === TEE_TRUST_PROFILE_STATE.TRUSTED}
                                  aria-label={t("trust.allowCpaVersion", { version: item.version })}
                                  onCheckedChange={checked => toggleCpaRelease(item.binarySha256, checked)}
                                />
                              </div>
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  ) : (
                    <div className="px-4 py-8 text-center text-xs text-muted-foreground">{t("trust.cpaEmpty")}</div>
                  )}
                </section>
              </div>
            )
          ) : null}
        </div>
        {activeTab === TRUST_TAB.HISTORY && (
          <div className="flex min-h-0 flex-1 flex-col">
            <div className="client-controls flex flex-wrap items-center justify-between gap-2 border-b px-5 py-3">
              <div role="group" aria-label={t("trust.history.component")} className="flex flex-wrap items-center gap-1 rounded-lg bg-muted p-1">
                {([TRUST_RELEASE_HISTORY_KIND.ALL, TRUST_RELEASE_HISTORY_KIND.TEE, TRUST_RELEASE_HISTORY_KIND.CPA] as const).map(kind => (
                  <button
                    key={kind}
                    type="button"
                    aria-pressed={historyQuery.kind === kind}
                    onClick={() => setHistoryQuery(prev => ({ ...prev, kind, pageNo: 1 }))}
                    className="inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground aria-pressed:bg-card aria-pressed:text-foreground aria-pressed:shadow-sm"
                  >
                    {kind === TRUST_RELEASE_HISTORY_KIND.TEE && <ShieldCheck className="size-3.5" />}
                    {kind === TRUST_RELEASE_HISTORY_KIND.CPA && <Boxes className="size-3.5" />}
                    {t(`trust.timelineFilter.${kind}`)}
                  </button>
                ))}
              </div>
              <Select
                value={historyQuery.status || FILTER_ALL_VALUE}
                onValueChange={value => setHistoryQuery(prev => ({
                  ...prev, status: value === FILTER_ALL_VALUE ? "" : value as TrustReleaseHistoryStatusFilter, pageNo: 1
                }))}
              >
                <SelectTrigger className="h-9 w-auto min-w-32 text-xs shadow-none sm:min-w-32" aria-label={t("trust.history.status")}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={FILTER_ALL_VALUE}>{t("trust.history.statusFilter.all")}</SelectItem>
                  <SelectItem value={TRUST_RELEASE_STATUS.ACTIVE}>{t("trust.history.statusFilter.active")}</SelectItem>
                  <SelectItem value={TRUST_RELEASE_STATUS.RETIRED}>{t("trust.history.statusFilter.retired")}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            {copyFailed && !historyDetailItem && <p role="alert" className="px-5 py-2 text-xs text-destructive">{t("trust.copyFailed")}</p>}
            <div className="relative min-h-0 flex-1" aria-busy={historyLoading}>
              <div key={historyQuery.pageNo} className="@container h-full overflow-auto">
                {historyLoading && historyPage ? (
                  <div className="absolute inset-x-0 top-0 z-10 h-0.5 animate-pulse bg-primary/65" />
                ) : null}

                {historyError ? (
                  <div className="flex flex-col items-center justify-center gap-3 px-5 py-14 text-center">
                    <AlertTriangle className="size-6 text-destructive" />
                    <div className="text-sm font-medium text-foreground">{t("trust.history.loadFailed")}</div>
                    <p className="max-w-md break-words text-xs text-muted-foreground">{historyError}</p>
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => setHistoryRefreshNonce(n => n + 1)}
                    >
                      <RefreshCcw className="size-3.5" />
                      {t("trust.refresh")}
                    </Button>
                  </div>
                ) : historyLoading && !historyPage ? (
                  <div className="grid place-items-center py-20">
                    <Loader2 className="size-6 animate-spin text-muted-foreground" />
                  </div>
                ) : historyPage?.items.length ? (
                  <table aria-label={t("trust.tabs.history")} className="block w-full table-fixed text-left text-xs @min-[56rem]:table">
                    <thead className="sticky top-0 z-10 hidden bg-card text-muted-foreground @min-[56rem]:table-header-group">
                      <tr className="border-b bg-muted/40 [&_th]:px-3 [&_th]:py-2.5 [&_th]:font-medium">
                        <th scope="col" className="!pl-5">{t("trust.history.release")}</th>
                        <th scope="col" className="w-[11%]">{t("trust.history.status")}</th>
                        <th scope="col" className="w-[13rem]">{t("trust.history.digest")}</th>
                        <th scope="col" className="w-[15%]">{t("trust.history.time")}</th>
                        <th scope="col" className="w-[15rem] !pr-5 text-right">{t("trust.history.actions")}</th>
                      </tr>
                    </thead>
                    <tbody className="block @min-[56rem]:table-row-group">
                      {historyPage.items.map(item => {
                        const isTee = item.kind === TRUST_RELEASE_HISTORY_KIND.TEE;
                        const Icon = isTee ? ShieldCheck : Boxes;
                        const commit = item.gitCommit?.trim() || "";
                        const buildCmd = isTee ? workerBuildCommand(commit) : cpaBuildCommand(commit, item.version);
                        const rowKey = `${item.kind}-${item.releaseId}-${item.releaseSequence ?? 0}`;
                        const digestLabel = isTee ? t("trust.bundleSha256Label") : t("trust.binarySha256Label");
                        const commandCopied = copiedKey === `hist-cmd-${rowKey}`;
                        return (
                          <tr
                            key={rowKey}
                            className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2.5 border-b px-5 py-4 transition-colors hover:bg-muted/25 @min-[56rem]:table-row @min-[56rem]:[&_td]:px-3 @min-[56rem]:[&_td]:py-4"
                          >
                            <td className="min-w-0 @min-[56rem]:!pl-5">
                              <div className="flex items-center gap-3">
                                <span className="grid size-9 shrink-0 place-items-center rounded-lg border bg-muted/40 text-muted-foreground">
                                  <Icon className="size-4" />
                                </span>
                                <div className="min-w-0">
                                  <div className="flex flex-wrap items-baseline gap-x-1.5 text-sm font-semibold">
                                    {t(isTee ? "trust.timelineKindTee" : "trust.timelineKindCpa")}
                                    {isTee && item.releaseSequence != null && (
                                      <span className="font-mono text-xs font-normal text-muted-foreground">#{item.releaseSequence}</span>
                                    )}
                                  </div>
                                  <div className="mt-0.5 truncate text-muted-foreground" title={item.version}>{item.version}</div>
                                </div>
                              </div>
                            </td>
                            <td className="text-right @min-[56rem]:text-left">
                              <LifecycleStatusBadge status={item.status} t={translateTrust} />
                            </td>
                            <td className="col-span-2 @min-[30rem]:col-span-1">
                              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 @min-[56rem]:flex-col @min-[56rem]:items-start">
                                <button
                                  type="button"
                                  className="inline-flex items-center gap-1.5 font-mono text-xs text-muted-foreground hover:text-foreground"
                                  title={`${digestLabel} · ${item.digest}`}
                                  aria-label={t("trust.history.copyDigest", { label: digestLabel })}
                                  onClick={() => void copyValue(`hist-digest-${rowKey}`, item.digest)}
                                >
                                  <span className="@min-[56rem]:hidden">SHA-256</span>
                                  {shortDigest(item.digest)}
                                  {copiedKey === `hist-digest-${rowKey}` ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                                </button>
                                {commit && (
                                  <CopyCommitPill
                                    commit={commit}
                                    copied={copiedKey === `hist-commit-${rowKey}`}
                                    onCopy={() => void copyValue(`hist-commit-${rowKey}`, commit)}
                                  />
                                )}
                              </div>
                            </td>
                            <td className="col-span-2 tabular-nums text-muted-foreground @min-[30rem]:col-span-1 @min-[30rem]:text-right @min-[56rem]:text-left">
                              {formatMillis(item.timestampUnixMillis, i18n.language)}
                            </td>
                            <td className="col-span-2 @min-[56rem]:!pr-5">
                              <div className="flex flex-wrap items-center justify-end gap-2">
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  className="h-8 gap-1.5 px-2 text-xs text-muted-foreground"
                                  title={t("trust.copyVerifyCommand")}
                                  onClick={() => void copyValue(`hist-cmd-${rowKey}`, buildCmd)}
                                >
                                  {commandCopied ? <Check className="size-3.5 text-emerald-600" /> : <Terminal className="size-3.5" />}
                                  {t(commandCopied ? "trust.copied" : "trust.copyVerifyCommand")}
                                </Button>
                                <Button
                                  size="sm"
                                  variant="outline"
                                  className="h-8 gap-1 px-2.5 text-xs shadow-none"
                                  onClick={() => { setCopyFailed(false); setHistoryDetailItem(item); }}
                                >
                                  {t("trust.history.details")}
                                  <ChevronRight className="size-3.5" />
                                </Button>
                              </div>
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                ) : (
                  <ClientEmptyState
                    title={t("trust.releaseTimelineEmpty")}
                    description={t("trust.history.emptyDescription")}
                  />
                )}
              </div>
            </div>
            <footer className="client-pagination flex flex-wrap items-center justify-between gap-3 border-t px-5 py-3 text-xs text-muted-foreground">
              <div className="flex flex-wrap items-center gap-3">
                <span>
                  {t("trust.history.summary", {
                    first: historyFirst,
                    last: historyLast,
                    total: totalHistoryItems
                  })}
                </span>
                <Select
                  value={String(historyQuery.pageSize)}
                  onValueChange={value =>
                    setHistoryQuery(prev => ({
                      ...prev,
                      pageSize: Number(value),
                      pageNo: 1
                    }))
                  }
                >
                  <SelectTrigger className="h-8 !min-w-0 w-28 text-xs" aria-label={t("trust.history.pageSize")}>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {HISTORY_PAGE_SIZES.map(count => (
                      <SelectItem key={count} value={String(count)}>
                        {t("trust.history.perPage", { count })}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              <div className="flex items-center gap-1">
                <span className="mr-2 tabular-nums">
                  {t("trust.history.page", { page: currentHistoryPage, pages: totalHistoryPages })}
                </span>
                {[
                  { icon: ChevronsLeft, target: 1, label: "first", disabled: currentHistoryPage <= 1 },
                  { icon: ChevronLeft, target: currentHistoryPage - 1, label: "previous", disabled: currentHistoryPage <= 1 },
                  { icon: ChevronRight, target: currentHistoryPage + 1, label: "next", disabled: currentHistoryPage >= totalHistoryPages },
                  { icon: ChevronsRight, target: totalHistoryPages, label: "last", disabled: currentHistoryPage >= totalHistoryPages }
                ].map(nav => (
                  <Button
                    key={nav.label}
                    size="icon"
                    variant="ghost"
                    className="size-7"
                    title={t(`trust.history.${nav.label}`)}
                    aria-label={t(`trust.history.${nav.label}`)}
                    disabled={nav.disabled || historyLoading}
                    onClick={() =>
                      setHistoryQuery(prev => ({
                        ...prev,
                        pageNo: nav.target
                      }))
                    }
                  >
                    <nav.icon className="size-4" />
                  </Button>
                ))}
              </div>
            </footer>
          </div>
        )}
      </ClientSurface>

      {/* TEE Release Info Dialog */}
      <TeeReleaseInfoDialog
        open={releaseOpen}
        onOpenChange={setReleaseOpen}
        status={status}
        verified={verified}
        t={translateTrust}
        formatTime={value => formatPublishedAt(value, i18n.language)}
      />

      {/* CPA Release Info Dialog */}
      <CpaReleaseInfoDialog
        open={cpaReleaseOpen}
        onOpenChange={setCpaReleaseOpen}
        status={status}
        activeRelease={activeCpaPrimaryRelease}
        alignmentLabel={cpaAlignmentLabel}
        t={translateTrust}
        formatMillis={value => formatMillis(value, i18n.language)}
      />

      {/* Worker TEE Claims & Reproducible Build Dialog */}
      {selectedProfile ? (
        <Dialog open onOpenChange={open => { if (!open) setSelectedProfileId(null); }}>
          <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-3xl flex-col gap-0 p-0" closeLabel={t("trust.overviewClose")}>
            <div className="shrink-0 border-b px-5 py-4 pr-14">
              <DialogTitle>{t("trust.claimsAndBuild")}</DialogTitle>
              <DialogDescription className="mt-1 text-xs">
                {t("trust.claimsDetailsDescription", {
                  tee: selectedProfile.teeProfileLabel,
                  version: selectedProfile.attestedWorkerVersion
                })}
              </DialogDescription>
            </div>
            <div className="min-h-0 space-y-5 overflow-y-auto p-5">
              {copyFailed ? <p role="alert" className="text-xs text-destructive">{t("trust.copyFailed")}</p> : null}

              <div className="grid gap-3 rounded-lg border bg-muted/20 p-3.5 sm:grid-cols-2">
                <DigestLine
                  label={t("trust.gitCommitLabel")}
                  value={selectedProfile.gitCommit}
                  copied={copiedKey === `${selectedProfile.id}:commit`}
                  onCopy={() => selectedProfile.gitCommit && void copyValue(`${selectedProfile.id}:commit`, selectedProfile.gitCommit)}
                />
                <DigestLine
                  label={t("trust.claimsHash")}
                  value={selectedProfile.claimsHash}
                  copied={copiedKey === `${selectedProfile.id}:hash`}
                  onCopy={() => selectedProfile.claimsHash && void copyValue(`${selectedProfile.id}:hash`, selectedProfile.claimsHash)}
                />
              </div>

              <div className="rounded-lg border bg-card p-3.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5 text-xs font-medium">
                    <Terminal className="size-3.5 text-muted-foreground" />
                    {t("trust.reproducibleWorkerTitle")}
                  </span>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7 gap-1 px-2 text-xs shadow-none"
                    onClick={() => void copyValue(`${selectedProfile.id}:build`, workerBuildCommand(selectedProfile.gitCommit || ""))}
                  >
                    {copiedKey === `${selectedProfile.id}:build` ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                    {t(copiedKey === `${selectedProfile.id}:build` ? "trust.copied" : "trust.copyVerifyCommand")}
                  </Button>
                </div>
                <code className="mt-2 block break-all rounded border bg-muted/40 px-3 py-2 font-mono text-[11px] leading-5 text-muted-foreground">
                  {workerBuildCommand(selectedProfile.gitCommit || "")}
                </code>
              </div>

              <div className="overflow-hidden rounded-lg border">
                <div className="border-b bg-muted/30 px-3.5 py-2 text-xs font-medium text-muted-foreground">
                  {t("trust.signedClaimsDescription")}
                </div>
                <div className="divide-y">
                  {selectedProfile.claims.length ? (
                    selectedProfile.claims.map(claim => {
                      const key = `${selectedProfile.id}:claim:${claim.name}`;
                      return (
                        <div
                          key={claim.name}
                          className="flex flex-col gap-1.5 px-3.5 py-2.5 sm:flex-row sm:items-center sm:justify-between sm:gap-4"
                        >
                          <span className="shrink-0 font-mono text-xs font-medium text-foreground">{claim.name}</span>
                          <div className="flex min-w-0 items-center gap-2">
                            <span className="break-all font-mono text-xs text-muted-foreground">{claim.value}</span>
                            <Button
                              size="icon"
                              variant="ghost"
                              className="size-6 shrink-0 shadow-none"
                              aria-label={t("trust.copyClaimValue")}
                              onClick={() => void copyValue(key, claim.value)}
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
                onClick={() => void copyValue(`${selectedProfile.id}:all`, claimsText)}
              >
                {copiedKey === `${selectedProfile.id}:all` ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                {t(copiedKey === `${selectedProfile.id}:all` ? "trust.copiedAllClaims" : "trust.copyAllClaims")}
              </Button>
              <DialogClose asChild>
                <Button size="sm" variant="outline" className="shadow-none">{t("trust.overviewClose")}</Button>
              </DialogClose>
            </div>
          </DialogContent>
        </Dialog>
      ) : null}

      {/* CPA Sidecar Build & Reproducible Verification Dialog */}
      {cpaDetailTarget ? (
        <Dialog open onOpenChange={open => { if (!open) setCpaDetailTarget(null); }}>
          <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-2xl flex-col gap-0 p-0" closeLabel={t("trust.overviewClose")}>
            <div className="shrink-0 border-b px-5 py-4 pr-14">
              <DialogTitle>{t("trust.cpaBuildDetailsTitle")}</DialogTitle>
              <DialogDescription className="mt-1 text-xs">
                {cpaDetailTarget.sourceLabel} · {cpaDetailTarget.version}
              </DialogDescription>
            </div>
            <div className="min-h-0 space-y-5 overflow-y-auto p-5">
              {copyFailed ? <p role="alert" className="text-xs text-destructive">{t("trust.copyFailed")}</p> : null}

              <div className="space-y-3 rounded-lg border bg-muted/20 p-3.5">
                {cpaDetailTarget.releaseId ? (
                  <DigestLine
                    label={t("trust.releaseIdLabel")}
                    value={cpaDetailTarget.releaseId}
                    copied={copiedKey === "cpa-modal-release-id"}
                    onCopy={() => cpaDetailTarget.releaseId && void copyValue("cpa-modal-release-id", cpaDetailTarget.releaseId)}
                  />
                ) : null}
                <DigestLine
                  label={t("trust.gitCommitLabel")}
                  value={cpaDetailTarget.gitCommit}
                  copied={copiedKey === "cpa-modal-commit"}
                  onCopy={() => cpaDetailTarget.gitCommit && void copyValue("cpa-modal-commit", cpaDetailTarget.gitCommit)}
                />
                <DigestLine
                  label={t("trust.binarySha256Label")}
                  value={cpaDetailTarget.binarySha256}
                  copied={copiedKey === "cpa-modal-sha"}
                  onCopy={() => cpaDetailTarget.binarySha256 && void copyValue("cpa-modal-sha", cpaDetailTarget.binarySha256)}
                />
                {cpaDetailTarget.previousObservedSha ? (
                  <DigestLine
                    label={t("trust.cpaPreviousObservedLabel")}
                    value={cpaDetailTarget.previousObservedSha}
                    copied={copiedKey === "cpa-modal-prev-sha"}
                    onCopy={() =>
                      cpaDetailTarget.previousObservedSha &&
                      void copyValue("cpa-modal-prev-sha", cpaDetailTarget.previousObservedSha)
                    }
                  />
                ) : null}
                <div className="grid gap-3 border-t pt-3 sm:grid-cols-2">
                  {cpaDetailTarget.createdAtMs ? (
                    <div className="space-y-0.5">
                      <div className="text-[11px] text-muted-foreground">{t("trust.cpaCreatedAtLabel")}</div>
                      <div className="text-xs tabular-nums">
                        {formatMillis(cpaDetailTarget.createdAtMs, i18n.language)}
                      </div>
                    </div>
                  ) : null}
                  {cpaDetailTarget.activatedAtMs ? (
                    <div className="space-y-0.5">
                      <div className="text-[11px] text-muted-foreground">{t("trust.publishedAt")}</div>
                      <div className="text-xs tabular-nums">
                        {formatMillis(cpaDetailTarget.activatedAtMs, i18n.language)}
                      </div>
                    </div>
                  ) : null}
                  {cpaDetailTarget.lastObservedAtUnix ? (
                    <div className="space-y-0.5">
                      <div className="text-[11px] text-muted-foreground">{t("trust.cpaLastObservedLabel")}</div>
                      <div className="text-xs tabular-nums">
                        {formatMillis(cpaDetailTarget.lastObservedAtUnix * 1000, i18n.language)}
                      </div>
                    </div>
                  ) : null}
                </div>
              </div>

              <div className="rounded-lg border bg-card p-3.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5 text-xs font-medium">
                    <Terminal className="size-3.5 text-muted-foreground" />
                    {t("trust.reproducibleCpaTitle")}
                  </span>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7 gap-1 px-2 text-xs shadow-none"
                    onClick={() => void copyValue("cpa-modal-cmd", cpaBuildCommand(cpaDetailTarget.gitCommit, cpaDetailTarget.buildVersion))}
                  >
                    {copiedKey === "cpa-modal-cmd" ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                    {t(copiedKey === "cpa-modal-cmd" ? "trust.copied" : "trust.copyVerifyCommand")}
                  </Button>
                </div>
                <code className="mt-2 block break-all rounded border bg-muted/40 px-3 py-2 font-mono text-[11px] leading-5 text-muted-foreground">
                  {cpaBuildCommand(cpaDetailTarget.gitCommit, cpaDetailTarget.buildVersion)}
                </code>
              </div>
            </div>
            <div className="flex shrink-0 justify-end border-t px-5 py-3">
              <DialogClose asChild>
                <Button size="sm" variant="outline" className="shadow-none">{t("trust.overviewClose")}</Button>
              </DialogClose>
            </div>
          </DialogContent>
        </Dialog>
      ) : null}

      {/* Release History Item Details Dialog */}
      {historyDetailItem ? (
        <Dialog open onOpenChange={open => { if (!open) setHistoryDetailItem(null); }}>
          <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-2xl flex-col gap-0 p-0" closeLabel={t("trust.overviewClose")}>
            <div className="shrink-0 border-b px-5 py-4 pr-14">
              <div className="flex flex-wrap items-center gap-2">
                <DialogTitle>{t("trust.history.detailDialogTitle")}</DialogTitle>
                <LifecycleStatusBadge status={historyDetailItem.status} t={translateTrust} />
              </div>
              <DialogDescription className="mt-1 break-all text-xs">
                {historyDetailItem.kind === TRUST_RELEASE_HISTORY_KIND.TEE
                  ? historyDetailItem.releaseSequence
                    ? `${t("trust.timelineKindTee")} #${historyDetailItem.releaseSequence} · ${historyDetailItem.version}`
                    : `${t("trust.timelineKindTee")} · ${historyDetailItem.version}`
                  : `${t("trust.timelineKindCpa")} · ${historyDetailItem.version}`}
              </DialogDescription>
            </div>
            <div className="min-h-0 space-y-5 overflow-y-auto p-5">
              {copyFailed ? <p role="alert" className="text-xs text-destructive">{t("trust.copyFailed")}</p> : null}

              <div className="space-y-3 rounded-lg border bg-muted/20 p-3.5">
                <DigestLine
                  label={t("trust.gitCommitLabel")}
                  value={historyDetailItem.gitCommit}
                  copied={copiedKey === "hist-modal-commit"}
                  onCopy={() => historyDetailItem.gitCommit && void copyValue("hist-modal-commit", historyDetailItem.gitCommit)}
                />
                <DigestLine
                  label={historyDetailItem.kind === TRUST_RELEASE_HISTORY_KIND.TEE ? t("trust.bundleSha256Label") : t("trust.binarySha256Label")}
                  value={historyDetailItem.digest}
                  copied={copiedKey === "hist-modal-digest"}
                  onCopy={() => void copyValue("hist-modal-digest", historyDetailItem.digest)}
                />
                {historyDetailItem.registrySha256 ? (
                  <DigestLine
                    label={t("trust.history.registrySha256Label")}
                    value={historyDetailItem.registrySha256}
                    copied={copiedKey === "hist-modal-registry-sha"}
                    onCopy={() =>
                      historyDetailItem.registrySha256 &&
                      void copyValue("hist-modal-registry-sha", historyDetailItem.registrySha256)
                    }
                  />
                ) : null}
                <div className="grid gap-3 border-t pt-3 sm:grid-cols-2">
                  <div className="space-y-0.5">
                    <div className="text-[11px] text-muted-foreground">{t("trust.history.issuedAtLabel")}</div>
                    <div className="text-xs tabular-nums">
                      {historyDetailItem.issuedAtUnixMillis
                        ? formatMillis(historyDetailItem.issuedAtUnixMillis, i18n.language)
                        : "—"}
                    </div>
                  </div>
                  <div className="space-y-0.5">
                    <div className="text-[11px] text-muted-foreground">{t("trust.publishedAt")}</div>
                    <div className="text-xs tabular-nums">
                      {formatMillis(
                        historyDetailItem.publishedAtUnixMillis ?? historyDetailItem.timestampUnixMillis,
                        i18n.language
                      )}
                    </div>
                  </div>
                </div>
              </div>

              <div className="rounded-lg border bg-card p-3.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5 text-xs font-medium">
                    <Terminal className="size-3.5 text-muted-foreground" />
                    {historyDetailItem.kind === TRUST_RELEASE_HISTORY_KIND.TEE
                      ? t("trust.reproducibleWorkerTitle")
                      : t("trust.reproducibleCpaTitle")}
                  </span>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7 gap-1 px-2 text-xs shadow-none"
                    onClick={() => {
                      const cmd =
                        historyDetailItem.kind === TRUST_RELEASE_HISTORY_KIND.TEE
                          ? workerBuildCommand(historyDetailItem.gitCommit || "")
                          : cpaBuildCommand(historyDetailItem.gitCommit || "", historyDetailItem.version);
                      void copyValue("hist-modal-cmd", cmd);
                    }}
                  >
                    {copiedKey === "hist-modal-cmd" ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                    {t(copiedKey === "hist-modal-cmd" ? "trust.copied" : "trust.copyVerifyCommand")}
                  </Button>
                </div>
                <code className="mt-2 block break-all rounded border bg-muted/40 px-3 py-2 font-mono text-[11px] leading-5 text-muted-foreground">
                  {historyDetailItem.kind === TRUST_RELEASE_HISTORY_KIND.TEE
                    ? workerBuildCommand(historyDetailItem.gitCommit || "")
                    : cpaBuildCommand(historyDetailItem.gitCommit || "", historyDetailItem.version)}
                </code>
              </div>
            </div>
            <div className="flex shrink-0 justify-end border-t px-5 py-3">
              <DialogClose asChild>
                <Button size="sm" variant="outline" className="shadow-none">{t("trust.overviewClose")}</Button>
              </DialogClose>
            </div>
          </DialogContent>
        </Dialog>
      ) : null}
    </div>
  );
}

function CpaAlignmentBadge({
  kind,
  t
}: {
  kind: CpaAlignmentKind;
  t: (key: string) => string;
}) {
  if (kind === CPA_ALIGNMENT_KIND.BLOCKED) {
    return (
      <span className="inline-flex items-center gap-1 rounded-full bg-destructive/10 px-2 py-0.5 text-[11px] font-medium text-destructive">
        <ShieldOff className="size-3" />
        {t("cpaAlignment.blocked")}
      </span>
    );
  }
  if (kind === CPA_ALIGNMENT_KIND.CHANGED) {
    return (
      <span className="inline-flex items-center gap-1 rounded-full bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-700 dark:text-amber-400">
        <AlertTriangle className="size-3" />
        {t("cpaAlignment.changed")}
      </span>
    );
  }
  if (kind === CPA_ALIGNMENT_KIND.ALIGNED) {
    return (
      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-400">
        <CheckCircle2 className="size-3" />
        {t("cpaAlignment.aligned")}
      </span>
    );
  }
  if (kind === CPA_ALIGNMENT_KIND.WAITING) {
    return (
      <span className="inline-flex items-center gap-1 rounded-full bg-muted px-2 py-0.5 text-[11px] font-medium text-muted-foreground">
        <Clock className="size-3" />
        {t("cpaAlignment.waiting")}
      </span>
    );
  }
  return (
    <span className="inline-flex items-center gap-1 rounded-full bg-muted px-2 py-0.5 text-[11px] font-medium text-muted-foreground">
      <Boxes className="size-3" />
      {t("cpaNotObservedYet")}
    </span>
  );
}

function LifecycleStatusBadge({
  status,
  t
}: {
  status: string;
  t: (key: string) => string;
}) {
  const normalized = status.trim().toUpperCase();
  const label = formatReleaseStatus(status, t);
  if (normalized === TRUST_RELEASE_STATUS.ACTIVE) {
    return (
      <Badge
        variant="outline"
        className="border-emerald-500/30 bg-emerald-500/10 text-[11px] text-emerald-700 dark:text-emerald-400"
      >
        {label}
      </Badge>
    );
  }
  if (normalized === TRUST_RELEASE_STATUS.REVOKED) {
    return (
      <Badge
        variant="outline"
        className="border-destructive/30 bg-destructive/10 text-[11px] text-destructive"
      >
        {label}
      </Badge>
    );
  }
  return (
    <Badge variant="secondary" className="text-[11px] text-muted-foreground">
      {label}
    </Badge>
  );
}

function CopyCommitPill({
  commit,
  copied,
  onCopy
}: {
  commit: string;
  copied: boolean;
  onCopy: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onCopy}
      className="inline-flex items-center gap-1 rounded border bg-muted/50 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground hover:text-foreground"
      title={commit}
    >
      <GitCommitHorizontal className="size-3" />
      {commit.slice(0, 10)}
      {copied ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}
    </button>
  );
}

function CopyDigestPill({
  label,
  value,
  copied,
  onCopy
}: {
  label: string;
  value: string;
  copied: boolean;
  onCopy: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onCopy}
      className="inline-flex items-center gap-1 font-mono text-xs text-muted-foreground hover:text-foreground"
      title={value}
    >
      <span>
        {label}: {shortDigest(value)}
      </span>
      {copied ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}
    </button>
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

const KNOWN_RELEASE_STATUSES = new Set<string>([
  TRUST_RELEASE_STATUS.OBSERVED,
  TRUST_RELEASE_STATUS.ACTIVE,
  TRUST_RELEASE_STATUS.UPLOADED,
  TRUST_RELEASE_STATUS.DEPRECATED,
  TRUST_RELEASE_STATUS.RETIRED,
  TRUST_RELEASE_STATUS.PUBLISHED,
  TRUST_RELEASE_STATUS.REVOKED,
  TRUST_RELEASE_STATUS.DRAFT,
  TRUST_RELEASE_STATUS.CANDIDATE,
]);

function formatReleaseStatus(status: string, t: (key: string) => string) {
  const normalized = status.trim().toUpperCase();
  if (KNOWN_RELEASE_STATUSES.has(normalized)) {
    return t(`releaseStatus.${normalized}`);
  }
  return status;
}

function cpaTrustStateForSha(cpaPolicy: CpaTrustPolicy, sha256: string): TeeTrustProfileState {
  const normalized = sha256.trim().toLowerCase();
  if (!normalized) return TEE_TRUST_PROFILE_STATE.UNTRUSTED;
  if (cpaPolicy.blockedCpaSha256s.some(item => item.trim().toLowerCase() === normalized)) {
    return TEE_TRUST_PROFILE_STATE.BLOCKED;
  }
  if (cpaPolicy.mode !== TEE_TRUST_MODE.MANUAL_ALLOWLIST) {
    return TEE_TRUST_PROFILE_STATE.TRUSTED;
  }
  if (cpaPolicy.trustedCpaSha256s.some(item => item.trim().toLowerCase() === normalized)) {
    return TEE_TRUST_PROFILE_STATE.TRUSTED;
  }
  return TEE_TRUST_PROFILE_STATE.UNTRUSTED;
}

function stateColor(state: TeeTrustProfileState) {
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

function workerBuildCommand(gitCommit: string) {
  const ref = gitCommit.trim() || "<worker-git-commit>";
  return `git checkout ${ref} && ./scripts/build/worker/build-primerouter-snp-attested-worker-appliance-docker.sh`;
}

function cpaBuildCommand(gitCommit: string, version?: string | null) {
  const ref = gitCommit.trim() || "<cpa-git-commit>";
  const ver = version?.trim() || "<cpa-version>";
  return `git checkout ${ref} && CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath -buildvcs=false -ldflags="-s -w -buildid= -X main.version=${ver} -X main.gitCommit=${ref}" -o primerouter-cpa-sidecar ./cmd/primerouter-cpa-sidecar && sha256sum primerouter-cpa-sidecar`;
}

function formatPublishedAt(value: string | null | undefined, locale: string) {
  if (!value) return "-";
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? value
    : date.toLocaleString(locale, {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit"
      });
}

function formatMillis(value: number, locale: string) {
  if (!Number.isFinite(value) || value <= 0) return "—";
  return new Date(value).toLocaleString(locale, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit"
  });
}

function unique(values: string[]) {
  return Array.from(new Set(values.map(value => value.trim()).filter(Boolean)));
}
