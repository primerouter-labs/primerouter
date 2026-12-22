import { useState, type FormEvent } from "react";
import {ClientResources} from "../content/ClientContent";
import { AlertTriangle, CheckCircle2, Eye, EyeOff, KeyRound, Loader2, ShieldAlert } from "lucide-react";
import { Alert, AlertDescription } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import type { AppLanguage, Translate } from "../../domain/llm-provider";
import { LanguageSwitcher } from "../shell/language-switcher";
import { ClientUpdateDialog } from "../update/client-update-dialog";
import { ClientLoginLayout } from "../../components/brand/ClientLoginLayout";

type Notice = {
  tone: "default" | "destructive";
  text: string;
};

type ApiKeyGateProps = {
  apiKey: string;
  busy: boolean;
  notice: Notice | null;
  currentLanguage: AppLanguage;
  clientVersion?: string;
  t: Translate;
  onApiKeyChange: (value: string) => void;
  onSubmit: (event: FormEvent<HTMLFormElement>) => void;
  onUpdateError: (error: unknown) => void;
};

export function ApiKeyGate({
  apiKey,
  busy,
  notice,
  currentLanguage,
  clientVersion,
  t,
  onApiKeyChange,
  onSubmit,
  onUpdateError
}: ApiKeyGateProps) {
  const [showApiKey, setShowApiKey] = useState(false);
  return (
    <ClientLoginLayout productName={t("gate:productName")} welcome={t("gate:welcome")} toolbar={<>
      {clientVersion ? <ClientUpdateDialog clientVersion={clientVersion} t={t} onError={onUpdateError} /> : null}
      <LanguageSwitcher currentLanguage={currentLanguage} t={t} triggerClassName="h-8 max-w-full gap-1.5 px-2.5 text-xs" />
    </>}>
      <form
        className="client-login-form"
        onSubmit={onSubmit}
      >
        <header><h2>{t("gate:signInTitle")}</h2><p className="mt-3 text-sm leading-6 text-muted-foreground">{t("gate:subtitle")}</p></header>

        <div className="mt-9 flex min-w-0 flex-col gap-5">
          <div className="grid min-w-0 gap-2 text-sm">
            <label htmlFor="partner-login-api-key" className="min-w-0 break-words font-medium">{t("gate:fieldLabel")}</label>
            <span className="relative block min-w-0">
            <Input
              id="partner-login-api-key"
              autoFocus
              type={showApiKey ? "text" : "password"}
              autoComplete="off"
              spellCheck={false}
              className="h-12 min-w-0 rounded-md pr-12 shadow-none"
              placeholder={t("gate:placeholder")}
              value={apiKey}
              disabled={busy}
              onChange={(event) => onApiKeyChange(event.target.value)}
            />
            <Button type="button" variant="ghost" size="icon" className="absolute right-1 top-1 size-10 text-muted-foreground" disabled={busy} aria-label={t(showApiKey ? "gate:hideApiKey" : "gate:showApiKey")} title={t(showApiKey ? "gate:hideApiKey" : "gate:showApiKey")} aria-pressed={showApiKey} onClick={() => setShowApiKey(!showApiKey)}>{showApiKey ? <EyeOff className="size-4" /> : <Eye className="size-4" />}</Button>
            </span>
          </div>

          {notice ? (
            <Alert variant={notice.tone === "destructive" ? "destructive" : "default"}>
              {notice.tone === "destructive" ? <AlertTriangle /> : <CheckCircle2 />}
              <AlertDescription>{notice.text}</AlertDescription>
            </Alert>
          ) : null}

          <Button
            className="h-auto min-h-12 min-w-0 whitespace-normal rounded-md px-3 py-2 text-sm leading-5"
            type="submit"
            disabled={busy || !apiKey.trim()}
          >
            {busy ? <Loader2 className="size-4 animate-spin" /> : <KeyRound className="size-4" />}
            <span className="min-w-0 break-words">{busy ? t("gate:saving") : t("gate:submit")}</span>
          </Button>
        </div>
        <div className="mt-7 flex items-start gap-2.5 border-t pt-5 text-xs leading-5 text-muted-foreground"><ShieldAlert className="mt-0.5 size-4 shrink-0" /><p>{t("gate:securityWarning")}</p></div>
        <div className="mt-5"><ClientResources variant="login" /></div>
      </form>
    </ClientLoginLayout>
  );
}
