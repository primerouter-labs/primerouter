import { useState } from "react";
import { useRoutingHold } from "./use-routing-hold";
import { DoorOpen, Loader2 } from "lucide-react";
import type { PartnerLlmAccountLifecycleView, PartnerPrivateSpaceView } from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "../../components/ui/dialog";
import { Label } from "../../components/ui/label";
import { PRIVATE_SPACE_STATUS } from "../../constants/domain";
import type { Translate } from "../../domain/llm-provider";

type AccountPrivateSpacesDialogProps = {
  row: PartnerLlmAccountLifecycleView | null;
  privateSpaces: PartnerPrivateSpaceView[];
  busy: boolean;
  t: Translate;
  onClose: () => void;
  onSave: (privateSpaceIds: string[]) => void;
};

export function AccountPrivateSpacesDialog({
  row,
  privateSpaces,
  busy,
  t,
  onClose,
  onSave
}: AccountPrivateSpacesDialogProps) {
  if (!row?.remote) {
    return null;
  }
  return (
    <AccountPrivateSpacesDialogContent
      key={row.remote.credentialRegistrationId}
      row={row}
      privateSpaces={privateSpaces}
      busy={busy}
      t={t}
      onClose={onClose}
      onSave={onSave}
    />
  );
}

function AccountPrivateSpacesDialogContent({
  row,
  privateSpaces,
  busy,
  t,
  onClose,
  onSave
}: AccountPrivateSpacesDialogProps & { row: PartnerLlmAccountLifecycleView }) {
  const remote = row.remote!;
  const routingHeld = useRoutingHold(remote);
  const [selectedIds, setSelectedIds] = useState(() => new Set(remote.privateSpaceIds));
  const displayedPrivateSpaces = privateSpaces.filter(
    (space) => space.status === PRIVATE_SPACE_STATUS.ACTIVE || selectedIds.has(space.id)
  );

  function toggle(privateSpaceId: string, checked: boolean) {
    setSelectedIds((current) => {
      const next = new Set(current);
      if (checked) {
        next.add(privateSpaceId);
      } else {
        next.delete(privateSpaceId);
      }
      return next;
    });
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        className="max-w-xl"
        closeLabel={t("common:close")}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <DialogHeader className="border-b border-border/70 px-6 py-5 pr-14">
          <DialogTitle>{t("accounts:configurePrivateSpaces")}</DialogTitle>
          <DialogDescription>{t("accounts:privateSpacesDescription")}</DialogDescription>
          {routingHeld ? <p className="text-xs text-muted-foreground">{t("accounts:routingDisableAllowedAt", { time: new Date(remote.routingDisableAllowedAt!).toLocaleString() })}</p> : null}
        </DialogHeader>

        <div className="min-h-0 overflow-y-auto px-6 py-5">
          {displayedPrivateSpaces.length ? (
            <div className="divide-y overflow-hidden rounded-md border border-border/70">
              {displayedPrivateSpaces.map((space) => {
                const checkboxId = `private-space-${space.id}`;
                const active = space.status === PRIVATE_SPACE_STATUS.ACTIVE;
                return (
                  <div key={space.id} className="flex items-center gap-3 px-4 py-3 hover:bg-muted/30">
                    <Checkbox
                      id={checkboxId}
                      checked={selectedIds.has(space.id)}
                      disabled={busy || (routingHeld && remote.privateSpaceIds.includes(space.id))}
                      onCheckedChange={(checked) => toggle(space.id, checked === true)}
                    />
                    <Label htmlFor={checkboxId} className="min-w-0 flex-1 cursor-pointer">
                      <span className="flex min-w-0 items-center gap-2">
                        <span className="truncate text-sm font-medium text-foreground">{space.name}</span>
                        {!active ? <Badge tone="neutral">{t("common:disabled")}</Badge> : null}
                      </span>
                      <span className="mt-0.5 block truncate font-mono text-xs font-normal text-muted-foreground">
                        {space.code}
                      </span>
                    </Label>
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="flex min-h-36 flex-col items-center justify-center rounded-md border border-dashed border-border px-6 text-center">
              <DoorOpen className="mb-3 size-5 text-muted-foreground" />
              <div className="text-sm text-muted-foreground">{t("accounts:noOwnedPrivateSpaces")}</div>
            </div>
          )}
        </div>

        <DialogFooter className="border-t border-border/70 bg-muted/20 px-6 py-4">
          <DialogClose asChild>
            <Button variant="outline" disabled={busy}>{t("common:cancel")}</Button>
          </DialogClose>
          <Button onClick={() => onSave(Array.from(selectedIds))} disabled={busy}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : null}
            {t("common:save")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
