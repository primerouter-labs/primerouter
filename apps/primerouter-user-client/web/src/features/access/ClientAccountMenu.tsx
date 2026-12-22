import { useState } from "react";
import { Building2, Check, ChevronDown, KeyRound, Layers, Settings2, LogOut, Trash2, UserRound } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from "../../components/ui/dropdown-menu";
import type { ClientSession, StoredClientUser } from "../../shared/api/client";
import type { ClientEnterpriseCatalogSummary } from "../../shared/api/types";
import { SavedKeysDialog } from "./SavedKeysDialog";
import { ClearLocalDataDialog } from "../settings/ClearLocalDataDialog";

function groupKeys(users: StoredClientUser[]) {
  const groups = new Map<string, StoredClientUser[]>();
  for (const user of users) {
    const { scope } = user;
    const group = !scope ? "pending" : scope.managedByOrg ? "org:" + scope.orgId : "personal";
    const entries = groups.get(group);
    if (entries) entries.push(user);
    else groups.set(group, [user]);
  }
  return Array.from(groups);
}

export function ClientAccountMenu({ session, enterprise, storedUsers, desktopMode, busy, onAddKey, onForgetKey, onSwitchUser, onLogout, onClearLocalData }: {
  session: ClientSession;
  enterprise?: ClientEnterpriseCatalogSummary | null;
  storedUsers: StoredClientUser[];
  desktopMode: boolean;
  busy: boolean;
  onAddKey: (key: string) => Promise<void>;
  onForgetKey: (user: StoredClientUser) => Promise<void>;
  onSwitchUser: (id: string, apiKeyId: string) => Promise<void>;
  onLogout: () => Promise<void>;
  onClearLocalData: () => Promise<void>;
}) {
  const { t } = useTranslation("app");
  const [clearOpen, setClearOpen] = useState(false);
  const keyName = session.apiKeyName || session.apiKeyPreview;
  const context = enterprise?.managedByOrg
    ? [enterprise.orgName, enterprise.workspaceName].filter(Boolean).join(" · ")
    : session.username;
  const groups = groupKeys(storedUsers);
  const [manage, setManage] = useState(false);

  return <>
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" disabled={busy} className="h-auto w-full justify-start gap-2 px-2 py-2 text-left">
          {enterprise?.managedByOrg ? <Building2 className="size-4 shrink-0" /> : <UserRound className="size-4 shrink-0" />}
          <span className="min-w-0 flex-1">
            <span className="block truncate" title={t("shell.currentApiKey") + " · " + keyName}>{keyName}</span>
            {context && <span className="mt-0.5 block truncate text-xs font-normal text-muted-foreground" title={context}>{context}</span>}
          </span>
          <ChevronDown className="size-3.5 shrink-0" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        side="top"
        collisionPadding={8}
        className="flex max-h-[var(--radix-dropdown-menu-content-available-height)] w-80 max-w-[calc(100vw-1rem)] flex-col"
      >
        {storedUsers.length > 1 ? (
          <DropdownMenuLabel className="shrink-0 border-b border-border px-2.5 py-2">
            {t("settings.switchKey")}
          </DropdownMenuLabel>
        ) : null}
        {groups.length ? (
          <div className="min-h-0 overflow-y-auto overscroll-contain">
            {groups.map(([id, users]) => {
              const { scope } = users[0];
              const Icon = !scope ? KeyRound : scope.managedByOrg ? Building2 : UserRound;
              const heading = !scope ? t("settings.pendingScope")
                : scope.managedByOrg ? scope.orgName || t("settings.organizationKeys")
                : t("settings.personalKeys");
              return (
                <DropdownMenuGroup key={id} aria-label={heading} className="py-1 [&+&]:border-t [&+&]:border-border">
                  <DropdownMenuLabel className="flex items-center gap-2 px-2.5 text-xs font-medium text-muted-foreground">
                    <Icon className="size-3.5 shrink-0" />
                    <span className="min-w-0 break-words">{heading}</span>
                  </DropdownMenuLabel>
                  {users.map(user => {
                    const selected = user.userId === session.userId && user.apiKeyId === session.apiKeyId;
                    const title = user.apiKeyName || user.apiKeyPreview;
                    const subtitle = user.scope?.managedByOrg ? user.scope.workspaceName : user.username;
                    return (
                      <DropdownMenuItem
                        key={user.apiKeyId}
                        aria-current={selected || undefined}
                        textValue={title}
                        disabled={busy}
                        className="gap-3 rounded-md px-2.5 py-2 aria-[current=true]:bg-primary/10"
                        onSelect={() => { if (!selected) void onSwitchUser(user.userId, user.apiKeyId); }}
                      >
                        <span className="min-w-0 flex-1">
                          <span className="block truncate font-medium" title={title}>{title}</span>
                          {subtitle && (
                            <span className="mt-0.5 flex items-center gap-1 text-xs text-muted-foreground">
                              {user.scope?.managedByOrg && <Layers className="size-3 shrink-0" aria-hidden />}
                              <span className="truncate" title={subtitle}>{subtitle}</span>
                            </span>
                          )}
                        </span>
                        {selected && <Check className="text-primary" aria-hidden />}
                      </DropdownMenuItem>
                    );
                  })}
                </DropdownMenuGroup>
              );
            })}
          </div>
        ) : (
          <DropdownMenuLabel className="truncate">{keyName}</DropdownMenuLabel>
        )}
        <DropdownMenuSeparator className="shrink-0" />
        <DropdownMenuItem disabled={busy} onSelect={() => setManage(true)}>
          <Settings2 />{t("savedKeys.title")}
        </DropdownMenuItem>
        <DropdownMenuItem disabled={busy} onSelect={() => { void onLogout(); }}><LogOut />{t("common.logout")}</DropdownMenuItem>
        <DropdownMenuItem disabled={busy} className="text-destructive focus:text-destructive" onSelect={() => setClearOpen(true)}><Trash2 />{t("settings.clearLocalData")}</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
    {manage && <SavedKeysDialog desktop={desktopMode} users={storedUsers} active={session.apiKeyId}
      busy={busy} onClose={() => setManage(false)} onAdd={onAddKey} onForget={onForgetKey} />}
    <ClearLocalDataDialog keyName={keyName} busy={busy} open={clearOpen} onOpenChange={setClearOpen} onConfirm={async () => {
      try { await onClearLocalData(); setClearOpen(false); } catch { return; }
    }} />
  </>;
}
