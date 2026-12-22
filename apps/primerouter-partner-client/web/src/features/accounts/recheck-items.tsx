import { CheckCircle2, Circle, TriangleAlert, LoaderCircle } from "lucide-react";
import { cn } from "../../lib/utils";
import { displayErrorIdentity } from "../../domain/partner-web-errors";
import type { Translate } from "../../domain/llm-provider";
import type { ProbeProgress, ProbeStep } from "../../domain/probe-progress";
import { formatUpstreamBody } from "./format-upstream-body";
const stages = ["CREDENTIAL", "EGRESS", "AUTHORIZATION", "QUOTA", "CAPABILITIES", "PERSIST", "ROUTING"] as const;

export function RecheckItems({ progress, running, t: translate }: { progress: ProbeProgress | null; running: boolean; t: Translate }) {
  const t = (key: string, values?: Record<string, string | number>) => translate(`accounts:${key}`, values);
  const failureLabel = (item: ProbeStep) => displayErrorIdentity({ errorCode: item.errorCode, bizCode: null });

  const labels = {
    CREDENTIAL: t("recheckItemBinding"), EGRESS: t("recheckItemEgress"), AUTHORIZATION: t("recheckItemAuth"),
    QUOTA: t("recheckItemQuota"), CAPABILITIES: t("recheckItemModels"), PERSIST: t("recheckLivePersist"), ROUTING: t("recheckItemRouting"),
  };
  return <div className="space-y-3">
    {progress && progress.attempt > 1 ? <p className="text-xs text-muted-foreground">{t("recheckLiveAttempt", { count: progress.attempt })}</p> : null}
    <dl className="divide-y divide-border/70">
      {stages.map((stage) => {
        const item = progress?.items.find(i => i.stage === stage);
        const state = item?.state ?? "WAITING";
        const Icon = state === "RUNNING" ? LoaderCircle : state === "SUCCEEDED" ? CheckCircle2
          : state === "FAILED" ? TriangleAlert : Circle;
        const detail = state === "FAILED" ? failureLabel(item!)
          : state === "SUCCEEDED" ? t("recheckLivePassed") : state === "RUNNING" ? t("recheckStatusRunning")
          : state === "SKIPPED" ? t("recheckLiveSkipped") : running ? t("recheckItemWaiting") : t("recheckItemUnconfirmed");
        return <div key={stage} className="flex items-start gap-3 py-3 first:pt-0 last:pb-0">
          <Icon className={cn("mt-0.5 size-4 shrink-0", state === "RUNNING" ? "animate-spin text-primary"
            : state === "SUCCEEDED" ? "text-emerald-600 dark:text-emerald-400"
            : state === "FAILED" ? "text-destructive" : "text-muted-foreground")} />
          <div className="min-w-0 flex-1">
            <dt className="text-sm font-medium">{labels[stage]}</dt>
            <dd className="mt-1 break-words text-xs leading-5 text-muted-foreground">
              {detail}
              {item?.upstreamStatusCode ? <div className="mt-1 font-mono">HTTP {item.upstreamStatusCode}</div> : null}
              {item?.upstreamBody ? <pre className="mt-2 max-h-52 overflow-y-auto whitespace-pre-wrap break-all rounded-md bg-muted/70 p-2 font-mono text-[11px] [overflow-wrap:anywhere]">{formatUpstreamBody(item.upstreamBody)}</pre> : null}
            </dd>
          </div>
        </div>;
      })}
    </dl>
  </div>;
}
