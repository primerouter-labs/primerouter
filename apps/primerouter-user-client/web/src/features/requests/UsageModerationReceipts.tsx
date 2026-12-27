import { useTranslation } from "react-i18next";
import type { ModerationReceipt } from "../../shared/api/types";
import { MODERATION_VERIFICATION_STATUS } from "../../shared/constants/domain";
import { Badge } from "../../components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import { UsageProof, UsageSection } from "./UsageDetailSections";

export function UsageModerationReceipts({ receipts }: { receipts: ModerationReceipt[] }) {
  const { t } = useTranslation("usage");
  return <UsageSection title={t("moderationReceipts.title")}>
    {!receipts.length ? <p className="text-sm text-muted-foreground">{t("moderationReceipts.empty")}</p> : receipts.map((receipt) => {
      let calls: { model?: string; upstream?: { url?: string; sentModel?: string; allowedDomains?: string[] } }[] = [];
      let parsed = false;
      try { calls = JSON.parse(JSON.parse(receipt.payloadJson).actualCallsJson); parsed = Array.isArray(calls); } catch { /* 无法解析时保留原始凭证，不能显示已验证。 */ }
      const valid = receipt.localSignatureVerified === true && parsed;
      const keyUnconfirmed = receipt.localVerificationStatus === MODERATION_VERIFICATION_STATUS.KEY_UNCONFIRMED && parsed;
      return <div key={receipt.executionId} className="mb-3 min-w-0 space-y-3 rounded-md border p-4">
        <div className="flex flex-wrap items-center gap-2"><Badge variant={valid ? "success" : keyUnconfirmed ? "secondary" : "destructive"}>{t(valid ? "moderationReceipts.localVerified" : keyUnconfirmed ? "moderationReceipts.keyUnconfirmed" : "moderationReceipts.invalid")}</Badge><code className="break-all text-xs text-muted-foreground">{receipt.executionId}</code></div>
        {parsed && calls.length ? <div className="overflow-x-auto"><Table className="min-w-[36rem] text-xs"><TableHeader><TableRow><TableHead>{t("moderation.reviewModel")}</TableHead><TableHead>{t("sentModel")}</TableHead><TableHead>{t("outboundUrl")}</TableHead></TableRow></TableHeader><TableBody>{calls.map((call, index) => <TableRow key={index}><TableCell>{call.model || "-"}</TableCell><TableCell>{call.upstream?.sentModel || "-"}</TableCell><TableCell className="break-all font-mono"><div>{call.upstream?.url || "-"}</div>{call.upstream?.allowedDomains?.length ? <div className="mt-1 flex flex-wrap gap-1">{call.upstream.allowedDomains.map((domain) => <Badge key={domain} variant="outline" className="font-mono text-[10px] font-normal">{domain}</Badge>)}</div> : null}</TableCell></TableRow>)}</TableBody></Table></div> : null}
        <UsageProof title={t("signedReceipt")} value={receipt.signedReceiptJson} />
      </div>;
    })}
  </UsageSection>;
}
