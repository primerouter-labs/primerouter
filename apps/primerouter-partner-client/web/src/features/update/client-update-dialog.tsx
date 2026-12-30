import { useTranslation } from "react-i18next";
import { OperationFailureHistory } from "../operations/operation-failure-history";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  CheckCircle2,
  CircleAlert,
  Download,
  Loader2,
  RefreshCcw,
  ShieldCheck,
  Terminal
} from "lucide-react";
import {
  checkClientUpdate,
  clientUpdateStatus,
  installClientUpdate,
  saveClientUpdatePreferences,
  type ClientUpdateSnapshot
} from "../../api";
import { CLIENT_UPDATE_PHASE, DISTRIBUTION_KIND } from "../../constants/domain";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger
} from "../../components/ui/dialog";
import { Switch } from "../../components/ui/switch";
import { Progress } from "../../components/ui/progress";
import type { Translate } from "../../domain/llm-provider";
import { cn } from "../../lib/utils";

const ACTIVE_UPDATE_PHASES: readonly string[] = [
  CLIENT_UPDATE_PHASE.CHECKING,
  CLIENT_UPDATE_PHASE.DOWNLOADING,
  CLIENT_UPDATE_PHASE.VERIFYING,
  CLIENT_UPDATE_PHASE.READY_TO_INSTALL,
  CLIENT_UPDATE_PHASE.INSTALLING,
];

const IN_PROGRESS_UPDATE_PHASES: readonly string[] = [
  CLIENT_UPDATE_PHASE.DOWNLOADING,
  CLIENT_UPDATE_PHASE.VERIFYING,
  CLIENT_UPDATE_PHASE.READY_TO_INSTALL,
  CLIENT_UPDATE_PHASE.INSTALLING,
  CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION,
];

type ClientUpdateDialogProps = {
  clientVersion: string;
  t: Translate;
  onError: (error: unknown) => void;
};

export function ClientUpdateDialog({
  clientVersion,
  t,
  onError
}: ClientUpdateDialogProps) {
  const { i18n } = useTranslation();
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<ClientUpdateSnapshot | null>(null);
  const [busy, setBusy] = useState(false);
  const actionInFlight = useRef(false);
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  const loadStatus = useCallback(async () => {
    try {
      const snapshot = await clientUpdateStatus();
      setStatus(snapshot);
      if (snapshot.resolution?.required) {
        setOpen(true);
      }
    } catch (error) {
      onErrorRef.current(error);
    }
  }, []);

  const pollStatus = useCallback(async () => {
    try {
      const snapshot = await clientUpdateStatus();
      setStatus(snapshot);
      if (snapshot.resolution?.required) setOpen(true);
    } catch (error) {
      // The local HTTP connection disappears briefly while the client restarts after an update.
      console.error("Failed to poll client update status", error);
    }
  }, []);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  useEffect(() => {
    const activeUpdate = ACTIVE_UPDATE_PHASES.includes(status?.phase ?? "");
    const timer = window.setInterval(() => {
      void pollStatus();
    }, status?.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION ? 2_000 : activeUpdate ? 500 : 30_000);
    return () => window.clearInterval(timer);
  }, [pollStatus, status?.phase]);

  async function run(
    operation: () => Promise<ClientUpdateSnapshot>,
    trackProgress = false
  ) {
    if (actionInFlight.current || (trackProgress && IN_PROGRESS_UPDATE_PHASES.includes(status?.phase ?? ""))) return;
    actionInFlight.current = true;
    setBusy(true);
    const timer = trackProgress
      ? window.setInterval(() => {
          void pollStatus();
        }, 500)
      : undefined;
    try {
      const snapshot = await operation();
      setStatus(snapshot);
      if (snapshot.resolution?.required) {
        setOpen(true);
      }
    } catch (error) {
      onErrorRef.current(error);
    } finally {
      if (timer !== undefined) window.clearInterval(timer);
      actionInFlight.current = false;
      setBusy(false);
    }
  }

  function changeOpen(nextOpen: boolean) {
    setOpen(nextOpen);
    if (nextOpen && !checkDisabled) {
      void run(checkClientUpdate);
    }
  }

  const packageManaged = status?.build.distributionKind === DISTRIBUTION_KIND.DESKTOP && !status.build.installSupported;
  const packageNotice = packageManagerNotice(i18n.resolvedLanguage ?? i18n.language);
  const dockerCompose = status?.build.distributionKind === DISTRIBUTION_KIND.DOCKER_COMPOSE;
  const resolution = status?.resolution;
  const updateAvailable = resolution?.updateAvailable === true;
  const required = resolution?.required === true;
  const showProgress = status ? IN_PROGRESS_UPDATE_PHASES.includes(status.phase) : false;
  const checking = status?.phase === CLIENT_UPDATE_PHASE.CHECKING;
  const checkDisabled = busy || checking || (showProgress && status?.phase !== CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION);

  return (
    <Dialog open={open} onOpenChange={changeOpen}>
      <DialogTrigger asChild>
        <button
          type="button"
          className={cn(
            "mt-0.5 inline-flex h-6 max-w-full items-center gap-1.5 rounded-md border px-2 font-mono text-[11px] font-medium outline-none transition-colors focus-visible:ring-[3px] focus-visible:ring-ring/40",
            required
              ? "border-destructive/25 bg-destructive/10 text-destructive hover:bg-destructive/15"
              : updateAvailable
                ? "border-amber-300 bg-amber-50 text-amber-700 hover:bg-amber-100 dark:border-amber-700/60 dark:bg-amber-950/35 dark:text-amber-300 dark:hover:bg-amber-950/55"
                : "border-transparent bg-muted/70 text-muted-foreground hover:border-border hover:bg-muted hover:text-foreground"
          )}
          aria-label={t("update:open", { version: clientVersion })}
        >
          <span className="truncate">v{clientVersion}</span>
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
      </DialogTrigger>

      <DialogContent
        className="w-[min(32rem,calc(100vw-2rem))] gap-0"
        closeLabel={t("common:close")}
      >
        <DialogHeader className="border-b px-5 py-4 pr-24">
          <DialogTitle>{t("update:currentVersionTitle")}</DialogTitle>
          <DialogDescription>
            {t(dockerCompose ? "update:dockerDescription" : "update:description")}
          </DialogDescription>
        </DialogHeader>
        <Button
          className="absolute right-14 top-3 size-9"
          size="icon"
          variant="ghost"
          disabled={checkDisabled}
          aria-label={t(status?.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION ? "update:refreshPolicy" : "update:check")}
          onClick={() => void run(checkClientUpdate)}
        >
          <RefreshCcw className={busy ? "animate-spin" : undefined} />
        </Button>

        {!status ? (
          <div className="grid min-h-72 place-items-center">
            <Loader2 className="size-6 animate-spin text-muted-foreground" />
          </div>
        ) : (
          <div className="max-h-[calc(92dvh-5rem)] overflow-y-auto">
            <div className="px-5 py-7 text-center">
              <div className="text-4xl font-semibold tabular-nums text-foreground">
                v{status.build.version}
              </div>
              {resolution?.latestVersion && status.phase !== CLIENT_UPDATE_PHASE.CHECKING && status.phase !== CLIENT_UPDATE_PHASE.FAILED ? (
                <p className="mt-2 text-sm text-muted-foreground">
                  {t("update:latestVersion", { version: resolution.latestVersion })}
                </p>
              ) : null}
              <div className="mt-3 flex flex-wrap justify-center gap-1.5">
                <Badge tone="neutral">
                  {t(`update:distribution.${status.build.distributionKind}`)}
                </Badge>
                <Badge tone="neutral">
                  {status.build.targetOs} / {status.build.targetArch}
                </Badge>
                {required ? <Badge tone="danger">{t("update:required")}</Badge> : null}
              </div>
            </div>

            <UpdateStateBanner status={status} t={t} />

            {!dockerCompose ? (
              <div className="flex items-center justify-between gap-4 border-t px-5 py-4">
                <div className="min-w-0">
                  <label htmlFor="client-auto-update" className="text-sm font-medium">
                    {t("update:autoUpdate")}
                  </label>
                  <p id="client-auto-update-description" className="mt-1 text-xs leading-5 text-muted-foreground">
                    {t(!status.build.installSupported
                      ? "update:autoUpdateUnavailable"
                      : "update:autoUpdateDescription")}
                  </p>
                </div>
                <Switch
                  id="client-auto-update"
                  aria-describedby="client-auto-update-description"
                  checked={status.autoUpdateEnabled}
                  disabled={busy || !status.build.installSupported}
                  onCheckedChange={(enabled) => void run(() => saveClientUpdatePreferences(enabled))}
                />
              </div>
            ) : null}

            {updateAvailable && status.build.installSupported ? (
              <div className="px-5 pb-5">
                <Button
                  className="w-full"
                  disabled={busy || checking || showProgress}
                  onClick={() => void run(installClientUpdate, true)}
                >
                  {busy && status.phase === CLIENT_UPDATE_PHASE.INSTALLING ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    <Download />
                  )}
                  {t("update:install")}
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
                    {t(`update:phase.${status.phase}`)}
                  </span>
                  {status.phase === CLIENT_UPDATE_PHASE.DOWNLOADING ? (
                    <span className="ml-auto shrink-0 tabular-nums text-muted-foreground">
                      {formatBytes(status.downloadedBytes)}
                      {status.totalBytes ? ` / ${formatBytes(status.totalBytes)} (${downloadProgress(status)}%)` : ""}
                    </span>
                  ) : null}
                </div>
                {status.phase === CLIENT_UPDATE_PHASE.DOWNLOADING && status.totalBytes ? (
                  <Progress
                    className="mt-2"
                    value={downloadProgress(status)}
                    aria-label={t("update:phase.DOWNLOADING")}
                  />
                ) : null}
                {status.phase === CLIENT_UPDATE_PHASE.DOWNLOADING && status.activeSource ? (
                  <p className="mt-2 break-words text-xs text-muted-foreground">
                    {t("update:source", { source: status.activeSource })}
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
                      ? t("update:dockerUpdateNotice")
                      : packageManaged ? packageNotice : t("update:sourceBuildNotice")}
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
                  {t("update:releaseNotes")}
                </div>
                <p className="mt-2 whitespace-pre-wrap break-words text-sm leading-6 text-muted-foreground">
                  {resolution.releaseNotes}
                </p>
              </div>
            ) : null}

            <OperationFailureHistory history={status.operationHistory} />

            {status.checkedAt ? (
              <p className="border-t px-5 py-3 text-center text-xs text-muted-foreground">
                {t("update:checkedAt", {
                  time: new Date(status.checkedAt).toLocaleString()
                })}
              </p>
            ) : null}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

function UpdateStateBanner({
  status,
  t
}: {
  status: ClientUpdateSnapshot;
  t: Translate;
}) {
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
            <p className="font-semibold">{t("update:pendingConfirmationTitle")}</p>
            <p className="mt-0.5 text-sm">{t("update:pendingConfirmationDescription")}</p>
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
            <p className="font-semibold">{t(`update:${state}Title`)}</p>
            <p className="mt-0.5 text-sm">{t(`update:${state}Description`)}</p>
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
              ? t("update:requiredUnavailableTitle")
              : available
                ? t("update:availableTitle")
                : t("update:currentTitle")}
          </span>
          <span className="mt-0.5 block text-sm opacity-80">
            {requiredUnavailable
              ? t("update:requiredUnavailable")
              : available
                ? t("update:available", { version: resolution?.latestVersion })
                : t("update:current")}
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

function packageManagerNotice(language: string): string {
  if (language.startsWith("zh")) return "此安装由系统包管理器维护，请使用包管理器更新。";
  if (language.startsWith("ru")) return "Эта установка обновляется системным менеджером пакетов.";
  return "Use your system package manager to update this installation.";
}
