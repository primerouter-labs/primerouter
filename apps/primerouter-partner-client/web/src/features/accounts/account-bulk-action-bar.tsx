import { Activity, Download, Pause, Play, SlidersHorizontal, Trash2, UploadCloud } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import type { Translate } from "../../domain/llm-provider";

export type AccountBulkCounts = {
  total: number;
  exportable: number;
  uploadable: number;
  routingEditable: number;
  privateSpaceConfigurable: number;
  egressConfigurable: number;
  recheckable: number;
  deletable: number;
};

type AccountBulkActionBarProps = {
  enterpriseMode?: boolean;
  counts: AccountBulkCounts;
  busy: boolean;
  authenticated: boolean;
  t: Translate;
  onUpload: () => void;
  onExport: () => void;
  onEnableRouting: () => void;
  onDisableRouting: () => void;
  onRecheck: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onClearSelection: () => void;
};

export function AccountBulkActionBar({
  enterpriseMode = false,
  counts,
  busy,
  authenticated,
  t,
  onUpload,
  onExport,
  onEnableRouting,
  onDisableRouting,
  onRecheck,
  onEdit,
  onDelete,
  onClearSelection
}: AccountBulkActionBarProps) {
  if (!counts.total) {
    return null;
  }

  return (
    <div className="flex min-h-11 flex-wrap items-center gap-2 border-b bg-primary/5 px-3 py-2">
      <Badge tone="neutral">{t("accounts:selectedCount", { count: counts.total })}</Badge>
      <div className="h-5 w-px bg-border" />
      {!enterpriseMode ? <>
      <Button size="sm" variant="outline" onClick={onExport} disabled={busy || !counts.exportable}
        title={t("accounts:exportDescription")}>
        <Download className="size-4" />
        {t("accounts:exportSelected", { count: counts.exportable })}
      </Button>
      <Button
        size="sm"
        variant="outline"
        onClick={onUpload}
        disabled={busy || !authenticated || !counts.uploadable}
      >
        <UploadCloud className="size-4" />
        {t("accounts:bulkUploadCount", { count: counts.uploadable })}
      </Button>
      </> : null}
      <Button size="sm" variant="outline" onClick={onEnableRouting} disabled={busy || !authenticated || !counts.routingEditable}>
        <Play className="size-4" />
        {t("accounts:bulkEnableRouting")}
      </Button>
      <Button size="sm" variant="outline" onClick={onDisableRouting} disabled={busy || !authenticated || !counts.routingEditable}>
        <Pause className="size-4" />
        {t("accounts:bulkDisableRouting")}
      </Button>
      <Button size="sm" variant="outline" onClick={onRecheck} disabled={busy || !authenticated || !counts.recheckable}>
        <Activity className="size-4" />
        {t("accounts:bulkRecheck")}
      </Button>
      {!enterpriseMode ? (
      <Button
        size="sm"
        variant="outline"
        onClick={onEdit}
        disabled={busy || !authenticated || !(counts.routingEditable || counts.privateSpaceConfigurable || counts.egressConfigurable)}
      >
        <SlidersHorizontal className="size-4" />
        {t("accounts:bulkEdit")}
      </Button>
      ) : null}
      <Button
        size="sm"
        variant="destructive"
        onClick={onDelete}
        disabled={busy || !counts.deletable}
      >
        <Trash2 className="size-4" />
        {t("accounts:bulkDelete")}
      </Button>
      <Button
        className="ml-auto"
        size="sm"
        variant="ghost"
        onClick={onClearSelection}
        disabled={busy}
      >
        {t("accounts:clearSelection")}
      </Button>
    </div>
  );
}
