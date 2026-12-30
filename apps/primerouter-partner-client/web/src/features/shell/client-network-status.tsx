import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { AlertTriangle, Circle, RefreshCcw } from "lucide-react";
import { getClientNetworkHealth, type ClientNetworkHealth, type PartnerInstanceAccess, type PartnerProxyQualityItem } from "../../api";
import {
  EGRESS_WARNING_COUNTRY_CODE,
  PARTNER_INSTANCE_ACCESS,
  PROXY_QUALITY_CHECK_STATUS,
  PROXY_QUALITY_TARGET,
} from "../../constants/domain";
import { Button } from "../../components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "../../components/ui/tooltip";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import type { Translate } from "../../domain/llm-provider";
import { cn } from "../../lib/utils";

export function ClientNetworkStatus({
  t,
  instanceAccess
}: {
  t: Translate;
  instanceAccess?: PartnerInstanceAccess | null;
}) {
  const [data, setData] = useState<ClientNetworkHealth | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now());
  const pending = useRef(false);
  const generation = useRef(0);
  const load = useCallback(async (force = false) => {
    if (pending.current) return;
    pending.current = true;
    const id = ++generation.current;
    setLoading(true);
    try {
      const result = await getClientNetworkHealth(force);
      if (id === generation.current) { setData(result); setError(null); setNow(Date.now()); }
    } catch (cause) {
      if (id === generation.current) setError(displayApiErrorMessage(cause));
    } finally {
      if (id === generation.current) { setLoading(false); pending.current = false; }
    }
  }, [t]);
  useEffect(() => {
    void load();
    const refresh = setInterval(() => void load(), 10_000);
    const age = setInterval(() => setNow(Date.now()), 15_000);
    return () => { clearInterval(refresh); clearInterval(age); generation.current++; pending.current = false; };
  }, [load]);
  useEffect(() => {
    if (instanceAccess) {
      void load(false);
    }
  }, [instanceAccess, load]);
  const stale = Boolean(data && (error || now - data.checkedAtUnixMillis > 240_000));
  const openai = data?.targets.find(item => item.target === PROXY_QUALITY_TARGET.OPENAI);
  const anthropic = data?.targets.find(item => item.target === PROXY_QUALITY_TARGET.ANTHROPIC);
  const mainlandChinaExit = !stale && data?.egress?.countryCode === EGRESS_WARNING_COUNTRY_CODE.CN;
  const effectiveControlStatus = instanceAccess ?? data?.controlStreamStatus ?? null;
  const controlUnavailable = effectiveControlStatus === PARTNER_INSTANCE_ACCESS.UNAVAILABLE;
  const unavailable = t(loading ? "common:networkChecking" : "common:networkUnknown");
  const checked = data ? new Date(data.checkedAtUnixMillis).toLocaleString() : unavailable;
  const provider = (name: string, probe: PartnerProxyQualityItem | undefined) => {
    const state = probe?.status;
    const label = stale ? t("common:networkStale") : state ? t(`proxies:qualityItemStatus.${state}`) : unavailable;
    return <NetworkTip key={name} label={<><Circle className={cn("size-2 fill-current", !state || stale ? "text-muted-foreground"
      : state === PROXY_QUALITY_CHECK_STATUS.PASSED ? "text-emerald-600" : state === PROXY_QUALITY_CHECK_STATUS.FAILED ? "text-destructive" : "text-amber-600")} />{name}: {label}</>}>
      {probe ? <div className="mt-2">
        <p className="font-medium">{name}: {t(`proxies:qualityItemStatus.${probe.status}`)}</p>
      </div> : null}
      {data?.targetsError ? <p className="text-destructive">{data.targetsError}</p> : null}
      <p className="mt-2 text-muted-foreground">{t("common:networkCheckedAt", { time: checked })}</p>
      {error ? <p className="mt-1 text-destructive">{error}</p> : null}
    </NetworkTip>;
  };
  return <TooltipProvider delayDuration={150}>
    <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1 border-t border-border/50 px-3 py-1.5 text-xs text-muted-foreground sm:px-4">
      <NetworkTip label={<span className="max-w-64 truncate">{t("common:networkLocal")}: {stale ? t("common:networkStale") : data?.egress ? `${data.egress.countryCode} · ${data.egress.ip}` : data?.egressError ? t("common:networkFailed") : unavailable}</span>}>
        {data?.egress ? <><p className="font-mono break-all">{data.egress.ip}</p><p>{data.egress.countryCode} · {data.egress.region}</p><p>{data.egress.timezone}</p></> : null}
        {data?.egressError ? <p className="break-words text-destructive">{data.egressError}</p> : null}
        <p className="mt-1">{t("common:networkCheckedAt", { time: checked })}</p>
      </NetworkTip>
      {controlUnavailable && (
        <NetworkTip label={
          <span className="inline-flex items-center gap-1.5 font-medium text-amber-700 dark:text-amber-400">
            <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
            {t("common:controlStreamUnavailable")}
          </span>
        }>
          <p>{t("common:controlStreamUnavailableHelp")}</p>
          {data?.controlStreamError ? <p className="mt-1 break-words font-mono text-destructive">{data.controlStreamError}</p> : null}
        </NetworkTip>
      )}
      {mainlandChinaExit && (
        <NetworkTip label={
          <span className="inline-flex items-center gap-1.5 font-medium text-amber-700 dark:text-amber-400">
            <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
            {t("common:networkMainlandChinaExit")}
          </span>
        }>
          <p>{t("common:networkMainlandChinaExitHelp")}</p>
        </NetworkTip>
      )}
      {provider("OpenAI", openai)}
      {provider("Claude", anthropic)}
      <Button type="button" variant="ghost" size="icon" className="size-6 shrink-0" disabled={loading}
        onClick={() => void load(true)} aria-label={t("common:networkRecheck")} title={t("common:networkRecheck")}>
        <RefreshCcw className={cn("size-3.5", loading && "animate-spin")} />
      </Button>
    </div>
  </TooltipProvider>;
}

function NetworkTip({ label, children }: { label: ReactNode; children: ReactNode }) {
  return <Tooltip><TooltipTrigger asChild><span tabIndex={0} className="inline-flex min-w-0 items-center gap-1.5 rounded-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">{label}</span></TooltipTrigger>
    <TooltipContent side="bottom" className="max-w-80 break-words text-xs leading-5">{children}</TooltipContent></Tooltip>;
}
