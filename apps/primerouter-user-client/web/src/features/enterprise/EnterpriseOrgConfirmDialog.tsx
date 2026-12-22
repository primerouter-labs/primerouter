import { Building2, CheckCircle2, Layers3, Loader2, ShieldAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "../../components/ui/dialog";
import type { ClientEnterpriseCatalogSummary } from "../../shared/api/types";

type Props = {
  enterprise: ClientEnterpriseCatalogSummary;
  orgId: string;
  busy: boolean;
  onClose: () => void;
  onConfirm: () => Promise<void>;
};

export function EnterpriseOrgConfirmDialog({
  enterprise,
  orgId,
  busy,
  onClose,
  onConfirm
}: Props) {
  const { t } = useTranslation("app");
  const orgLabel = enterprise.orgName ? `${enterprise.orgName} (${orgId})` : orgId;

  return (
    <Dialog open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
      <DialogContent className="max-w-lg gap-0" closeLabel={t("common.close")}>
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <ShieldAlert className="size-4 shrink-0 text-amber-600 dark:text-amber-400" />
            <span>{t("enterprise.outboundTrustPendingTitle")}</span>
          </DialogTitle>
          <DialogDescription>
            {t("enterprise.outboundTrustPendingDescription", { org: orgLabel })}
          </DialogDescription>
        </DialogHeader>
        <div className="px-5 py-4">
          <div className="flex flex-wrap items-center gap-2 rounded-lg border bg-muted/30 px-3.5 py-3 text-xs">
            <Building2 className="size-4 shrink-0 text-muted-foreground" />
            {enterprise.orgName ? (
              <span className="font-medium text-foreground [overflow-wrap:anywhere]">
                {enterprise.orgName}
              </span>
            ) : null}
            <Badge variant="outline" className="font-mono text-[11px] font-normal">
              {orgId}
            </Badge>
            {enterprise.workspaceName ? (
              <span className="inline-flex min-w-0 items-center gap-1 rounded-md border bg-background/80 px-2 py-0.5 text-[11px] text-muted-foreground [overflow-wrap:anywhere]">
                <Layers3 className="size-3 shrink-0" />
                {enterprise.workspaceName}
              </span>
            ) : null}
          </div>
        </div>
        <DialogFooter>
          <Button type="button" variant="outline" size="sm" disabled={busy} onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="button" size="sm" disabled={busy} onClick={() => void onConfirm()}>
            {busy ? <Loader2 className="size-3.5 animate-spin" /> : <CheckCircle2 className="size-3.5" />}
            {t("trust.outboundDomains.confirmDialogAction")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
