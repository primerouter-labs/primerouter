import { ClientAnnouncements } from "../content/ClientContent";
import { isTauri } from "@tauri-apps/api/core";
import { type ReactNode, useEffect, useState } from "react";
import {
  Menu,
  RefreshCcw,
  X
} from "lucide-react";
import { Toaster, toast } from "sonner";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import type { PartnerInstanceAccess } from "../../api";
import type { AppLanguage, Translate } from "../../domain/llm-provider";
import { AppSidebar } from "./app-sidebar";
import type { AppView } from "./app-route";
import { LanguageSwitcher } from "./language-switcher";
import { viewSubtitle, viewTitle } from "./app-shell";
import { cn } from "../../lib/utils";
import { ClientNetworkStatus } from "./client-network-status";

export type ShellNotice = { tone: "default" | "destructive"; text: string };

type PartnerShellProps = {
  activeView: AppView;
  busy: boolean;
  statusTone: "neutral" | "success" | "warning";
  statusText: string;
  instanceAccess?: PartnerInstanceAccess | null;
  clientVersion: string;
  partnerUsername: string | null | undefined;
  partnerOrgName?: string | null;
  partnerOrgSlug?: string | null;
  accountCount: number;
  networkUserId?: string;
  currentLanguage: AppLanguage;
  notice: ShellNotice | null;
  t: Translate;
  children: ReactNode;
  dialogs?: ReactNode;
  onRefresh: () => void;
  onSwitchPartner: () => void;
  onClearLocalData: () => void;
  onUpdateError: (error: unknown) => void;
};

export function PartnerShell({
  activeView,
  busy,
  statusTone,
  statusText,
  instanceAccess,
  clientVersion,
  partnerUsername,
  partnerOrgName,
  partnerOrgSlug,
  accountCount,
  networkUserId,
  currentLanguage,
  notice,
  t,
  children,
  dialogs,
  onRefresh,
  onSwitchPartner,
  onClearLocalData,
  onUpdateError
}: PartnerShellProps) {
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const desktop = isTauri();
  const title = viewTitle(activeView, t);
  const sidebarStatus = (
    <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
      <Badge tone={statusTone}>{statusText}</Badge>
      <span className="text-[11px] text-muted-foreground">{t("common:accountCount", { count: accountCount })}</span>
    </div>
  );

  useEffect(() => {
    const media = window.matchMedia("(min-width: 768px)");
    const closeMenu = () => { if (media.matches) setMobileMenuOpen(false); };
    media.addEventListener("change", closeMenu);
    return () => media.removeEventListener("change", closeMenu);
  }, []);

  useEffect(() => {
    if (!notice) {
      return;
    }
    if (notice.tone === "destructive") {
      toast.error(notice.text);
      return;
    }
    toast.success(notice.text);
  }, [notice]);

  return (
    <div className={cn("client-shell h-dvh overflow-hidden bg-background text-foreground", desktop && "client-desktop-shell")}>
      <Toaster
        closeButton
        position="bottom-right"
        richColors
        theme="system"
        toastOptions={{
          classNames: {
            toast: "border-border bg-popover text-popover-foreground shadow-lg",
            description: "text-muted-foreground"
          }
        }}
      />
      <aside className="client-sidebar min-h-0 overflow-y-auto border-r border-border/70 bg-sidebar px-2.5 py-3">
        <AppSidebar
          clientVersion={clientVersion}
          partnerUsername={partnerUsername}
          partnerOrgName={partnerOrgName}
          partnerOrgSlug={partnerOrgSlug}
          status={sidebarStatus}
          onSwitchPartner={onSwitchPartner}
          onClearLocalData={onClearLocalData}
          onUpdateError={onUpdateError}
          t={t}
        />
      </aside>

      {mobileMenuOpen && !desktop ? (
        <div className="client-mobile-menu fixed inset-0 z-50">
          <button
            type="button"
            className="absolute inset-0 bg-black/50 backdrop-blur-sm"
            aria-label={t("common:close")}
            onClick={() => setMobileMenuOpen(false)}
          />
          <aside className="absolute inset-y-0 left-0 w-[min(86vw,22rem)] overflow-y-auto border-r bg-card px-3 py-4 shadow-xl">
            <Button
              className="absolute right-3 top-3"
              size="icon"
              variant="ghost"
              aria-label={t("common:close")}
              onClick={() => setMobileMenuOpen(false)}
            >
              <X />
            </Button>
            <AppSidebar
              clientVersion={clientVersion}
              partnerUsername={partnerUsername}
              partnerOrgName={partnerOrgName}
              partnerOrgSlug={partnerOrgSlug}
              status={sidebarStatus}
              onNavigate={() => setMobileMenuOpen(false)}
              onSwitchPartner={onSwitchPartner}
              onClearLocalData={onClearLocalData}
              onUpdateError={onUpdateError}
              t={t}
            />
          </aside>
        </div>
      ) : null}

      <div className="client-shell-content flex h-full min-h-0 min-w-0 flex-1 flex-col">
        <header className="z-30 shrink-0 border-b border-border/70 bg-background">
          <div className="flex min-h-12 flex-wrap items-center justify-between gap-2 px-4 py-1.5">
            <div className="flex min-w-0 items-center gap-2">
              <Button
                className="client-menu-trigger"
                size="icon"
                variant="outline"
                aria-label={t("app:providerConsole")}
                onClick={() => setMobileMenuOpen(true)}
              >
                <Menu />
              </Button>
              <h1 className="truncate text-sm font-semibold" title={viewSubtitle(activeView, t)}>{title}</h1>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <LanguageSwitcher
                compact
                currentLanguage={currentLanguage}
                t={t}
              />
              <Button size="icon" variant="ghost" onClick={onRefresh} disabled={busy} aria-label={t("common:refresh")} title={t("common:refresh")}>
                <RefreshCcw className={busy ? "animate-spin" : undefined} />
              </Button>
            </div>
          </div>
          {networkUserId ? <ClientNetworkStatus key={networkUserId} instanceAccess={instanceAccess} t={t} /> : null}
        </header>

        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden px-2.5 py-3 sm:px-3 lg:px-4 xl:px-5">
          <div className="partner-main-content mx-auto flex min-h-0 min-w-0 w-full max-w-[1680px] flex-1 flex-col gap-3 overflow-hidden">
            {networkUserId?<ClientAnnouncements owner={networkUserId}/>:null}
            {children}
          </div>
        </main>
        {dialogs}
      </div>
    </div>
  );
}
