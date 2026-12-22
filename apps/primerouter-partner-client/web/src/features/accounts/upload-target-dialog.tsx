import { useState } from "react";
import { UploadCloud } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogFooter } from "../../components/ui/dialog";
import type { Translate } from "../../domain/llm-provider";
import { UploadWorkerSelect } from "./upload-worker-select";

export function UploadTargetDialog({ busy, initialTarget, t, onClose, onUpload }: {
  busy: boolean; initialTarget: string | null; t: Translate; onClose: () => void; onUpload: (target: string | null) => void;
}) {
  const [target, setTarget] = useState<string | null>(initialTarget);
  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose(); }}>
    <DialogContent className="flex w-[calc(100%-2rem)] max-w-md flex-col" closeLabel={t("common:close")} showCloseButton={!busy}>
      <DialogHeader className="border-b border-border/70 px-6 py-5 pr-16">
        <DialogTitle>{t("upload:uploadTargetTitle")}</DialogTitle>
      </DialogHeader>
      <div className="min-h-0 overflow-y-auto px-6 py-6"><UploadWorkerSelect value={target} onChange={setTarget} disabled={busy} t={t} /></div>
      <DialogFooter className="border-t border-border/70 bg-muted/20 px-6 py-4"><Button variant="outline" onClick={onClose} disabled={busy}>{t("common:cancel")}</Button>
        <Button onClick={() => onUpload(target)} disabled={busy || !target}><UploadCloud className="size-4" />{t("common:upload")}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
