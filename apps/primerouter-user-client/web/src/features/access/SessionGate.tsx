import { useState, type FormEvent } from "react";
import {ClientResources} from "../content/ClientContent";
import { AlertTriangle, Eye, EyeOff, KeyRound, Loader2, ShieldAlert } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { Alert, AlertDescription } from "../../components/ui/alert";
import { useTranslation } from "react-i18next";
import { ClientLoginToolbar } from "./ClientLoginToolbar";
import { ClientLoginLayout } from "../../components/brand/ClientLoginLayout";

export function SessionGate({
  busy,
  error,
  onLogin
}: {
  busy: boolean;
  error: string | null;
  onLogin: (apiKey: string) => Promise<void>;
}) {
  const [apiKey, setApiKey] = useState("");
  const [showApiKey, setShowApiKey] = useState(false);
  const { t } = useTranslation("app");

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!busy && apiKey.trim()) void onLogin(apiKey.trim());
  }

  return (
    <ClientLoginLayout productName={t("login.productName")} welcome={t("login.welcome")} toolbar={<ClientLoginToolbar />}>
      <form
        className="client-login-form"
        onSubmit={submit}
      >
        <header><h2>{t("login.signInTitle")}</h2><p className="mt-3 text-sm leading-6 text-muted-foreground">{t("login.description")}</p></header>

        <div className="mt-9 flex min-w-0 flex-col gap-5">
          <div className="grid min-w-0 gap-2 text-sm">
            <label htmlFor="user-login-api-key" className="font-medium">{t("login.apiKey")}</label>
            <span className="relative block min-w-0">
            <Input
              id="user-login-api-key"
              autoFocus
              type={showApiKey ? "text" : "password"}
              autoComplete="off"
              spellCheck={false}
              className="h-12 min-w-0 rounded-md pr-12 shadow-none"
              value={apiKey}
              disabled={busy}
              placeholder={t("login.placeholder")}
              onChange={(event) => setApiKey(event.target.value)}
            />
            <Button type="button" variant="ghost" size="icon" className="absolute right-1 top-1 size-10 text-muted-foreground" disabled={busy} aria-label={t(showApiKey ? "login.hideApiKey" : "login.showApiKey")} title={t(showApiKey ? "login.hideApiKey" : "login.showApiKey")} aria-pressed={showApiKey} onClick={() => setShowApiKey(!showApiKey)}>{showApiKey ? <EyeOff className="size-4" /> : <Eye className="size-4" />}</Button>
            </span>
          </div>

          {error ? (
            <Alert variant="destructive">
              <AlertTriangle />
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          ) : null}

          <Button className="min-h-12 rounded-md" type="submit" disabled={busy || !apiKey.trim()}>
            {busy ? <Loader2 className="animate-spin" /> : <KeyRound />}
            {busy ? t("login.validating") : t("login.submit")}
          </Button>
        </div>
        <div className="mt-7 flex items-start gap-2.5 border-t pt-5 text-xs leading-5 text-muted-foreground"><ShieldAlert className="mt-0.5 size-4 shrink-0" /><p>{t("login.securityWarning")}</p></div>
        <div className="mt-5"><ClientResources variant="login" /></div>
      </form>
    </ClientLoginLayout>
  );
}
