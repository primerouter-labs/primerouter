import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Plus, Trash2 } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "../../components/ui/dialog";
import type { StoredClientUser } from "../../shared/api/client";
import { clientErrorPresentation } from "../../shared/api/errors";

export function SavedKeysDialog({ desktop, users, active, busy, onClose, onAdd, onForget }: {
  desktop: boolean;
  users: StoredClientUser[];
  active: string;
  busy: boolean;
  onClose: () => void;
  onAdd: (key: string) => Promise<void>;
  onForget: (user: StoredClientUser) => Promise<void>;
}) {
  const { t } = useTranslation("app");
  const [value, setValue] = useState("");
  const [pending, setPending] = useState<StoredClientUser>();
  const [error, setError] = useState("");
  async function submit() {
    setError("");
    try {
      if (pending) {
        await onForget(pending);
        setPending(undefined);
      } else {
        await onAdd(value.trim());
        onClose();
      }
    } catch (cause) {
      setError(clientErrorPresentation(cause).title);
    }
  }
  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose(); }}>
    <DialogContent closeLabel={t("common.close")}>
      <DialogHeader>
        <DialogTitle>{t("savedKeys.title")}</DialogTitle>
        <DialogDescription>{t(desktop ? "savedKeys.device" : "savedKeys.browser")}</DialogDescription>
      </DialogHeader>
      <div className="space-y-3 px-5 py-4">
        <form className="flex flex-wrap gap-2" onSubmit={event => { event.preventDefault(); if (!busy && value.trim() && !pending) void submit(); }}>
          <Input className="min-w-36 flex-1" type="password" autoComplete="off" placeholder={t("login.apiKey")} aria-label={t("login.apiKey")}
            value={value} disabled={busy || !!pending} onChange={event => setValue(event.target.value)} />
          <Button disabled={busy || !value.trim() || !!pending} type="submit"><Plus />{t("savedKeys.add")}</Button>
        </form>
        {error && <div role="alert" className="text-sm text-destructive">{error}</div>}
        <div className="max-h-[45dvh] divide-y overflow-y-auto">
          {users.map(user => {
            const title = user.apiKeyName || user.apiKeyPreview;
            return <div key={user.apiKeyId} className="space-y-2 py-2">
              <div className="flex items-center justify-between gap-3 text-sm">
                <div className="min-w-0">
                  <p className="truncate font-medium">{title}</p>
                  <p className="truncate text-xs text-muted-foreground">{!user.scope ? t("settings.pendingScope") : user.scope.managedByOrg
                    ? [user.scope.orgName, user.scope.workspaceName].join(" · ") : user.username || t("settings.personalKeys")}</p>
                </div>
                {active === user.apiKeyId ? <Check className="size-4 text-primary" /> :
                  <Button variant="ghost" size="sm" disabled={busy} onClick={() => setPending(user)}><Trash2 />{t("savedKeys.remove")}</Button>}
              </div>
              {pending === user && <div className="space-y-2 rounded-md bg-muted p-3 text-sm">
                <p>{t(desktop ? "savedKeys.removeDevice" : "savedKeys.removeBrowser")}</p>
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="outline" disabled={busy} onClick={() => setPending(undefined)}>{t("common.cancel")}</Button>
                  <Button size="sm" variant="destructive" disabled={busy} onClick={() => void submit()}>{t("savedKeys.confirm")}</Button>
                </div>
              </div>}
            </div>;
          })}
        </div>
      </div>
    </DialogContent>
  </Dialog>;
}
