import { Activity, AlertTriangle, CheckCircle2, MapPinOff, RefreshCw, ShieldCheck, X, XCircle } from "lucide-react";
import type { PartnerProxyQualityItem, PartnerProxyQualityReport, PartnerProxyView } from "../../api";
import {
  PARTNER_PROXY_QUALITY_STATUS,
  PROXY_QUALITY_CHECK_STATUS,
  PROXY_QUALITY_TARGET,
} from "../../constants/domain";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui/table";
import type { Translate } from "../../domain/llm-provider";
import { formatLocaleDateTime } from "../../i18n/format";

type Props = {
  proxy: PartnerProxyView | null;
  report: PartnerProxyQualityReport | null;
  loading: boolean;
  t: Translate;
  onCheck: () => void;
  onClose: () => void;
};

export function ProxyQualityDialog({ proxy, report, loading, t, onCheck, onClose }: Props) {
  if (!proxy) return null;
  return <Dialog open onOpenChange={(open) => { if (!open && !loading) onClose(); }}>
    <DialogContent className="max-w-4xl p-0" showCloseButton={false}>
      <div className="flex items-start justify-between gap-4 border-b px-6 py-5">
        <div className="min-w-0"><DialogTitle>{t("proxies:qualityTitle", { name: proxy.displayName })}</DialogTitle><DialogDescription className="mt-1">{t("proxies:qualityDescription")}</DialogDescription></div>
        <div className="flex shrink-0 items-center gap-2"><Button size="sm" variant="outline" onClick={onCheck} disabled={loading}>{loading ? <Activity className="animate-spin" /> : <RefreshCw />}{report ? t("proxies:qualityRecheck") : t("proxies:qualityCheckNow")}</Button><Button size="icon" variant="ghost" onClick={onClose} disabled={loading} aria-label={t("common:close")}><X /></Button></div>
      </div>
      <div className="max-h-[68vh] overflow-auto px-6 py-5">
        {loading ? <div className="grid place-items-center py-16 text-sm text-muted-foreground"><Activity className="mb-3 size-7 animate-pulse" />{t("proxies:qualityRunning")}</div> : report ? <>
          <div className="mb-4 flex flex-wrap items-center gap-3 rounded-md border bg-muted/15 px-4 py-3">
            <QualityBadge status={report.status} t={t} />
            <span className="text-sm text-muted-foreground">{t("proxies:qualityCheckedAt", { time: formatTime(report.checkedAtUnix) })}</span>
            <span className="ml-auto font-mono text-xs">{report.observedExitIp ?? "-"}</span>
          </div>
          <Table><TableHeader><TableRow><TableHead>{t("proxies:qualityTarget")}</TableHead><TableHead>{t("proxies:qualityResult")}</TableHead><TableHead>{t("proxies:qualityHttpStatus")}</TableHead><TableHead>{t("proxies:qualityLatency")}</TableHead><TableHead>{t("proxies:qualityMessage")}</TableHead></TableRow></TableHeader><TableBody>{report.items.map((item) => <TableRow key={item.target}><TableCell className="font-medium">{targetName(item.target, t)}</TableCell><TableCell><ItemStatus item={item} t={t} /></TableCell><TableCell className="font-mono text-xs">{item.httpStatus ?? "-"}</TableCell><TableCell>{item.latencyMs === null ? "-" : `${item.latencyMs} ms`}</TableCell><TableCell className="max-w-80 text-sm text-muted-foreground">{qualityMessage(item, t)}</TableCell></TableRow>)}</TableBody></Table>
        </> : <div className="grid place-items-center py-16 text-center"><ShieldCheck className="mb-3 size-8 text-muted-foreground"/><div className="text-sm font-medium">{t("proxies:qualityNotCheckedTitle")}</div><p className="mt-1 max-w-md text-sm text-muted-foreground">{t("proxies:qualityNotCheckedDescription")}</p></div>}
      </div>
    </DialogContent>
  </Dialog>;
}

function QualityBadge({ status, t }: { status: PartnerProxyQualityReport["status"]; t: Translate }) {
  const tone = status === PARTNER_PROXY_QUALITY_STATUS.HEALTHY
    ? "success"
    : status === PARTNER_PROXY_QUALITY_STATUS.WARNING
      ? "warning"
      : "danger";
  return <Badge tone={tone}>{t(`proxies:qualityStatus.${status}`)}</Badge>;
}

function ItemStatus({ item, t }: { item: PartnerProxyQualityItem; t: Translate }) {
  const icon = item.status === PROXY_QUALITY_CHECK_STATUS.PASSED
    ? <CheckCircle2 className="size-4" />
    : item.status === PROXY_QUALITY_CHECK_STATUS.WARNING
      ? <AlertTriangle className="size-4" />
      : item.status === PROXY_QUALITY_CHECK_STATUS.CHALLENGE
        ? <MapPinOff className="size-4" />
        : <XCircle className="size-4" />;
  const className = item.status === PROXY_QUALITY_CHECK_STATUS.PASSED
    ? "text-emerald-700 dark:text-emerald-400"
    : item.status === PROXY_QUALITY_CHECK_STATUS.WARNING
      ? "text-amber-700 dark:text-amber-400"
      : "text-destructive";
  return <div className={`flex items-center gap-1.5 text-sm font-medium ${className}`}>{icon}{t(`proxies:qualityItemStatus.${item.status}`)}</div>;
}

function targetName(target: string, t: Translate) {
  return target === PROXY_QUALITY_TARGET.BASE_CONNECTIVITY
    ? t("proxies:qualityTargetBase")
    : target === PROXY_QUALITY_TARGET.OPENAI
      ? "OpenAI"
      : target === PROXY_QUALITY_TARGET.ANTHROPIC
        ? "Anthropic"
        : target;
}

function qualityMessage(item: PartnerProxyQualityItem, t: Translate) {
  if (item.target === PROXY_QUALITY_TARGET.BASE_CONNECTIVITY) {
    return t(item.status === PROXY_QUALITY_CHECK_STATUS.PASSED ? "proxies:qualityMessageBasePassed" : "proxies:qualityMessageBaseFailed");
  }
  if (item.status === PROXY_QUALITY_CHECK_STATUS.CHALLENGE) return t("proxies:qualityMessageChallenge");
  if (item.httpStatus !== null) {
    if (item.status === PROXY_QUALITY_CHECK_STATUS.PASSED) {
      if (item.httpStatus === 401) return t("proxies:qualityMessageAuthenticationExpected", { status: item.httpStatus });
      if (item.httpStatus === 405) return t("proxies:qualityMessageMethodExpected", { status: item.httpStatus });
      return t("proxies:qualityMessageHttpPassed", { status: item.httpStatus });
    }
    if (item.status === PROXY_QUALITY_CHECK_STATUS.WARNING) return t("proxies:qualityMessageHttpRestricted", { status: item.httpStatus });
    return t("proxies:qualityMessageHttpFailed", { status: item.httpStatus });
  }
  return t("proxies:qualityMessageRequestFailed");
}

function formatTime(value: number) {
  return formatLocaleDateTime(value * 1_000, { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });
}
