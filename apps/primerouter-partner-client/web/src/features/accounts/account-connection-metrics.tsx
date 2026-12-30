import type { PartnerLlmAccountLifecycleView } from "../../api";
import { ACCOUNT_EGRESS_SOURCE } from "../../constants/domain";
import { currentConnectionMetrics } from "../../domain/connection-metrics";
import type { Translate } from "../../domain/llm-provider";
import { formatLocaleDateTime } from "../../i18n/format";

export function AccountConnectionMetrics({ row, t }: { row: PartnerLlmAccountLifecycleView; t: Translate }) {
  const source = row.local?.egressSource ?? row.remote?.configuredEgressSource;
  if (!source || source === ACCOUNT_EGRESS_SOURCE.ATTESTED_WORKER) return <span className="text-xs text-muted-foreground">-</span>;
  const sample = currentConnectionMetrics(row);
  const partner = source === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT || source === ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY;
  const rtt = sample?.partnerConnectionId && sample.partnerGeneration != null ? sample.partnerTunnelRttMillis : null;
  const tls = sample?.upstreamConnectMillis;
  const value = (millis: number | null | undefined) => millis == null ? t("proxies:untested") : `${millis} ms`;
  const measured = tls != null || (partner && rtt != null);
  return <div className="space-y-1 text-xs text-muted-foreground">
    {partner ? <div title={t("accounts:partnerTunnelRttSource")}>{t("accounts:partnerTunnelRtt")}: {value(rtt)}</div> : null}
    <div title={sample?.targetHost && sample.targetPort ? `${t("accounts:upstreamTlsConnectSource")} · ${sample.targetHost}:${sample.targetPort}` : t("accounts:upstreamTlsConnectSource")}>{t("accounts:upstreamTlsConnect")}: {value(tls)}</div>
    {measured && sample ? <div>{formatLocaleDateTime(sample.connectMeasuredAtUnixMillis, { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" })}</div> : null}
  </div>;
}
