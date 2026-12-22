import { Check, Copy, X } from "lucide-react";
import type { PartnerProxyUrlView, PartnerProxyView } from "../../api";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import type { Translate } from "../../domain/llm-provider";

type Props = { proxy: PartnerProxyView | null; urls: PartnerProxyUrlView | null; copied: string | null; t: Translate; onCopy: (key: string, value: string) => void; onClose: () => void };

export function ProxyCopyDialog({ proxy, urls, copied, t, onCopy, onClose }: Props) {
  if (!proxy) return null;
  const rows = urls ? [
    ["canonical", t("proxies:copyCanonical"), urls.canonical],
    ["hostPortAuth", t("proxies:copyHostPortAuth"), urls.hostPortAuth],
    ["hostPort", t("proxies:copyHostPort"), urls.hostPort]
  ] as const : [];
  return <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}>
    <DialogContent className="max-w-2xl p-0" showCloseButton={false}>
      <div className="flex items-start justify-between gap-4 border-b px-6 py-5"><div><DialogTitle>{t("proxies:copyTitle", { name: proxy.displayName })}</DialogTitle><DialogDescription className="mt-1">{t("proxies:copyDescription")}</DialogDescription></div><Button size="icon" variant="ghost" onClick={onClose} aria-label={t("common:close")}><X /></Button></div>
      <div className="space-y-2 px-6 py-5">{rows.length ? rows.map(([key, label, value]) => <button key={key} type="button" className="grid w-full grid-cols-[130px_minmax(0,1fr)_24px] items-center gap-3 rounded-md border px-3 py-3 text-left hover:bg-muted/30" onClick={() => onCopy(key, value)}><span className="text-xs font-medium text-muted-foreground">{label}</span><code className="min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-xs" title={value}>{value}</code>{copied === key ? <Check className="size-4 text-emerald-600" /> : <Copy className="size-4 text-muted-foreground" />}</button>) : <div className="py-8 text-center text-sm text-muted-foreground">{t("common:loading")}</div>}</div>
    </DialogContent>
  </Dialog>;
}
