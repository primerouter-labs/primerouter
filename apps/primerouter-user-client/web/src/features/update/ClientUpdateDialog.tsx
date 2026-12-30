import { OperationFailureHistory } from "../operations/OperationFailureHistory";
import { useEffect } from "react";
import {
  CheckCircle2,
  CircleAlert,
  Download,
  Loader2,
  RefreshCcw,
  ShieldCheck,
  Terminal
} from "lucide-react";
import type { ClientUpdateSnapshot } from "../../shared/api/client";
import { CLIENT_UPDATE_PHASE, DISTRIBUTION_KIND } from "../../shared/constants/domain";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle
} from "../../components/ui/dialog";
import { Switch } from "../../components/ui/switch";
import { cn } from "../../lib/utils";
import { useTranslation } from "react-i18next";

const CHECK_BLOCKED_PHASES: readonly string[] = [
  CLIENT_UPDATE_PHASE.CHECKING,
  CLIENT_UPDATE_PHASE.DOWNLOADING,
  CLIENT_UPDATE_PHASE.VERIFYING,
  CLIENT_UPDATE_PHASE.READY_TO_INSTALL,
  CLIENT_UPDATE_PHASE.INSTALLING,
];

const PROGRESS_PHASES: readonly string[] = [
  CLIENT_UPDATE_PHASE.DOWNLOADING,
  CLIENT_UPDATE_PHASE.VERIFYING,
  CLIENT_UPDATE_PHASE.READY_TO_INSTALL,
  CLIENT_UPDATE_PHASE.INSTALLING,
  CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION,
];

export function canCheckClientUpdate(busy: boolean, status: ClientUpdateSnapshot | null) {
  const phase = status?.phase;
  return !busy && !CHECK_BLOCKED_PHASES.includes(phase ?? "");
}

export function ClientUpdateTrigger({
  status,
  version,
  onClick,
}: {
  status: ClientUpdateSnapshot | null;
  version?: string;
  onClick: () => void;
}) {
  const { t } = useTranslation("app");
  const resolution = status?.resolution;
  const updateAvailable = resolution?.updateAvailable === true;
  const required = resolution?.required === true;

  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "mt-0.5 inline-flex h-6 max-w-full items-center gap-1.5 rounded-md border px-2 font-mono text-[11px] font-medium outline-none transition-colors focus-visible:ring-[3px] focus-visible:ring-ring/40",
        required
          ? "border-destructive/25 bg-destructive/10 text-destructive hover:bg-destructive/15"
          : updateAvailable
            ? "border-amber-300 bg-amber-50 text-amber-700 hover:bg-amber-100 dark:border-amber-700/60 dark:bg-amber-950/35 dark:text-amber-300 dark:hover:bg-amber-950/55"
            : "border-transparent bg-muted/70 text-muted-foreground hover:border-border hover:bg-muted hover:text-foreground"
      )}
      aria-label={t("settings.openUpdate", {
        version: status?.build.version ?? version ?? "-"
      })}
    >
      <span className="truncate">v{status?.build.version ?? version ?? "-"}</span>
      {required || updateAvailable ? (
        <span
          className={cn(
            "size-1.5 shrink-0 rounded-full",
            required ? "bg-destructive" : "bg-amber-500"
          )}
          aria-hidden="true"
        />
      ) : null}
    </button>
  );
}

type ClientUpdateDialogProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  busy: boolean;
  status: ClientUpdateSnapshot | null;
  onCheck: () => Promise<void>;
  onInstall: () => Promise<void>;
  onAutoUpdateChange: (enabled: boolean) => Promise<void>;
};

export function ClientUpdateDialog({
  open,
  onOpenChange,
  busy,
  status,
  onCheck,
  onInstall,
  onAutoUpdateChange
}: ClientUpdateDialogProps) {
  const { t, i18n } = useTranslation("app");
  const packageManaged = status?.build.distributionKind === DISTRIBUTION_KIND.DESKTOP && !status.build.installSupported;
  const dockerCompose = status?.build.distributionKind === DISTRIBUTION_KIND.DOCKER_COMPOSE;
  const resolution = status?.resolution;
  const updateAvailable = resolution?.updateAvailable === true;
  const required = resolution?.required === true;
  const showProgress = status
    ? PROGRESS_PHASES.includes(status.phase)
    : false;
  const checking = status?.phase === CLIENT_UPDATE_PHASE.CHECKING;
  const checkDisabled = !canCheckClientUpdate(busy, status);

  useEffect(() => {
    if (required) {
      onOpenChange(true);
    }
  }, [required, onOpenChange]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        className="w-[min(32rem,calc(100vw-2rem))] max-w-none gap-0"
        closeLabel={t("common.close")}
      >
        <DialogHeader className="pr-24">
          <DialogTitle>{t("settings.currentVersionTitle")}</DialogTitle>
          <DialogDescription>
            {t(dockerCompose ? "settings.dockerDescription" : "settings.updateDescription")}
          </DialogDescription>
        </DialogHeader>
        <Button
          className="absolute right-14 top-3 size-9"
          size="icon"
          variant="ghost"
          disabled={checkDisabled}
          aria-label={t(status?.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION ? "settings.refreshPolicy" : "settings.checkUpdate")}
          onClick={() => void onCheck()}
        >
          <RefreshCcw className={busy ? "animate-spin" : undefined} />
        </Button>

        {!status ? (
          <div className="grid min-h-72 place-items-center">
            <Loader2 className="size-6 animate-spin text-muted-foreground" />
          </div>
        ) : (
          <div className="max-h-[calc(88dvh-5rem)] overflow-y-auto">
            <div className="px-5 py-7 text-center">
              <div className="text-4xl font-semibold tabular-nums text-foreground">
                v{status.build.version}
              </div>
              {resolution?.latestVersion && status.phase !== CLIENT_UPDATE_PHASE.CHECKING && status.phase !== CLIENT_UPDATE_PHASE.FAILED ? (
                <p className="mt-2 text-sm text-muted-foreground">
                  {t("settings.latestVersion", { version: resolution.latestVersion })}
                </p>
              ) : null}
              <div className="mt-3 flex flex-wrap justify-center gap-1.5">
                <Badge variant="secondary">
                  {t(`settings.distribution.${status.build.distributionKind}`)}
                </Badge>
                <Badge variant="secondary">
                  {status.build.targetOs} / {status.build.targetArch}
                </Badge>
                {required ? (
                  <Badge variant="destructive">{t("settings.updateRequired")}</Badge>
                ) : null}
              </div>
            </div>

            <UpdateStateBanner status={status} />

            {!dockerCompose ? (
              <div className="flex items-center justify-between gap-4 border-t px-5 py-4">
                <div className="min-w-0">
                  <label htmlFor="client-auto-update" className="text-sm font-medium">
                    {t("settings.autoUpdate")}
                  </label>
                  <p id="client-auto-update-description" className="mt-1 text-xs leading-5 text-muted-foreground">
                    {t(!status.build.installSupported
                      ? "settings.autoUpdateUnavailable"
                      : "settings.autoUpdateDescription")}
                  </p>
                </div>
                <Switch
                  id="client-auto-update"
                  aria-describedby="client-auto-update-description"
                  checked={status.autoUpdateEnabled}
                  disabled={busy || !status.build.installSupported}
                  onCheckedChange={(enabled) => void onAutoUpdateChange(enabled)}
                />
              </div>
            ) : null}

            {updateAvailable && status.build.installSupported ? (
              <div className="px-5 pb-5">
                <Button
                  className="w-full"
                  disabled={busy || checking || showProgress}
                  onClick={() => void onInstall()}
                >
                  {busy && status.phase === CLIENT_UPDATE_PHASE.INSTALLING ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    <Download />
                  )}
                  {t("settings.installUpdate")}
                </Button>
              </div>
            ) : null}

            {showProgress ? (
              <div className="border-t bg-muted/20 px-5 py-4">
                <div className="flex items-center gap-2 text-xs">
                  {status.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION ? (
                    <CircleAlert className="size-4 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden="true" />
                  ) : status.phase === CLIENT_UPDATE_PHASE.READY_TO_INSTALL ? (
                    <CheckCircle2 className="size-4 shrink-0 text-primary" aria-hidden="true" />
                  ) : status.phase !== CLIENT_UPDATE_PHASE.DOWNLOADING || !status.totalBytes ? (
                    <Loader2 className="size-4 shrink-0 animate-spin text-primary" aria-hidden="true" />
                  ) : null}
                  <span className="font-medium" role="status" aria-live="polite">
                    {t(`settings.phase.${status.phase}`)}
                  </span>
                  {status.phase === CLIENT_UPDATE_PHASE.DOWNLOADING ? (
                    <span className="ml-auto shrink-0 tabular-nums text-muted-foreground">
                      {formatBytes(status.downloadedBytes)}
                      {status.totalBytes ? ` / ${formatBytes(status.totalBytes)} (${downloadProgress(status)}%)` : ""}
                    </span>
                  ) : null}
                </div>
                {status.phase === CLIENT_UPDATE_PHASE.DOWNLOADING && status.totalBytes ? (
                  <div
                    className="mt-2 h-2 overflow-hidden rounded-full bg-primary/20"
                    role="progressbar"
                    aria-label={t("settings.phase.DOWNLOADING")}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={downloadProgress(status)}
                  >
                    <div
                      className="h-full rounded-full bg-primary transition-[width] duration-300"
                      style={{ width: `${downloadProgress(status)}%` }}
                    />
                  </div>
                ) : null}
                {status.phase === CLIENT_UPDATE_PHASE.DOWNLOADING && status.activeSource ? (
                  <p className="mt-2 break-words text-xs text-muted-foreground">
                    {t("settings.downloadSource", { source: status.activeSource })}
                  </p>
                ) : null}
              </div>
            ) : null}

            {dockerCompose || !status.build.installSupported ? (
              <div className="border-t px-5 py-4">
                <div className="flex items-start gap-3 text-sm">
                  {dockerCompose ? (
                    <Terminal className="mt-0.5 size-4 shrink-0 text-primary" />
                  ) : (
                    <ShieldCheck className="mt-0.5 size-4 shrink-0 text-primary" />
                  )}
                  <p className="leading-6 text-muted-foreground">
                    {dockerCompose
                      ? t("settings.dockerUpdateNotice")
                      : packageManaged ? t("settings.packageManagerNotice") : t("settings.sourceBuildNotice")}
                  </p>
                </div>
              </div>
            ) : null}

            {dockerCompose ? (
              <pre className="mx-5 mb-4 overflow-x-auto rounded-md bg-muted p-3 text-xs leading-6">
                <code>{"docker compose pull\ndocker compose up -d"}</code>
              </pre>
            ) : null}

            {resolution?.releaseNotes ? (
              <div className="border-t px-5 py-4">
                <div className="text-xs font-semibold text-foreground">
                  {t("settings.releaseNotes")}
                </div>
                <p className="mt-2 whitespace-pre-wrap break-words text-sm leading-6 text-muted-foreground">
                  {resolution.releaseNotes}
                </p>
              </div>
            ) : null}

            <OperationFailureHistory history={status.operationHistory} />

            {status.checkedAt ? (
              <p className="border-t px-5 py-3 text-center text-xs text-muted-foreground">
                {t("settings.lastChecked", {
                  time: new Date(status.checkedAt).toLocaleString(i18n.resolvedLanguage)
                })}
              </p>
            ) : null}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

function UpdateStateBanner({ status }: { status: ClientUpdateSnapshot }) {
  const { t } = useTranslation("app");
  const resolution = status.resolution;
  const requiredUnavailable = resolution?.required && !resolution.updateAvailable;
  const available = resolution?.updateAvailable === true;
  const checking = status.phase === CLIENT_UPDATE_PHASE.CHECKING;
  const failed = status.phase === CLIENT_UPDATE_PHASE.FAILED;

  if (status.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION) {
    return (
      <div className="px-5 pb-4">
        <div className="flex items-start gap-3 rounded-md border border-amber-300 bg-amber-50 px-4 py-3 text-amber-800 dark:border-amber-700/60 dark:bg-amber-950/30 dark:text-amber-200" role="status" aria-live="polite">
          <CircleAlert className="mt-0.5 size-5 shrink-0" aria-hidden="true" />
          <div className="min-w-0">
            <p className="font-semibold">{t("settings.pendingConfirmationTitle")}</p>
            <p className="mt-0.5 text-sm">{t("settings.pendingConfirmationDescription")}</p>
          </div>
        </div>
      </div>
    );
  }

  if (checking || failed || !resolution) {
    const state = checking ? "checking" : failed ? "checkFailed" : "unchecked";
    return (
      <div className="px-5 pb-4">
        <div
          className={cn(
            "flex items-center gap-3 rounded-md border px-4 py-3 text-left",
            failed ? "border-destructive/30 bg-destructive/5 text-destructive" : "bg-muted/30 text-muted-foreground"
          )}
          role="status"
        >
          {checking ? (
            <Loader2 className="size-5 shrink-0 animate-spin" />
          ) : (
            <CircleAlert className="size-5 shrink-0" />
          )}
          <div className="min-w-0">
            <p className="font-semibold">{t(`settings.${state}Title`)}</p>
            <p className="mt-0.5 text-sm">{t(`settings.${state}Description`)}</p>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="px-5 pb-4">
      <div
        className={cn(
          "flex items-center gap-3 rounded-md border px-4 py-3 text-left",
          requiredUnavailable
            ? "border-destructive/30 bg-destructive/5 text-destructive"
            : available
              ? "border-amber-300 bg-amber-50 text-amber-800 dark:border-amber-700/60 dark:bg-amber-950/30 dark:text-amber-200"
              : "border-primary/25 bg-primary/5 text-primary"
        )}
      >
        <span
          className={cn(
            "flex size-10 shrink-0 items-center justify-center rounded-full",
            requiredUnavailable
              ? "bg-destructive/10"
              : available
                ? "bg-amber-100 dark:bg-amber-900/50"
                : "bg-primary/10"
          )}
        >
          {requiredUnavailable ? <CircleAlert className="size-5" /> : available ? <Download className="size-5" /> : <CheckCircle2 className="size-5" />}
        </span>
        <span className="min-w-0">
          <span className="block font-semibold">
            {requiredUnavailable
              ? t("settings.requiredUnavailableTitle")
              : available
                ? t("settings.availableTitle")
                : t("settings.currentTitle")}
          </span>
          <span className="mt-0.5 block text-sm opacity-80">
            {requiredUnavailable
              ? t("settings.updateRequiredUnavailable")
              : available
                ? t("settings.updateAvailable", { version: resolution?.latestVersion })
                : t("settings.updateCurrent")}
          </span>
        </span>
      </div>
    </div>
  );
}

function downloadProgress(status: ClientUpdateSnapshot) {
  return status.totalBytes
    ? Math.min(100, Math.round((status.downloadedBytes / status.totalBytes) * 100))
    : 0;
}

function formatBytes(value: number) {
  if (!value) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  const index = Math.min(Math.floor(Math.log(value) / Math.log(1024)), units.length - 1);
  return `${(value / 1024 ** index).toFixed(index ? 1 : 0)} ${units[index]}`;
}
