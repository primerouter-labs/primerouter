import { AlertTriangle, Loader2, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "../../components/ui/dialog";

export function ClearLocalDataDialog({
  keyName,
  busy,
  open,
  onConfirm,
  onOpenChange
}: {
  keyName: string;
  busy: boolean;
  open: boolean;
  onConfirm: () => Promise<void>;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation("app");

  return (
    <Dialog open={open} onOpenChange={(nextOpen) => !busy && onOpenChange(nextOpen)}>
      <DialogContent
        className="max-w-lg gap-0"
        closeLabel={t("common.close")}
        onEscapeKeyDown={(event) => busy && event.preventDefault()}
        onPointerDownOutside={(event) => busy && event.preventDefault()}
      >
        <DialogHeader className="py-5">
          <div className="flex items-start gap-3">
            <span className="mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-md bg-destructive/10 text-destructive">
              <AlertTriangle className="size-4" />
            </span>
            <div className="min-w-0">
              <DialogTitle>{t("settings.clearLocalDataTitle")}</DialogTitle>
              <DialogDescription className="mt-1.5 break-words">
                {t("settings.clearLocalDataDialogDescription", { keyName })}
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>

        <div className="space-y-3 px-5 py-5 text-sm">
          <p className="font-medium text-destructive">{t("settings.clearLocalDataIrreversible")}</p>
          <ul className="list-disc space-y-2 pl-5 text-muted-foreground marker:text-muted-foreground/70">
            <li>{t("settings.clearLocalDataRemoved")}</li>
            <li>{t("settings.clearLocalDataPlatformPreserved")}</li>
            <li>{t("settings.clearLocalDataOtherAccounts")}</li>
            <li>{t("settings.clearLocalDataUseAgain")}</li>
          </ul>
        </div>

        <DialogFooter className="bg-muted/20">
          <Button variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button variant="destructive" disabled={busy} onClick={() => void onConfirm()}>
            {busy ? <Loader2 className="animate-spin" /> : <Trash2 />}
            {busy ? t("settings.clearingLocalData") : t("settings.confirmClearLocalData")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
