import { useState } from "react";
import {
  AlertTriangle,
  Binary,
  Boxes,
  CircleHelp,
  Code2,
  Fingerprint,
  RefreshCcw,
  ShieldCheck,
  Trash2
} from "lucide-react";
import { Button } from "../../components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import type { ClientCpaReleaseHistoryItem, TeeTrustStatus } from "../../shared/api/types";

export type TrustTranslate = (key: string, options?: Record<string, unknown>) => string;

export function TeeTrustOverview({
  status,
  busy,
  refreshBusy,
  t,
  onRefresh,
  staleTeeIds,
  staleCpaShas,
  onCleanupStale
}: {
  status: TeeTrustStatus | null;
  busy: boolean;
  refreshBusy: boolean;
  t: TrustTranslate;
  onRefresh: () => void;
  staleTeeIds: string[];
  staleCpaShas: string[];
  onCleanupStale: () => void;
}) {
  const [helpOpen, setHelpOpen] = useState(false);
  const verified = status?.registry.verified === true;
  const activeSha = status?.cpaRuntime?.activeBinarySha256?.trim() ?? "";
  const observedSha = status?.cpaRuntime?.observedBinarySha256?.trim() ?? "";
  const previousSha = status?.cpaRuntime?.previousObservedBinarySha256?.trim() ?? "";
  const cpaMismatch = Boolean(activeSha && observedSha && activeSha.toLowerCase() !== observedSha.toLowerCase());
  const showCpaAlert = Boolean(status?.cpaRuntime?.hotSwapDetected || cpaMismatch);
  const showRegistryAlert = Boolean(status && (!verified || status.errors.length > 0));
  const hasStalePolicy = staleTeeIds.length > 0 || staleCpaShas.length > 0;

  const steps = [
    { icon: Code2, title: "verificationSource", description: "overviewSourceDescription" },
    { icon: Binary, title: "verificationBuild", description: "overviewBuildDescription" },
    { icon: Fingerprint, title: "verificationAttestation", description: "overviewEvidenceDescription" },
    { icon: Boxes, title: "verificationCpaTitle", description: "overviewCpaDescription" }
  ];

  const cpaAlertDescription = previousSha
    ? t("cpaHotSwapDetectedDescription", {
        previous: shortDigest(previousSha),
        current: shortDigest(observedSha)
      })
    : cpaMismatch
      ? t("cpaMismatchDetectedDescription", {
          active: shortDigest(activeSha),
          observed: shortDigest(observedSha)
        })
      : t("cpaHotSwapDetectedFallback");

  const staleSummaryItems = [
    ...staleTeeIds,
    ...staleCpaShas.map(sha => shortDigest(sha))
  ];

  return <>
    <div className="border-b">
      <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-4">
        <div className="min-w-0">
          <h2 className="flex items-center gap-2 text-sm font-semibold">
            <ShieldCheck className="size-4 text-muted-foreground" />
            {t("title")}
          </h2>
          <p className="mt-1 text-xs leading-5 text-muted-foreground">{t("overviewDescription")}</p>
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
            disabled={refreshBusy}
            onClick={onRefresh}
          >
            <RefreshCcw className={`size-3.5 ${refreshBusy ? "animate-spin" : ""}`} />
            {t("overviewRefresh")}
          </Button>
        </div>
      </div>

      {showCpaAlert ? (
        <div className="flex items-start gap-3 border-t border-amber-500/30 bg-amber-500/10 px-5 py-3 text-xs">
          <AlertTriangle className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />
          <div className="min-w-0 space-y-0.5">
            <div className="font-semibold text-amber-800 dark:text-amber-300">{t("cpaHotSwapDetectedTitle")}</div>
            <p className="leading-5 text-amber-900/90 dark:text-amber-200/90">{cpaAlertDescription}</p>
          </div>
        </div>
      ) : null}

      {showRegistryAlert ? (
        <div className="flex items-start gap-3 border-t border-destructive/20 bg-destructive/[0.05] px-5 py-3 text-xs text-destructive">
          <AlertTriangle className="mt-0.5 size-4 shrink-0" />
          <div className="min-w-0 space-y-1">
            <div className="font-semibold">
              {!verified ? t("localUnverified") : t("statusErrorsTitle")}
            </div>
            {status?.errors.length ? (
              <div className="space-y-0.5 break-words text-destructive/90">
                {status.errors.map(error => <div key={error}>{error}</div>)}
              </div>
            ) : (
              <p className="leading-5 text-destructive/90">
                {status?.registry.error || t("localUnverifiedDescription")}
              </p>
            )}
          </div>
        </div>
      ) : null}

      {hasStalePolicy ? (
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-amber-500/20 bg-amber-500/[0.04] px-5 py-3 text-xs">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="font-medium text-amber-700 dark:text-amber-400">
              {t("stalePolicy")}
              <span className="ml-2 font-normal text-muted-foreground">
                ({t("stalePolicyCount", { tee: staleTeeIds.length, cpa: staleCpaShas.length })})
              </span>
            </div>
            <div className="break-all font-mono text-[11px] text-muted-foreground">
              {staleSummaryItems.join(", ")}
            </div>
          </div>
          <Button
            size="sm"
            variant="outline"
            className="h-7 shrink-0 gap-1.5 border-amber-500/30 text-xs text-amber-800 shadow-none hover:bg-amber-500/10 dark:text-amber-300"
            disabled={busy}
            onClick={onCleanupStale}
          >
            <Trash2 className="size-3.5" />
            {t("cleanupStalePolicy")}
          </Button>
        </div>
      ) : null}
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
  </>;
}

export function TeeReleaseInfoDialog({
  open,
  onOpenChange,
  status,
  verified,
  t,
  formatTime
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  status: TeeTrustStatus | null;
  verified: boolean;
  t: TrustTranslate;
  formatTime: (value: string) => string;
}) {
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
          {status?.registry.bundleSha256 ? (
            <div>
              <dt className="text-xs text-muted-foreground">{t("bundleDigest")}</dt>
              <dd className="mt-1.5 break-all font-mono text-xs leading-5">{status.registry.bundleSha256}</dd>
            </div>
          ) : null}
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
  activeRelease: ClientCpaReleaseHistoryItem | null;
  alignmentLabel: string;
  t: TrustTranslate;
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
            <dt className="text-xs text-muted-foreground">{t("releaseIdLabel")}</dt>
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
              <dt className="text-xs text-muted-foreground">{t("publishedAt")}</dt>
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
