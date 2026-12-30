import { CheckCircle2, CircleAlert, CopyCheck, FileWarning, RefreshCw, X } from "lucide-react";
import type { PartnerProxyBatchImportResult, PartnerProxyBatchImportStatus } from "../../api";
import { PROXY_IMPORT_ITEM_STATUS } from "../../constants/domain";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import type { Translate } from "../../domain/llm-provider";

type Props = {
  result: PartnerProxyBatchImportResult | null;
  t: Translate;
  onClose: () => void;
};

const STATUS_ICONS = {
  [PROXY_IMPORT_ITEM_STATUS.ADDED]: CheckCircle2,
  [PROXY_IMPORT_ITEM_STATUS.UPDATED]: RefreshCw,
  [PROXY_IMPORT_ITEM_STATUS.DUPLICATE]: CopyCheck,
  [PROXY_IMPORT_ITEM_STATUS.INVALID]: FileWarning,
  [PROXY_IMPORT_ITEM_STATUS.FAILED]: CircleAlert,
} satisfies Record<PartnerProxyBatchImportStatus, typeof CheckCircle2>;

export function ProxyImportResultDialog({ result, t, onClose }: Props) {
  if (!result) return null;
  return <Dialog open onOpenChange={(next) => { if (!next) onClose(); }}>
    <DialogContent className="max-w-4xl p-0" showCloseButton={false}>
      <div className="flex items-start justify-between gap-4 border-b px-6 py-5">
        <div>
          <DialogTitle>{t("proxies:importResultTitle")}</DialogTitle>
          <DialogDescription className="mt-1">{t("proxies:importResultDescription")}</DialogDescription>
        </div>
        <Button size="icon" variant="ghost" onClick={onClose} aria-label={t("common:close")}><X /></Button>
      </div>
      <div className="grid grid-cols-2 gap-2 px-6 pt-5 sm:grid-cols-5">
        <Summary label={t("proxies:importStatus.added")} value={result.added} />
        <Summary label={t("proxies:importStatus.updated")} value={result.updated} />
        <Summary label={t("proxies:importStatus.duplicate")} value={result.duplicate} />
        <Summary label={t("proxies:importStatus.invalid")} value={result.invalid} />
        <Summary label={t("proxies:importStatus.failed")} value={result.failed} />
      </div>
      <div className="max-h-[55vh] overflow-auto px-6 py-5">
        <Table>
          <TableHeader><TableRow><TableHead>{t("proxies:importLine")}</TableHead><TableHead>{t("proxies:importProxy")}</TableHead><TableHead>{t("proxies:importStatusLabel")}</TableHead><TableHead>{t("proxies:importReason")}</TableHead></TableRow></TableHeader>
          <TableBody>{result.items.map((item) => {
            const Icon = STATUS_ICONS[item.status];
            const tone = item.status === PROXY_IMPORT_ITEM_STATUS.ADDED
              ? "success"
              : item.status === PROXY_IMPORT_ITEM_STATUS.UPDATED
                ? "neutral"
                : item.status === PROXY_IMPORT_ITEM_STATUS.DUPLICATE
                  ? "warning"
                  : "danger";
            return <TableRow key={`${item.line}-${item.display}`}>
              <TableCell className="text-muted-foreground">{item.line}</TableCell>
              <TableCell className="max-w-72 break-all font-mono text-xs">{item.display}</TableCell>
              <TableCell><Badge tone={tone}><Icon className="size-3" />{t(`proxies:importStatus.${item.status}`)}</Badge></TableCell>
              <TableCell className="max-w-80 break-words text-xs text-muted-foreground">{item.reason ?? "-"}</TableCell>
            </TableRow>;
          })}</TableBody>
        </Table>
      </div>
      <div className="flex justify-end border-t bg-muted/20 px-6 py-4"><Button onClick={onClose}>{t("common:close")}</Button></div>
    </DialogContent>
  </Dialog>;
}

function Summary({ label, value }: { label: string; value: number }) {
  return <div className="rounded-md border bg-muted/10 px-3 py-2"><div className="text-lg font-semibold tabular-nums">{value}</div><div className="text-xs text-muted-foreground">{label}</div></div>;
}
