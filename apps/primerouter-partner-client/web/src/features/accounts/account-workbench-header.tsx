import { ChevronDown, Download, FileJson, UserPlus } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger
} from "../../components/ui/dropdown-menu";
import type { Translate } from "../../domain/llm-provider";
import type { LlmProviderChannelTreeView, PartnerLlmAccountLifecycleView } from "../../api";
import { LocalLoginDialog } from "./local-login-dialog";

type AccountWorkbenchHeaderProps = {
  enterpriseMode?: boolean;
  localLoginOpen?: boolean;
  onLocalLoginOpenChange?: (open: boolean) => void;
  accounts: PartnerLlmAccountLifecycleView[] | null;
  providerChannels: LlmProviderChannelTreeView[];
  authenticated: boolean;
  busy: boolean;
  t: Translate;
  onImportFile: () => void;
  onExport: () => void;
  onAddAccount: () => void;
  onAddAntigravity?: () => void;
  onLocalLoginChanged: () => Promise<void>;
};

export function AccountWorkbenchHeader({
  enterpriseMode = false,
  localLoginOpen,
  onLocalLoginOpenChange,
  accounts,
  providerChannels,
  authenticated,
  busy,
  t,
  onImportFile,
  onExport,
  onAddAccount,
  onAddAntigravity,
  onLocalLoginChanged
}: AccountWorkbenchHeaderProps) {
  return (
    <div className="flex flex-col gap-3 border-b border-border/70 bg-card px-4 py-4 lg:flex-row lg:items-center">
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <h2 className="truncate text-lg font-semibold text-card-foreground">{t("accounts:workbenchTitle")}</h2>
          <Badge tone={authenticated ? "success" : "warning"}>
            {authenticated ? t("status:partnerReady") : t("status:apiKeyMissing")}
          </Badge>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2 lg:justify-end">
        {!enterpriseMode ? <>
        <Button size="sm" variant="outline" onClick={onExport}
          disabled={busy || !accounts?.some((row) => row.local)} title={t("accounts:exportDescription")}>
          <Download className="size-4" />
          {t("accounts:exportAll")}
        </Button>
        <LocalLoginDialog
          allowed={authenticated}
          accounts={accounts}
          providerChannels={providerChannels}
          open={localLoginOpen}
          onOpenChange={onLocalLoginOpenChange}
          t={t}
          onChanged={onLocalLoginChanged}
          onAddAntigravity={onAddAntigravity}
        />
        </> : null}
        {enterpriseMode ? <Button size="sm" onClick={onAddAccount}><UserPlus className="size-4" />{t("accounts:addAccount")}</Button> : (
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <Button size="sm">
              <UserPlus className="size-4" />
              {t("accounts:addAccount")}
              <ChevronDown className="size-3.5 opacity-75" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-48">
            <DropdownMenuItem onSelect={onAddAccount}>
              <UserPlus />
              {t("accounts:singleAccount")}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={onImportFile}>
              <FileJson />
              {t("upload:fileImport")}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        )}
      </div>
    </div>
  );
}
