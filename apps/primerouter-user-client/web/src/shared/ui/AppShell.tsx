import { ClientResources, ClientAnnouncements } from "../../features/content/ClientContent";
import { isTauri } from "@tauri-apps/api/core";
import { useEffect, useState, type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";
import {
  Copy,
  ExternalLink,
  Globe,
  History,
  KeyRound,
  Layers,
  PlugZap,
  Menu,
  RefreshCcw,
  ShieldCheck,
  X
} from "lucide-react";
import { Toaster, toast } from "sonner";
import { Button } from "../../components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "../../components/ui/tooltip";
import { cn } from "../../lib/utils";
import { gatewayUrl } from "../lib/format";
import { GatewayUrlTooltip } from "./GatewayUrlTooltip";
import type { ClientSession } from "../api/client";
import type { ClientUpdateSnapshot } from "../api/types";
import type { ClientErrorPresentation } from "../api/errors";
import { useTranslation } from "react-i18next";
import { ModelSpeedSettings } from "../../features/local-keys/ModelSpeedSettings";
import { LanguageSelect } from "./LanguageSelect";
import { ClientUpdateDialog, ClientUpdateTrigger, canCheckClientUpdate } from "../../features/update/ClientUpdateDialog";
import { PrimeRouterMark } from "../../components/brand/PrimeRouterMark";
import { CLIENT_SECTION, type ClientSection } from "../constants/domain";

export { CLIENT_SECTION, type ClientSection };

const LOADING_ITEM = { id: CLIENT_SECTION.PLATFORM_ROUTING, labelKey: "common.loading", descriptionKey: "common.loading", icon: Layers } as const;
const WORKSPACE_ITEM = { id: CLIENT_SECTION.PLATFORM_ROUTING, labelKey: "enterprise.workspaceTitle", descriptionKey: "enterprise.description", icon: Layers } as const;

const NAV_ITEMS: Array<{ id: ClientSection; labelKey: string; descriptionKey: string; icon: LucideIcon }> = [
  { id: CLIENT_SECTION.PLATFORM_ROUTING, labelKey: "platformRouting.title", descriptionKey: "platformRouting.description", icon: KeyRound },
  { id: CLIENT_SECTION.AGENTS, labelKey: "agentProviders.title", descriptionKey: "agentProviders.agents", icon: PlugZap },
  { id: CLIENT_SECTION.REQUESTS, labelKey: "nav.requests", descriptionKey: "usage:description", icon: History },
  { id: CLIENT_SECTION.TRUST, labelKey: "nav.trust", descriptionKey: "trust.description", icon: ShieldCheck },
  { id: CLIENT_SECTION.OUTBOUND_ALLOWLIST, labelKey: "nav.outboundAllowlist", descriptionKey: "trust.outboundDomains.pageDescription", icon: Globe },
];

function navigationItems(managedByOrg?: boolean) {
  if (managedByOrg === false) return NAV_ITEMS;
  return [managedByOrg ? WORKSPACE_ITEM : LOADING_ITEM, ...NAV_ITEMS.slice(1)];
}

export function AppShell({
  allowedSpeeds,
  activeSection,
  managedByOrg,
  accountControl,
  apiKeyPresent,
  bindAddr,
  busy,
  children,
  error,
  notice,
  session,
  updateStatus,
  onCheckUpdate,
  onInstallUpdate,
  onAutoUpdateChange,
  onRefresh,
  onSectionChange
}: {
  activeSection: ClientSection;
  allowedSpeeds?: Record<string, string[]>;
  managedByOrg?: boolean;
  accountControl: ReactNode;
  apiKeyPresent: boolean;
  bindAddr?: string;
  busy: boolean;
  children: ReactNode;
  error: ClientErrorPresentation | null;
  notice: string | null;
  session: ClientSession;
  updateStatus: ClientUpdateSnapshot | null;
  onCheckUpdate: () => Promise<void>;
  onInstallUpdate: () => Promise<void>;
  onAutoUpdateChange: (enabled: boolean) => Promise<void>;
  onRefresh: () => void;
  onSectionChange: (section: ClientSection) => void;
}) {
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const [updateDialogOpen, setUpdateDialogOpen] = useState(false);
  const desktop = isTauri();
  const { t } = useTranslation("app");
  const items = navigationItems(managedByOrg);
  const activeItem = items.find(item => item.id === activeSection) ?? items[0];

  function openUpdateDialog() {
    setMobileMenuOpen(false);
    setUpdateDialogOpen(true);
    if (canCheckClientUpdate(busy, updateStatus)) {
      void onCheckUpdate();
    }
  }

  useEffect(() => {
    const media = window.matchMedia("(min-width: 768px)");
    const closeMenu = () => { if (media.matches) setMobileMenuOpen(false); };
    media.addEventListener("change", closeMenu);
    return () => media.removeEventListener("change", closeMenu);
  }, []);

  useEffect(() => {
    if (notice) toast.success(notice);
  }, [notice]);

  useEffect(() => {
    if (!error) return;
    toast.error(error.title, {
      description: error.details.length ? error.details.join("\n") : undefined
    });
  }, [error]);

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
            description: "whitespace-pre-wrap text-muted-foreground"
          }
        }}
      />

      <aside className="client-sidebar min-h-0 overflow-y-auto border-r border-border/70 bg-sidebar px-2.5 py-3">
        <Sidebar
          accountControl={accountControl}
          activeSection={activeSection}
          managedByOrg={managedByOrg}
          apiKeyPresent={apiKeyPresent}
          bindAddr={bindAddr}
          updateStatus={updateStatus}
          onOpenUpdate={openUpdateDialog}
          onSectionChange={onSectionChange}
        />
      </aside>

      {mobileMenuOpen && !desktop ? (
        <div className="client-mobile-menu fixed inset-0 z-50">
          <button
            type="button"
            className="absolute inset-0 bg-black/50 backdrop-blur-sm"
            aria-label={t("common.close")}
            onClick={() => setMobileMenuOpen(false)}
          />
          <aside className="absolute inset-y-0 left-0 w-[min(86vw,22rem)] overflow-y-auto border-r bg-card px-3 py-4 shadow-xl">
            <Button
              className="absolute right-3 top-3"
              size="icon"
              variant="ghost"
              aria-label={t("common.close")}
              onClick={() => setMobileMenuOpen(false)}
            >
              <X />
            </Button>
            <Sidebar
              accountControl={accountControl}
              activeSection={activeSection}
              managedByOrg={managedByOrg}
              apiKeyPresent={apiKeyPresent}
              bindAddr={bindAddr}
              updateStatus={updateStatus}
              onOpenUpdate={openUpdateDialog}
              onNavigate={() => setMobileMenuOpen(false)}
              onSectionChange={(section) => {
                onSectionChange(section);
                setMobileMenuOpen(false);
              }}
            />
          </aside>
        </div>
      ) : null}

      <ClientUpdateDialog
        open={updateDialogOpen}
        onOpenChange={setUpdateDialogOpen}
        busy={busy}
        status={updateStatus}
        onCheck={onCheckUpdate}
        onInstall={onInstallUpdate}
        onAutoUpdateChange={onAutoUpdateChange}
      />

      <div className="client-shell-content flex h-full min-h-0 min-w-0 flex-1 flex-col">
        <header className="@container z-30 flex min-h-12 shrink-0 flex-wrap items-center gap-2 border-b border-border/70 bg-background px-4 py-1.5">
            <div className="mr-auto flex min-w-0 flex-1 items-center gap-2">
              <Button
                className="client-menu-trigger"
                size="icon"
                variant="outline"
                aria-label={t("shell.console")}
                onClick={() => setMobileMenuOpen(true)}
              >
                <Menu />
              </Button>
              <h1 className="truncate text-sm font-semibold" title={t(activeItem.descriptionKey)}>{t(activeItem.labelKey)}</h1>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              {apiKeyPresent && managedByOrg !== undefined && (
                <ModelSpeedSettings key={session.apiKeyId} allowedSpeeds={managedByOrg ? allowedSpeeds ?? {} : undefined} />
              )}
              <LanguageSelect compact />
              <Button
                disabled={busy}
                variant="ghost"
                size="icon"
                aria-label={t("common.sync")}
                title={t("common.sync")}
                onClick={onRefresh}
              >
                <RefreshCcw className={busy ? "animate-spin" : undefined} />
              </Button>
            </div>
        </header>

        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden px-2.5 py-3 sm:px-3 lg:px-4 xl:px-5">
          <div className={cn("client-main-content mx-auto flex min-h-0 min-w-0 w-full flex-1 flex-col gap-3 overflow-hidden", activeSection !== CLIENT_SECTION.AGENTS && "max-w-[1680px]")}><ClientAnnouncements owner={session.userId}/>{children}</div>
        </main>
      </div>
    </div>
  );
}

function Sidebar({
  activeSection,
  managedByOrg,
  accountControl,
  apiKeyPresent,
  bindAddr,
  updateStatus,
  onOpenUpdate,
  onNavigate,
  onSectionChange
}: {
  activeSection: ClientSection;
  managedByOrg?: boolean;
  accountControl: ReactNode;
  apiKeyPresent: boolean;
  bindAddr?: string;
  updateStatus: ClientUpdateSnapshot | null;
  onOpenUpdate: () => void;
  onNavigate?: () => void;
  onSectionChange: (section: ClientSection) => void;
}) {
  const { t } = useTranslation("app");
  return (
    <div className="flex min-h-full flex-col">
      <Brand />
      <nav className="mt-5 flex-1 space-y-1 pr-1" aria-label={t("shell.navigation")}>
        {navigationItems(managedByOrg).map((item) => (
          <NavButton
            key={item.id}
            active={activeSection === item.id}
            icon={item.icon}
            label={t(item.labelKey)}
            onClick={() => onSectionChange(item.id)}
          />
        ))}
        <ClientResources variant="menu" onNavigate={onNavigate}/>
      </nav>

      <div className="mt-4 space-y-2 border-t border-border/70 px-2 pt-3">
        <TooltipProvider delayDuration={160}>
          <Tooltip>
            <TooltipTrigger asChild>
              <button type="button" className="flex w-full min-w-0 items-center gap-2 rounded-md py-1.5 text-left text-[11px] outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring" aria-label={t("agentProviders.copyAddress")}
                onClick={() => void navigator.clipboard.writeText(gatewayUrl(bindAddr)).then(
                  () => toast.success(t("agentProviders.addressCopied")),
                  () => toast.error(t("agentProviders.copyFailed"))
                )}>
                <span className="min-w-0 max-w-full text-muted-foreground">
                  <span className="block">{t("shell.localEndpoint")}</span>
                  <span className="flex min-w-0 items-center gap-1.5 text-foreground">
                    <span className="truncate font-mono">{gatewayUrl(bindAddr)}</span>
                    <Copy className="size-3.5 shrink-0" />
                  </span>
                </span>
              </button>
            </TooltipTrigger>
            <TooltipContent side="right" className="max-w-[min(34rem,calc(100vw-2rem))]"><GatewayUrlTooltip bindAddr={bindAddr} /></TooltipContent>
          </Tooltip>
        </TooltipProvider>
        <div className="mb-2 min-w-0">
          <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-muted-foreground">
            <span className={cn("size-1.5 rounded-full", apiKeyPresent ? "bg-emerald-500" : "bg-amber-500")} />
            <span>{apiKeyPresent ? t(managedByOrg ? "enterprise.connected" : "shell.keyConnected") : t("shell.keyWaiting")}</span>
          </div>
        </div>
        {accountControl}
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-1 border-t border-border/60 pt-2">
          <ClientUpdateTrigger status={updateStatus} onClick={onOpenUpdate} />
        </div>
      </div>
    </div>
  );
}

function Brand() {
  const { t } = useTranslation("app");
  return (
    <div className="flex items-center gap-3 rounded-md px-2 py-1.5">
      <a
        href="https://primerouter.com"
        target="_blank"
        rel="noreferrer"
        className="flex size-9 shrink-0 items-center justify-center rounded-md outline-none transition-transform hover:scale-[1.03] focus-visible:ring-[3px] focus-visible:ring-ring/40"
      >
        <PrimeRouterMark />
        <span className="sr-only">PrimeRouter</span>
      </a>
      <span className="min-w-0">
        <a
          href="https://primerouter.com"
          target="_blank"
          rel="noreferrer"
          className="group block min-w-0 rounded-sm outline-none focus-visible:ring-[3px] focus-visible:ring-ring/40"
        >
          <span className="flex min-w-0 items-center gap-1 text-sm font-semibold">
            <span className="truncate">PrimeRouter</span>
            <ExternalLink className="size-3 shrink-0 text-muted-foreground opacity-60 transition-opacity group-hover:opacity-100" />
          </span>
          <span className="block truncate text-xs text-muted-foreground transition-colors group-hover:text-foreground">{t("shell.console")}</span>
        </a>
      </span>
    </div>
  );
}

function NavButton({
  active,
  icon: Icon,
  label,
  onClick
}: {
  active: boolean;
  icon: LucideIcon;
  label: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      aria-current={active ? "page" : undefined}
      className={cn(
        "flex min-h-9 w-full items-center gap-2 rounded-md px-3 text-left text-sm font-medium outline-none transition-colors focus-visible:ring-[3px] focus-visible:ring-ring/40",
        active
          ? "bg-primary text-primary-foreground shadow-sm"
          : "text-muted-foreground hover:bg-accent hover:text-accent-foreground"
      )}
      onClick={onClick}
    >
      <Icon className="size-4 shrink-0" />
      <span className="truncate">{label}</span>
    </button>
  );
}
