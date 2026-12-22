import { Network, X } from "lucide-react";
import type { PartnerProxyAccountView, PartnerProxyView } from "../../api";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import type { Translate } from "../../domain/llm-provider";

export function ProxyAccountsDialog({ proxy, accounts, loading, t, onClose }: { proxy: PartnerProxyView | null; accounts: PartnerProxyAccountView[]; loading: boolean; t: Translate; onClose: () => void }) {
  if (!proxy) return null;
  return <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}>
    <DialogContent className="max-w-3xl p-0" showCloseButton={false}>
      <div className="flex items-start justify-between border-b px-6 py-5">
        <div><DialogTitle>{t("proxies:boundAccountTitle", { name: proxy.displayName })}</DialogTitle><DialogDescription className="mt-1">{t("proxies:boundAccountDescription")}</DialogDescription></div>
        <Button size="icon" variant="ghost" onClick={onClose} aria-label={t("common:close")}><X /></Button>
      </div>
      <div className="max-h-[60vh] overflow-auto px-6 py-4">
        {loading ? <div className="py-10 text-center text-sm text-muted-foreground">{t("common:loading")}</div> : accounts.length ? <Table><TableHeader><TableRow><TableHead>{t("proxies:accountName")}</TableHead><TableHead>{t("proxies:provider")}</TableHead><TableHead>{t("proxies:channel")}</TableHead></TableRow></TableHeader><TableBody>{accounts.map((account) => <TableRow key={account.accountKey}><TableCell><div className="font-medium">{account.displayName}</div><div className="text-xs text-muted-foreground">{account.email ?? account.accountKey}</div></TableCell><TableCell>{account.llmProviderCode}</TableCell><TableCell>{account.channelCode ?? "-"}</TableCell></TableRow>)}</TableBody></Table> : <div className="grid place-items-center py-12 text-center"><Network className="mb-3 size-7 text-muted-foreground"/><p className="text-sm text-muted-foreground">{t("proxies:noBoundAccounts")}</p></div>}
      </div>
    </DialogContent>
  </Dialog>;
}
