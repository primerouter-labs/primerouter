import { AlertTriangle, Loader2, Trash2 } from "lucide-react";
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

type ClearLocalDataDialogProps = {
  open: boolean;
  busy: boolean;
  t: Translate;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
};

export function ClearLocalDataDialog({
  open,
  busy,
  t,
  onOpenChange,
  onConfirm
}: ClearLocalDataDialogProps) {
  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!busy) onOpenChange(nextOpen);
      }}
    >
      <DialogContent
        className="max-w-lg gap-0 p-0"
        showCloseButton={false}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <DialogHeader className="border-b border-border/70 px-5 py-5">
          <div className="flex items-start gap-3">
            <span className="mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-md bg-destructive/10 text-destructive">
              <AlertTriangle className="size-4" />
            </span>
            <div className="min-w-0">
              <DialogTitle>{t("localData:title")}</DialogTitle>
              <DialogDescription className="mt-1.5">
                {t("localData:description")}
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>

        <div className="space-y-3 px-5 py-5 text-sm">
          <p className="font-medium text-destructive">{t("localData:irreversible")}</p>
          <ul className="list-disc space-y-2 pl-5 text-muted-foreground marker:text-muted-foreground/70">
            <li>{t("localData:localRemoved")}</li>
            <li>{t("localData:platformPreserved")}</li>
            <li>{t("localData:schedulingContinues")}</li>
            <li>{t("localData:manageAgain")}</li>
          </ul>
        </div>

        <DialogFooter className="border-t border-border/70 bg-muted/20 px-5 py-4">
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={busy}>
            {t("common:cancel")}
          </Button>
          <Button variant="destructive" onClick={onConfirm} disabled={busy}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <Trash2 className="size-4" />}
            {busy ? t("localData:clearing") : t("localData:confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
