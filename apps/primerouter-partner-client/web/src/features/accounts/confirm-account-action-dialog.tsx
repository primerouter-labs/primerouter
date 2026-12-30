import { AlertTriangle, Loader2, X } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "../../components/ui/dialog";
import type {
  OAuthAccountView,
  PartnerLlmAccountBatchDeleteItem,
  PartnerLlmAccountLifecycleView
} from "../../api";
import { ACCOUNT_CONFIRM_ACTION } from "../../constants/domain";
import { accountDisplayName } from "../../domain/account-lifecycle";
import type { Translate } from "../../domain/llm-provider";

export type PendingAccountAction =
  | { type: typeof ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING; rows: PartnerLlmAccountLifecycleView[]; accountName: string; count: number }
  | { type: typeof ACCOUNT_CONFIRM_ACTION.DELETE; accountKey?: string; registrationId?: string; accountName: string }
  | { type: typeof ACCOUNT_CONFIRM_ACTION.DELETE_BULK; items: PartnerLlmAccountBatchDeleteItem[]; accountName: string; count: number }
  ;

export function deleteAccountAction(account: OAuthAccountView): PendingAccountAction {
  return {
    type: ACCOUNT_CONFIRM_ACTION.DELETE,
    accountKey: account.accountKey,
    registrationId: account.credentialRegistrationId ?? undefined,
    accountName: accountDisplayName(account)
  };
}

export function deleteSelectedAccountsAction(
  selectedRows: PartnerLlmAccountLifecycleView[],
  t: Translate
): PendingAccountAction | null {
  const items = selectedRows.filter((row) => row.actions.delete).map((row) => ({
    lifecycleKey: row.lifecycleKey,
    accountKey: row.local?.accountKey,
    credentialRegistrationId: row.remote?.credentialRegistrationId
  })).filter((item) => item.accountKey || item.credentialRegistrationId);
  if (!items.length) {
    return null;
  }
  return {
    type: ACCOUNT_CONFIRM_ACTION.DELETE_BULK,
    items,
    accountName: t("accounts:selectedCount", { count: items.length }),
    count: items.length
  };
}

export function deleteLifecycleAccountAction(
  row: PartnerLlmAccountLifecycleView
): PendingAccountAction | null {
  if (!row.remote) {
    return null;
  }
  return {
    type: ACCOUNT_CONFIRM_ACTION.DELETE,
    registrationId: row.remote.credentialRegistrationId,
    accountName: row.displayName
  };
}

type ConfirmAccountActionDialogProps = {
  action: PendingAccountAction | null;
  busy: boolean;
  t: Translate;
  onCancel: () => void;
  onConfirm: () => void;
};

export function ConfirmAccountActionDialog({
  action,
  busy,
  t,
  onCancel,
  onConfirm
}: ConfirmAccountActionDialogProps) {
  if (!action) {
    return null;
  }
  const title = confirmAccountActionTitle(action, t);
  const description = confirmAccountActionDescription(action, t);
  const confirmLabel = confirmAccountActionLabel(action, t);
  const destructive =
    action.type === ACCOUNT_CONFIRM_ACTION.DELETE || action.type === ACCOUNT_CONFIRM_ACTION.DELETE_BULK;

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onCancel();
      }}
    >
      <DialogContent
        className="w-[calc(100%-2rem)] max-w-md p-0"
        showCloseButton={false}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <div className="flex items-start justify-between gap-3 border-b border-border/70 px-5 py-4">
          <div className="flex min-w-0 items-start gap-3">
            <div className={`mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-md ${destructive ? "bg-destructive/10 text-destructive" : "bg-amber-500/10 text-amber-600"}`}>
              <AlertTriangle className="size-4" />
            </div>
            <div className="min-w-0">
              <DialogTitle className="text-sm">{title}</DialogTitle>
              <div className="mt-1 break-words text-xs leading-5 text-muted-foreground">{description}</div>
            </div>
          </div>
          <Button size="icon" variant="ghost" aria-label={t("common:close")} onClick={onCancel} disabled={busy}>
            <X className="size-4" />
          </Button>
        </div>
        <div className="flex flex-col-reverse gap-2 border-t border-border/70 bg-muted/20 px-5 py-4 sm:flex-row sm:justify-end">
          <Button variant="outline" onClick={onCancel} disabled={busy}>
            {t("common:cancel")}
          </Button>
          <Button variant={destructive ? "destructive" : "default"} onClick={onConfirm} disabled={busy}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : null}
            {confirmLabel}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function confirmAccountActionTitle(action: PendingAccountAction, t: Translate) {
  switch (action.type) {
    case ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING:
      return t("accounts:confirmEnableRoutingTitle");
    case ACCOUNT_CONFIRM_ACTION.DELETE:
      return t("accounts:confirmDeleteTitle");
    case ACCOUNT_CONFIRM_ACTION.DELETE_BULK:
      return t("accounts:confirmBulkDeleteTitle");
  }
}

function confirmAccountActionDescription(action: PendingAccountAction, t: Translate) {
  switch (action.type) {
    case ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING:
      return t("accounts:routingMinimumOnlineWarning");
    case ACCOUNT_CONFIRM_ACTION.DELETE:
      return t("accounts:confirmDeleteDescription");
    case ACCOUNT_CONFIRM_ACTION.DELETE_BULK:
      return t("accounts:confirmBulkDeleteDescription", { count: action.count });
  }
}

function confirmAccountActionLabel(action: PendingAccountAction, t: Translate) {
  switch (action.type) {
    case ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING:
      return t("accounts:confirmEnableRouting");
    case ACCOUNT_CONFIRM_ACTION.DELETE:
      return t("accounts:confirmDelete");
    case ACCOUNT_CONFIRM_ACTION.DELETE_BULK:
      return t("accounts:confirmBulkDelete");
  }
}
