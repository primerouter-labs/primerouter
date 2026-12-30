import {ClientResources} from "../content/ClientContent";
import type { ReactNode } from "react";
import {
  Database,
  CircleAlert,
  ExternalLink,
  LogOut,
  Trash2,
  Network,
  Waypoints,
  ShieldCheck,
  type LucideIcon
} from "lucide-react";
import { NavLink } from "react-router-dom";
import type { Translate } from "../../domain/llm-provider";
import { cn } from "../../lib/utils";
import { ClientUpdateDialog } from "../update/client-update-dialog";
import { APP_VIEW, appViewPath, type AppView } from "./app-route";
import { PrimeRouterMark } from "../../components/brand/PrimeRouterMark";
import { desktopMihomoAvailable } from "../../api/desktop-mihomo";

const navigationItems: Array<{
  view: AppView;
  labelKey: string;
  icon: LucideIcon;
}> = [
  { view: APP_VIEW.ACCOUNTS, labelKey: "nav:accounts", icon: Database },
  { view: APP_VIEW.ERRORS, labelKey: "nav:errors", icon: CircleAlert },
  { view: APP_VIEW.PROXIES, labelKey: "nav:proxies", icon: Network },
  { view: APP_VIEW.CLASH_NODES, labelKey: "proxies:mihomo.title", icon: Waypoints },
  { view: APP_VIEW.TRUST, labelKey: "nav:trust", icon: ShieldCheck }
];

type AppSidebarProps = {
  clientVersion: string;
  partnerUsername?: string | null;
  partnerOrgName?: string | null;
  partnerOrgSlug?: string | null;
  status?: ReactNode;
  onSwitchPartner: () => void;
  onClearLocalData: () => void;
  onUpdateError: (error: unknown) => void;
  t: Translate;
  onNavigate?: () => void;
};

export function AppSidebar({
  clientVersion,
  partnerUsername,
  partnerOrgName,
  partnerOrgSlug,
  status,
  onSwitchPartner,
  onClearLocalData,
  onUpdateError,
  t,
  onNavigate
}: AppSidebarProps) {
  return (
    <div className="flex h-full min-h-0 flex-col">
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
            <span className="flex min-w-0 items-center gap-1 text-sm font-semibold text-foreground">
              <span className="truncate">PrimeRouter</span>
              <ExternalLink className="size-3 shrink-0 text-muted-foreground opacity-60 transition-opacity group-hover:opacity-100" />
            </span>
            <span className="block truncate text-xs text-muted-foreground transition-colors group-hover:text-foreground">{t("app:providerConsole")}</span>
          </a>
        </span>
      </div>

      <nav className="mt-5 flex-1 space-y-1 overflow-x-hidden overflow-y-auto pr-1">
        {navigationItems.filter((item) => item.view !== APP_VIEW.CLASH_NODES || desktopMihomoAvailable()).map((item) => {
          const Icon = item.icon;
          return (
            <NavLink
              key={item.view}
              to={appViewPath(item.view)}
              className={({ isActive }) => cn(
                "group flex min-h-9 w-full items-center gap-2 rounded-md px-3 text-left text-sm font-medium no-underline outline-none transition-colors focus-visible:ring-[3px] focus-visible:ring-inset focus-visible:ring-ring/40",
                isActive
                  ? "bg-primary text-primary-foreground shadow-sm"
                  : "text-muted-foreground hover:bg-accent hover:text-accent-foreground"
              )}
              onClick={onNavigate}
            >
              <Icon className="size-4 shrink-0" />
              <span className="min-w-0 flex-1 truncate">{t(item.labelKey)}</span>
            </NavLink>
          );
        })}
        <ClientResources variant="menu" onNavigate={onNavigate}/>
      </nav>

      <div className="space-y-2 border-t border-border/70 px-2 pt-3">
        {status}
        {partnerOrgName || partnerOrgSlug ? (
          <p className="truncate rounded bg-primary/10 px-2 py-1 text-xs font-medium text-primary">
            {t("byok:orgBadge", { name: partnerOrgName || partnerOrgSlug })}
          </p>
        ) : null}
        {partnerUsername ? (
          <p className="mb-2 truncate text-xs text-muted-foreground">
            {t("common:upstreamAccountIdentity", { username: partnerUsername })}
          </p>
        ) : null}
        <button
          type="button"
          className="flex min-h-9 w-full items-center gap-2 rounded-md px-2 text-left text-sm text-muted-foreground outline-none transition-colors hover:bg-accent hover:text-accent-foreground focus-visible:ring-[3px] focus-visible:ring-ring/40"
          onClick={() => {
            onSwitchPartner();
            onNavigate?.();
          }}
        >
          <LogOut className="size-4 shrink-0" />
          <span className="truncate">{t("common:switchPartner")}</span>
        </button>
        <div className="mt-3 border-t border-border/70 pt-3">
          <button
            type="button"
            className="flex min-h-9 w-full items-center gap-2 rounded-md px-2 text-left text-sm text-destructive outline-none transition-colors hover:bg-destructive/10 focus-visible:ring-[3px] focus-visible:ring-destructive/25"
            onClick={() => {
              onClearLocalData();
              onNavigate?.();
            }}
          >
            <Trash2 className="size-4 shrink-0" />
            <span className="truncate">{t("localData:action")}</span>
          </button>
        </div>
        <div className="border-t border-border/60 pt-2">
          <ClientUpdateDialog clientVersion={clientVersion} t={t} onError={onUpdateError} />
        </div>
      </div>
    </div>
  );
}
