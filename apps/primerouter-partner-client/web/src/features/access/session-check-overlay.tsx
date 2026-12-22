import { AlertTriangle, Loader2, RefreshCcw, ShieldOff } from "lucide-react";
import { Alert, AlertDescription } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import type { Translate } from "../../domain/llm-provider";
import { ClientUpdateDialog } from "../update/client-update-dialog";
import { ClientLoginLayout } from "../../components/brand/ClientLoginLayout";

type SessionCheckOverlayProps = {
  failed: boolean;
  checkingVersion: boolean;
  instanceCheckFailed: boolean;
  error: string | null;
  clientVersion?: string;
  t: Translate;
  onRetry: () => void;
  onUpdateError: (error: unknown) => void;
};

export function SessionCheckOverlay({
  failed,
  checkingVersion,
  instanceCheckFailed,
  error,
  clientVersion,
  t,
  onRetry,
  onUpdateError
}: SessionCheckOverlayProps) {
  return (
    <ClientLoginLayout productName={t("gate:productName")} welcome={t("gate:welcome")} toolbar={clientVersion ? <ClientUpdateDialog clientVersion={clientVersion} t={t} onError={onUpdateError} /> : null}>
      <div className="client-login-form grid gap-5" role={failed ? "alert" : "status"}>
          <div className="min-w-0">
            <h2 className="flex items-center gap-3">
              {failed ? <AlertTriangle className="size-6 shrink-0" aria-hidden="true" /> : <Loader2 className="size-6 shrink-0 animate-spin" aria-hidden="true" />}
              {instanceCheckFailed ? t("gate:instanceErrorTitle") : checkingVersion
                ? t(failed ? "gate:versionErrorTitle" : "gate:versionCheckingTitle")
                : t(failed ? "gate:networkErrorTitle" : "gate:checkingTitle")}
            </h2>
            <p className="mt-3 break-words text-sm leading-6 text-muted-foreground">
              {instanceCheckFailed ? t("gate:instanceErrorDescription") : checkingVersion
                ? t(failed ? "gate:versionErrorDescription" : "gate:versionCheckingDescription")
                : t(failed ? "gate:networkErrorDescription" : "gate:checkingSubtitle")}
            </p>
          </div>

        {error ? (
          <Alert variant="destructive">
            <AlertTriangle />
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        ) : null}

        {failed ? (
          <Button className="min-h-12 rounded-md" onClick={onRetry}>
            <RefreshCcw className="size-4" />
            {t("gate:retry")}
          </Button>
        ) : null}
      </div>
    </ClientLoginLayout>
  );
}

type InstanceAccessGateProps = {
  busy: boolean;
  rechecking: boolean;
  error?: string;
  clientVersion: string;
  t: Translate;
  onRecheck: () => void;
  onSwitchPartner: () => void;
  onUpdateError: (error: unknown) => void;
};

export function InstanceAccessGate({
  busy, rechecking, error, clientVersion, t, onRecheck, onSwitchPartner, onUpdateError
}: InstanceAccessGateProps) {
  return (
    <ClientLoginLayout
      productName={t("gate:productName")}
      welcome={t("gate:welcome")}
      toolbar={<ClientUpdateDialog clientVersion={clientVersion} t={t} onError={onUpdateError} />}
    >
      <div className="client-login-form grid gap-5">
        <div role="status" className="min-w-0">
          <h2 className="flex items-center gap-3">
            <ShieldOff className="size-6 shrink-0" aria-hidden="true" />
            {t("gate:instanceDisabledTitle")}
          </h2>
          <p className="mt-3 text-sm leading-6 text-muted-foreground">{t("gate:instanceDisabledDescription")}</p>
        </div>
        {error ? <Alert variant="destructive"><AlertTriangle /><AlertDescription>{error}</AlertDescription></Alert> : null}
        <div className="flex flex-wrap gap-3">
          <Button className="min-h-11" onClick={onRecheck} disabled={busy || rechecking}>
            {rechecking ? <Loader2 className="size-4 animate-spin" /> : <RefreshCcw className="size-4" />}
            {t(rechecking ? "gate:instanceRechecking" : "gate:instanceRecheck")}
          </Button>
          <Button variant="outline" className="min-h-11" onClick={onSwitchPartner} disabled={busy}>
            {t("gate:instanceSwitchAccount")}
          </Button>
        </div>
      </div>
    </ClientLoginLayout>
  );
}
