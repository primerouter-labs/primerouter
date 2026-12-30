import { useState } from "react";
import {
  AlertTriangle,
  Binary,
  Boxes,
  CircleHelp,
  Code2,
  Fingerprint,
  History,
  RefreshCcw,
  ShieldCheck,
  ShieldOff,
  Trash2
} from "lucide-react";
import { Button } from "../../components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import type { CpaReleaseHistoryEntry, TeeTrustStatus } from "../../api";
import { TEE_REGISTRY_ERROR_CODE, TEE_TRUST_TAB, type TeeTrustTab } from "../../constants/domain";

type Translate = (key: string, options?: Record<string, unknown>) => string;

export { TEE_TRUST_TAB, type TeeTrustTab };

export type StalePolicySummary = {
  totalCount: number;
  teeCount: number;
  cpaCount: number;
};

export function TeeTrustOverview({
  status,
  busy,
  activeTab,
  onTabChange,
  staleSummary,
  clearingStale,
  onClearStaleRules,
  t,
  onRefresh
}: {
  status: TeeTrustStatus | null;
  busy: boolean;
  activeTab: TeeTrustTab;
  onTabChange: (tab: TeeTrustTab) => void;
  staleSummary: StalePolicySummary;
  clearingStale: boolean;
  onClearStaleRules: () => void;
  t: Translate;
  onRefresh: () => void;
}) {
  const [helpOpen, setHelpOpen] = useState(false);

  const cpaRuntime = status?.cpaRuntime;
  const activeSha = cpaRuntime?.activeBinarySha256?.trim().toLowerCase() || null;
  const observedSha = cpaRuntime?.observedBinarySha256?.trim().toLowerCase() || null;
  const hasRegistryMismatch = Boolean(activeSha && observedSha && activeSha !== observedSha);
  const showCpaAlert = Boolean(cpaRuntime?.hotSwapDetected || hasRegistryMismatch);
  const hasPreviousObserved = Boolean(cpaRuntime?.previousObservedBinarySha256?.trim());
  const registryUnverified = Boolean(status && !status.registry.verified);
  const registryErrorCode = status?.registry.errorCode ?? TEE_REGISTRY_ERROR_CODE.REGISTRY_UNAVAILABLE;

  const steps = [
    { icon: Code2, title: "verificationSource", description: "overviewSourceDescription" },
    { icon: Binary, title: "verificationBuild", description: "overviewBuildDescription" },
    { icon: Fingerprint, title: "verificationAttestation", description: "overviewEvidenceDescription" },
    { icon: Boxes, title: "verificationCpaTitle", description: "overviewCpaDescription" }
  ];

  return (
    <>
      <div className="shrink-0 border-b">
        <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-3.5">
          <div className="min-w-0">
            <h2 className="flex items-center gap-2 text-sm font-semibold">
              <ShieldCheck className="size-4 text-muted-foreground" />
              {t("title")}
            </h2>
            <p className="mt-0.5 text-xs leading-5 text-muted-foreground">{t("overviewDescription")}</p>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <Button
              size="sm"
              variant="ghost"
              className="h-8 gap-1.5 px-2 text-xs text-muted-foreground shadow-none"
              onClick={() => setHelpOpen(true)}
            >
              <CircleHelp className="size-3.5" />
              {t("overviewLearnMore")}
            </Button>
            <Button
              size="sm"
              variant="outline"
              className="h-8 gap-1.5 text-xs shadow-none"
              disabled={busy}
              onClick={onRefresh}
            >
              <RefreshCcw className={`size-3.5 ${busy ? "animate-spin" : ""}`} />
              {t("overviewRefresh")}
            </Button>
          </div>
        </div>

        {showCpaAlert ? (
          <div className="flex items-start gap-3 border-t border-amber-500/30 bg-amber-500/10 px-5 py-3 text-xs">
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />
            <div className="min-w-0 space-y-0.5">
              <div className="font-semibold text-amber-800 dark:text-amber-300">
                {t(hasPreviousObserved ? "cpaHotSwapDetectedTitle" : "cpaMismatchDetectedTitle")}
              </div>
              <p className="leading-5 text-amber-900/90 dark:text-amber-200/90">
                {hasPreviousObserved
                  ? t("cpaHotSwapDetectedDescription", {
                      previous: shortDigest(cpaRuntime?.previousObservedBinarySha256),
                      current: shortDigest(cpaRuntime?.observedBinarySha256)
                    })
                  : t("cpaMismatchDetectedDescription", {
                      active: shortDigest(cpaRuntime?.activeBinarySha256),
                      observed: shortDigest(cpaRuntime?.observedBinarySha256)
                    })}
              </p>
            </div>
          </div>
        ) : null}

        {registryUnverified ? (
          <div className="flex items-start gap-3 border-t border-destructive/25 bg-destructive/10 px-5 py-3 text-xs">
            <ShieldOff className="mt-0.5 size-4 shrink-0 text-destructive" />
            <div className="min-w-0 space-y-0.5">
              <div className="font-semibold text-destructive">{t(`errors.${registryErrorCode}.title`)}</div>
              <p className="leading-5 text-destructive/90">{t(`errors.${registryErrorCode}.description`)}</p>
            </div>
          </div>
        ) : null}

        {staleSummary.totalCount > 0 ? (
          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-amber-500/25 bg-muted/40 px-5 py-2.5 text-xs">
            <div className="flex min-w-0 items-start gap-2.5">
              <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-amber-600 dark:text-amber-400" />
              <div className="min-w-0">
                <span className="font-medium text-foreground">{t("stalePolicyNoticeTitle")}</span>
                <span className="mx-1.5 text-muted-foreground">·</span>
                <span className="text-muted-foreground">
                  {t("stalePolicyNoticeDescription", { count: staleSummary.totalCount })}
                </span>
              </div>
            </div>
            <Button
              size="sm"
              variant="outline"
              className="h-7 shrink-0 gap-1.5 px-2.5 text-xs shadow-none"
              disabled={busy || clearingStale}
              onClick={onClearStaleRules}
            >
              <Trash2 className="size-3" />
              {t("clearStaleRules")}
            </Button>
          </div>
        ) : null}

        <div className="flex items-center gap-1 border-t bg-muted/15 px-5" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === TEE_TRUST_TAB.RUNTIME}
            onClick={() => onTabChange(TEE_TRUST_TAB.RUNTIME)}
            className={`-mb-px inline-flex items-center gap-1.5 border-b-2 px-3 py-2.5 text-xs font-medium transition-colors ${
              activeTab === TEE_TRUST_TAB.RUNTIME
                ? "border-primary text-foreground"
                : "border-transparent text-muted-foreground hover:text-foreground"
            }`}
          >
            <ShieldCheck className="size-3.5" />
            {t("tabRuntime")}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === TEE_TRUST_TAB.HISTORY}
            onClick={() => onTabChange(TEE_TRUST_TAB.HISTORY)}
            className={`-mb-px inline-flex items-center gap-1.5 border-b-2 px-3 py-2.5 text-xs font-medium transition-colors ${
              activeTab === TEE_TRUST_TAB.HISTORY
                ? "border-primary text-foreground"
                : "border-transparent text-muted-foreground hover:text-foreground"
            }`}
          >
            <History className="size-3.5" />
            {t("tabHistory")}
          </button>
        </div>
      </div>

      <Dialog open={helpOpen} onOpenChange={setHelpOpen}>
        <DialogContent className="flex max-h-[calc(100dvh-3rem)] max-w-xl flex-col gap-0 p-0" closeLabel={t("overviewClose")}>
          <div className="shrink-0 border-b px-5 py-4 pr-14">
            <DialogTitle>{t("verificationTitle")}</DialogTitle>
            <DialogDescription className="mt-2 text-xs leading-5">{t("overviewVerificationIntro")}</DialogDescription>
          </div>
          <div className="min-h-0 overflow-y-auto px-5 py-2">
            {steps.map(({ icon: Icon, title, description }, index) => (
              <div key={title} className="flex gap-3 border-b py-4 last:border-b-0">
                <span className="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted text-muted-foreground">
                  <Icon className="size-3.5" />
                </span>
                <div className="min-w-0">
                  <h3 className="text-sm font-medium">
                    <span className="mr-2 font-mono text-xs text-muted-foreground">0{index + 1}</span>
                    {t(title)}
                  </h3>
                  <p className="mt-1 text-xs leading-5 text-muted-foreground">{t(description)}</p>
                </div>
              </div>
            ))}
            <p className="border-t py-4 text-xs leading-5 text-muted-foreground">{t("overviewDevelopmentEvidence")}</p>
          </div>
          <div className="flex shrink-0 justify-end border-t px-5 py-3">
            <DialogClose asChild>
              <Button size="sm" variant="outline" className="shadow-none">{t("overviewClose")}</Button>
            </DialogClose>
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}

export function ReleaseInfoDialog({
  open,
  onOpenChange,
  status,
  t,
  formatTime
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  status: TeeTrustStatus | null;
  t: Translate;
  formatTime: (value: string) => string;
}) {
  const verified = status?.registry.verified === true;
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-xl gap-0 p-0" closeLabel={t("overviewClose")}>
        <div className="border-b px-5 py-4 pr-14">
          <DialogTitle>{t("overviewRelease")}</DialogTitle>
          <DialogDescription className="mt-2 text-xs leading-5">{t("overviewReleaseDescription")}</DialogDescription>
        </div>
        <dl className="space-y-4 p-5 text-sm">
          <div>
            <dt className="text-xs text-muted-foreground">{t("overviewVersion")}</dt>
            <dd className="mt-1.5 break-all font-mono text-xs leading-5">{status?.registry.version || "—"}</dd>
          </div>
          <div className="grid grid-cols-2 gap-4">
            <div>
              <dt className="text-xs text-muted-foreground">{t("publishedAt")}</dt>
              <dd className="mt-1.5 text-xs">{status?.registry.publishedAt ? formatTime(status.registry.publishedAt) : "—"}</dd>
            </div>
            <div>
              <dt className="text-xs text-muted-foreground">{t("overviewVerificationStatus")}</dt>
              <dd className="mt-1.5 text-xs">{t(verified ? "overviewSignatureVerified" : "registryUnverified")}</dd>
            </div>
          </div>
        </dl>
        <div className="flex justify-end border-t px-5 py-3">
          <DialogClose asChild>
            <Button size="sm" variant="outline" className="shadow-none">{t("overviewClose")}</Button>
          </DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}

export function CpaReleaseInfoDialog({
  open,
  onOpenChange,
  status,
  activeRelease,
  alignmentLabel,
  t,
  formatMillis
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  status: TeeTrustStatus | null;
  activeRelease: CpaReleaseHistoryEntry | null;
  alignmentLabel: string;
  t: Translate;
  formatMillis: (value: number) => string;
}) {
  const cpaRuntime = status?.cpaRuntime;
  const activeVersion = cpaRuntime?.activeVersion || activeRelease?.version || cpaRuntime?.observedVersion || "—";
  const activatedAtMs = cpaRuntime?.activatedAtUnixMillis ?? activeRelease?.activatedAtUnixMillis ?? null;
  const createdAtMs = activeRelease?.createdAtUnixMillis ?? null;
  const lastObservedMs = cpaRuntime?.lastObservedAtUnix ? cpaRuntime.lastObservedAtUnix * 1000 : null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-xl gap-0 p-0" closeLabel={t("overviewClose")}>
        <div className="border-b px-5 py-4 pr-14">
          <DialogTitle>{t("cpaReleaseInfoTitle")}</DialogTitle>
          <DialogDescription className="mt-2 text-xs leading-5">{t("cpaReleaseInfoDescription")}</DialogDescription>
        </div>
        <dl className="space-y-4 p-5 text-sm">
          <div>
            <dt className="text-xs text-muted-foreground">{t("historyReleaseIdLabel")}</dt>
            <dd className="mt-1.5 break-all font-mono text-xs leading-5">{activeRelease?.releaseId || "—"}</dd>
          </div>
          <div className="grid grid-cols-2 gap-4">
            <div>
              <dt className="text-xs text-muted-foreground">{t("cpaActiveRelease")}</dt>
              <dd className="mt-1.5 font-mono text-xs">{activeVersion}</dd>
            </div>
            <div>
              <dt className="text-xs text-muted-foreground">{t("cpaVerificationStatusLabel")}</dt>
              <dd className="mt-1.5 text-xs">{alignmentLabel}</dd>
            </div>
          </div>
          <div className="grid grid-cols-2 gap-4">
            <div>
              <dt className="text-xs text-muted-foreground">{t("cpaAttestationSourceLabel")}</dt>
              <dd className="mt-1.5 text-xs">{t("cpaAttestationMethod")}</dd>
            </div>
            <div>
              <dt className="text-xs text-muted-foreground">{t("cpaLastObservedLabel")}</dt>
              <dd className="mt-1.5 text-xs tabular-nums">
                {lastObservedMs ? formatMillis(lastObservedMs) : t("cpaNotObservedYet")}
              </dd>
            </div>
          </div>
          <div className="grid grid-cols-2 gap-4">
            <div>
              <dt className="text-xs text-muted-foreground">{t("cpaCreatedAtLabel")}</dt>
              <dd className="mt-1.5 text-xs tabular-nums">{createdAtMs ? formatMillis(createdAtMs) : "—"}</dd>
            </div>
            <div>
              <dt className="text-xs text-muted-foreground">{t("historyPublishedAtLabel")}</dt>
              <dd className="mt-1.5 text-xs tabular-nums">{activatedAtMs ? formatMillis(activatedAtMs) : "—"}</dd>
            </div>
          </div>
        </dl>
        <div className="flex justify-end border-t px-5 py-3">
          <DialogClose asChild>
            <Button size="sm" variant="outline" className="shadow-none">{t("overviewClose")}</Button>
          </DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function shortDigest(value?: string | null) {
  const trimmed = value?.trim();
  if (!trimmed) return "—";
  if (trimmed.length <= 20) return trimmed;
  return `${trimmed.slice(0, 12)}...${trimmed.slice(-8)}`;
}
