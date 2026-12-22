import { Globe, Loader2, ShieldAlert } from "lucide-react";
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
import type { Translate } from "../../domain/llm-provider";

export function ConfirmOutboundDomainsDialog({
  open,
  domains,
  channelLabel,
  busy,
  t,
  onCancel,
  onConfirm
}: {
  open: boolean;
  domains: readonly string[];
  channelLabel?: string | null;
  busy: boolean;
  t: Translate;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !busy) onCancel();
      }}
    >
      <DialogContent
        className="max-w-lg gap-0 p-0"
        closeLabel={t("common:close")}
        showCloseButton={!busy}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <DialogHeader className="border-b border-border/70 px-5 py-4 pr-12">
          <DialogTitle className="flex items-center gap-2">
            <ShieldAlert className="size-4 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden="true" />
            <span>{t("upload:confirmOutboundDomainsTitle")}</span>
          </DialogTitle>
          <DialogDescription>
            {channelLabel
              ? t("upload:confirmOutboundDomainsChannelDescription", { channel: channelLabel })
              : t("upload:confirmOutboundDomainsDescription")}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-3 px-5 py-4">
          <div className="flex items-center gap-1.5 text-xs font-medium text-foreground">
            <Globe className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
            <span>{t("upload:allowedOutboundDomains")}</span>
          </div>
          <div className="flex flex-wrap gap-1.5 rounded-md border border-border/80 bg-muted/30 p-3">
            {domains.map((domain) => (
              <Badge key={domain} tone="neutral" className="font-mono text-xs font-normal">
                {domain}
              </Badge>
            ))}
          </div>
          <p className="text-xs leading-5 text-muted-foreground">
            {t("upload:allowedOutboundDomainsHint")}
          </p>
        </div>

        <DialogFooter className="border-t border-border/70 bg-muted/20 px-5 py-3">
          <Button variant="outline" size="sm" disabled={busy} onClick={onCancel}>
            {t("common:cancel")}
          </Button>
          <Button size="sm" disabled={busy || !domains.length} onClick={onConfirm}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : null}
            {t("upload:confirmOutboundDomainsAction")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
