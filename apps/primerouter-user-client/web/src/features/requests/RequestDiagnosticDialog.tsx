import { useEffect, useRef, useState } from "react";
import { Check, Copy, ExternalLink, LoaderCircle, RefreshCw, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { getRequestRecord } from "../../shared/api/client";
import { ClientApiError, clientErrorPresentation } from "../../shared/api/errors";
import { BizCodes } from "../../i18n/generated/biz-codes";
import type { ClientRequestRecord } from "../../shared/api/types";
import { CLIENT_REQUEST_STATUS } from "../../shared/constants/domain";
import { useActiveWindow } from "../../shared/lib/use-active-window";
import { Button } from "../../components/ui/button";
import { Badge } from "../../components/ui/badge";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { UsageCopyValue, UsageField } from "./UsageDetailSections";
import { usageNumber, usageTime } from "./usage-display";
import { diagnosticEvidence, diagnosticProtocol, diagnosticProvider, diagnosticTitle, hasDiagnosticError } from "./diagnostic-display";

export function RequestDiagnosticDialog({ initial, onClose, onUsage, providerNames }: {
  providerNames: ReadonlyMap<string, string>;
  initial: ClientRequestRecord; onClose: () => void; onUsage: (id: string) => Promise<void>;
}) {
  const { t, i18n } = useTranslation("diagnostic");
  const locale = i18n.resolvedLanguage ?? "zh";
  const active = useActiveWindow();
  const [record, setRecord] = useState(initial);
  const [loading, setLoading] = useState(false);
  const [linking, setLinking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const epoch = useRef(0);
  async function load() {
    const current = ++epoch.current;
    setLoading(true);
    try {
      const next = await getRequestRecord(initial.requestId);
      if (current === epoch.current) { setRecord(next); setError(null); }
    } catch (cause) { if (current === epoch.current) setError(clientErrorPresentation(cause).title); }
    finally { if (current === epoch.current) setLoading(false); }
  }
  useEffect(() => { void load(); return () => { epoch.current++; }; }, [initial.requestId]);
  useEffect(() => {
    if (!active || record.status !== CLIENT_REQUEST_STATUS.IN_PROGRESS) return;
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [active, record.status]);
  const evidence = diagnosticEvidence(record);
  return <Dialog open onOpenChange={open => !open && onClose()}>
    <DialogContent className="flex max-h-[calc(100dvh-2rem)] max-w-[1000px] flex-col gap-0" closeLabel={t("close")}>
      <header className="shrink-0 border-b px-5 py-4 pr-14">
        <div className="flex flex-wrap items-center gap-2"><DialogTitle>{t("detailTitle")}</DialogTitle><Badge variant={record.status === CLIENT_REQUEST_STATUS.FAILED ? "destructive" : record.status === CLIENT_REQUEST_STATUS.SUCCEEDED ? "success" : "outline"}>{t(`statuses.${record.status}`)}</Badge><Badge variant="outline">{diagnosticProtocol(record.path)}</Badge></div>
        <DialogDescription asChild><div className="mt-2"><UsageCopyValue value={record.requestId} /></div></DialogDescription>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-5" data-diagnostic-detail-body>
        {error ? <div role="alert" className="mb-4 flex items-start gap-2 rounded-md border border-destructive/20 bg-destructive/5 p-3 text-xs text-destructive"><TriangleAlert className="size-4 shrink-0" />{error}</div> : null}
        {hasDiagnosticError(record) ? <section className="mb-5 border-b pb-5">
          <div className="mb-2 text-xs text-muted-foreground">{t("failureReason")}</div>
          <p className="whitespace-pre-wrap break-words text-sm font-medium">{diagnosticTitle(record)}</p>
          <div className="mt-3"><UsageCopyValue value={record.errorCode ?? record.remoteError?.errorCode} /></div>
          {record.publicHttpStatus === 200 || record.publicHttpStatus === 101 ? <p className="mt-3 text-xs text-muted-foreground">{t("committedFailure")}</p> : null}
        </section> : null}
        <section className="mb-5 border-b pb-5">
          <h3 className="mb-4 text-sm font-semibold">{t("requestInfo")}</h3>
          <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-2 lg:grid-cols-3">
            <UsageField label={t("started")}>{usageTime(record.startedAtMs, locale)}</UsageField>
            <UsageField label={t("completed")}>{usageTime(record.completedAtMs, locale)}</UsageField>
            <UsageField label={t("duration")}>{record.durationMs == null ? "-" : `${usageNumber(record.durationMs, locale)} ms`}</UsageField>
            <UsageField label={t("endpoint")}><code className="break-all text-xs">{record.method} {record.path}</code></UsageField>
            {record.path === "/v1/models" || record.path.startsWith("/v1/models/") ? <UsageField label={t("requestPurpose")}>{t("modelDirectoryQuery")}</UsageField> : null}
            <UsageField label={t("model")}>{record.model || "-"}</UsageField>
            <UsageField label={t("protocol")}>{diagnosticProtocol(record.path)}</UsageField>
            <UsageField label={t("provider")}>{diagnosticProvider(record.provider, providerNames)}</UsageField>
            <UsageField label={t("publicHttp")}>{record.publicHttpStatus == null ? "-" : `HTTP ${record.publicHttpStatus}`}</UsageField>
          </dl>
          {record.status === CLIENT_REQUEST_STATUS.IN_PROGRESS ? <p className="mt-4 text-xs text-muted-foreground">{t("unfinishedHint")}</p> : null}
        </section>
        <details className="border-t pt-4" data-diagnostic-technical>
          <summary className="cursor-pointer text-sm font-medium">{t("technicalDetails")}</summary>
          <div className="mt-4">
            <dl className="mb-5"><UsageField label={t("protocolFamily")}>{record.protocol || "-"}</UsageField></dl>
        {hasDiagnosticError(record) ? <section className="mb-5 border-b pb-5">
          <h3 className="mb-3 text-xs font-semibold">{t("errorIdentity")}</h3>
          <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-2 lg:grid-cols-3">
            <UsageField label={t("internalHttp")}>{record.httpStatus == null ? "-" : `HTTP ${record.httpStatus}`}</UsageField>
            <UsageField label={t("businessCode")}>{record.bizCode ?? "-"}</UsageField>
            {record.remoteError ? <>
              <UsageField label={t("remoteCode")}><UsageCopyValue value={record.remoteError.errorCode} /></UsageField>
              <UsageField label={t("remoteHttp")}>HTTP {record.remoteError.httpCode}</UsageField>
              <UsageField label={t("remoteBusinessCode")}>{record.remoteError.bizCode}</UsageField>
              {record.remoteError.protocolCode ? <UsageField label={t("remoteProtocolCode")}>{record.remoteError.protocolCode}</UsageField> : null}
            </> : null}
          </dl>
        </section> : null}
        <section>
          <h3 className="mb-3 text-xs font-semibold">{t("evidence")}</h3>
          {evidence.length ? evidence.map(item => <div key={item.label} className="border-t py-3">
            <h4 className="text-xs font-medium text-muted-foreground">{t(item.label)}</h4>
            <pre className="mt-3 max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-md border bg-muted/20 p-3 font-mono text-xs leading-5">{item.value}</pre>
          </div>) : <p className="text-sm text-muted-foreground">{t("noEvidence")}</p>}
        </section>
          </div>
        </details>
      </div>
      <footer className="flex shrink-0 flex-wrap items-center gap-2 border-t px-5 py-3">
        <Button size="sm" variant="outline" onClick={() => {
          void navigator.clipboard.writeText(JSON.stringify(record, null, 2)).then(() => setCopied(true)).catch(() => setError(t("copyFailed")));
        }}>{copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}{t(copied ? "copied" : "copyDiagnostic")}</Button>
        <Button size="sm" variant="outline" disabled={linking} onClick={() => {
          setLinking(true); setError(null);
          void onUsage(record.requestId).then(onClose).catch(cause => setError(cause instanceof ClientApiError && cause.bizCode === BizCodes.USER_CLIENT_USAGE_RECORD_NOT_FOUND ? t("noUsageRecord") : clientErrorPresentation(cause).title)).finally(() => setLinking(false));
        }}>{linking ? <LoaderCircle className="size-3.5 animate-spin" /> : <ExternalLink className="size-3.5" />}{t("viewUsage")}</Button>
        <Button className="ml-auto" size="icon" variant="ghost" disabled={loading} title={t("refresh")} aria-label={t("refresh")} onClick={() => void load()}><RefreshCw className={`size-4 ${loading ? "animate-spin" : ""}`} /></Button>
      </footer>
    </DialogContent>
  </Dialog>;
}
