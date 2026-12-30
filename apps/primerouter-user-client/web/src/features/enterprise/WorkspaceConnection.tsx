import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Bot, Copy, LoaderCircle, PlugZap, SquareTerminal, Terminal, Upload } from "lucide-react";
import { toast } from "sonner";
import { Button } from "../../components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger } from "../../components/ui/sheet";
import { isTauri } from "@tauri-apps/api/core";
import { getAgentGatewayCredential, type ClientEnterpriseCatalogSummary } from "../../shared/api/client";
import { clientErrorPresentation } from "../../shared/api/errors";
import { CC_SWITCH_APP } from "../../shared/constants/domain";
import { agentEndpoint, CC_SWITCH_IMPORT_TARGETS, type CcSwitchApp } from "../../shared/lib/cc-switch";

function shellValue(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}

function setupCommand(app: CcSwitchApp, endpoint: string, credential: string) {
  const base = app === CC_SWITCH_APP.CODEX ? "OPENAI_BASE_URL" : "ANTHROPIC_BASE_URL";
  const key = app === CC_SWITCH_APP.CODEX ? "OPENAI_API_KEY" : "ANTHROPIC_AUTH_TOKEN";
  return `export ${base}=${shellValue(endpoint)}\nexport ${key}=${shellValue(credential)}\n${app}`;
}

export function WorkspaceConnection({ enterprise, bindAddr, busy, onImport }: {
  enterprise: ClientEnterpriseCatalogSummary;
  bindAddr: string;
  busy: boolean;
  onImport?: (app: CcSwitchApp) => void;
}) {
  const { t } = useTranslation("app");
  const [copying, setCopying] = useState<CcSwitchApp | null>(null);
  const gateway = enterprise.orgGatewayBaseUrl;
  const gatewayLabel = !isTauri() ? t("webAgent.endpoint") : enterprise.requireCentralGateway ? t("enterprise.centralRecommended") :
    gateway ? t("enterprise.orgGateway") : t("enterprise.localGateway");

  async function copy(text: string, message: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast.success(message);
    } catch {
      toast.error(t("agentProviders.copyFailed"));
    }
  }

  async function copyCommand(app: CcSwitchApp, endpoint: string) {
    setCopying(app);
    try {
      const { credential } = await getAgentGatewayCredential();
      await copy(setupCommand(app, endpoint, credential), t("enterprise.copiedCommand"));
    } catch (error) {
      toast.error(clientErrorPresentation(error).title);
    } finally {
      setCopying(null);
    }
  }

  return (
    <Sheet>
      <SheetTrigger asChild>
        <Button size="sm" className="h-8 gap-1.5 text-xs"><PlugZap />{t("enterprise.connect")}</Button>
      </SheetTrigger>
      <SheetContent className="w-full max-w-lg overflow-y-auto p-4 sm:p-6">
        <SheetHeader className="border-b pb-4 pr-7 text-left">
          <SheetTitle className="flex items-center gap-2"><PlugZap className="size-5 text-primary" />{t("enterprise.connect")}</SheetTitle>
          <SheetDescription className="break-all">{enterprise.workspaceName} · {gatewayLabel}</SheetDescription>
        </SheetHeader>
        <div className="mt-4 grid gap-3">
          {CC_SWITCH_IMPORT_TARGETS.map(({ app, label }) => {
            const Icon = app === CC_SWITCH_APP.CODEX ? SquareTerminal : Bot;
            const url = agentEndpoint(bindAddr, app, isTauri() ? gateway : window.location.origin);
            return (
              <div key={app} className="grid min-w-0 gap-4 rounded-xl border bg-card p-4">
                <div className="flex min-w-0 items-center gap-3">
                  <span className="grid size-10 shrink-0 place-items-center rounded-lg border bg-background">
                    <Icon className="size-5" strokeWidth={1.7} />
                  </span>
                  <div className="min-w-0">
                    <h4 className="text-[15px] font-semibold">{label}</h4>
                    <div className="mt-0.5 flex min-w-0 items-center gap-1">
                      <code className="break-all text-xs text-muted-foreground">{url}</code>
                      <Button variant="ghost" size="icon" className="size-6 text-muted-foreground"
                        title={t("agentProviders.copyAddress")} aria-label={`${label} · ${t("agentProviders.copyAddress")}`}
                        onClick={() => void copy(url, t("agentProviders.addressCopied"))}>
                        <Copy className="size-3.5" />
                      </Button>
                    </div>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-2 border-t pt-3 [&>button]:flex-1">
                  <Button variant="outline" size="sm" disabled={busy || copying !== null}
                    aria-label={`${label} · ${t("enterprise.copyCommand")}`}
                    onClick={() => void copyCommand(app, url)}>
                    {copying === app ? <LoaderCircle className="animate-spin" /> : <Terminal />}
                    {t("enterprise.copyCommand")}
                  </Button>
                  {onImport && <Button variant="secondary" size="sm" disabled={busy}
                    aria-label={`${label} · ${t("localKeys.importCcSwitch")}`} onClick={() => onImport(app)}>
                    <Upload />{t("localKeys.importCcSwitch")}
                  </Button>}
                </div>
              </div>
            );
          })}
        </div>
        <p className="mt-3 text-xs leading-5 text-muted-foreground">{t("enterprise.commandHint")}</p>
      </SheetContent>
    </Sheet>
  );
}
