import { CheckCircle2, Circle, TriangleAlert, LoaderCircle } from "lucide-react";
import { cn } from "../../lib/utils";
import { displayErrorIdentity } from "../../domain/partner-web-errors";
import type { Translate } from "../../domain/llm-provider";
import type { ProbeProgress, ProbeStep } from "../../domain/probe-progress";
import { PROBE_STAGE, PROBE_STAGE_ORDER, PROBE_STEP_STATE, type ProbeStage } from "../../constants/domain";
import { formatUpstreamBody } from "./format-upstream-body";

export function RecheckItems({ progress, running, t: translate }: { progress: ProbeProgress | null; running: boolean; t: Translate }) {
  const t = (key: string, values?: Record<string, string | number>) => translate(`accounts:${key}`, values);
  const failureLabel = (item: ProbeStep) => displayErrorIdentity({ errorCode: item.errorCode, bizCode: null });

  const labels: Record<ProbeStage, string> = {
    [PROBE_STAGE.CREDENTIAL]: t("recheckItemBinding"),
    [PROBE_STAGE.EGRESS]: t("recheckItemEgress"),
    [PROBE_STAGE.AUTHORIZATION]: t("recheckItemAuth"),
    [PROBE_STAGE.QUOTA]: t("recheckItemQuota"),
    [PROBE_STAGE.CAPABILITIES]: t("recheckItemModels"),
    [PROBE_STAGE.PERSIST]: t("recheckLivePersist"),
    [PROBE_STAGE.ROUTING]: t("recheckItemRouting"),
  };
  return <div className="space-y-3">
    {progress && progress.attempt > 1 ? <p className="text-xs text-muted-foreground">{t("recheckLiveAttempt", { count: progress.attempt })}</p> : null}
    <dl className="divide-y divide-border/70">
      {PROBE_STAGE_ORDER.map((stage) => {
        const item = progress?.items.find(i => i.stage === stage);
        const state = item?.state ?? PROBE_STEP_STATE.WAITING;
        const Icon = state === PROBE_STEP_STATE.RUNNING ? LoaderCircle : state === PROBE_STEP_STATE.SUCCEEDED ? CheckCircle2
          : state === PROBE_STEP_STATE.FAILED ? TriangleAlert : Circle;
        const detail = state === PROBE_STEP_STATE.FAILED ? failureLabel(item!)
          : state === PROBE_STEP_STATE.SUCCEEDED ? t("recheckLivePassed") : state === PROBE_STEP_STATE.RUNNING ? t("recheckStatusRunning")
          : state === PROBE_STEP_STATE.SKIPPED ? t("recheckLiveSkipped") : running ? t("recheckItemWaiting") : t("recheckItemUnconfirmed");
        return <div key={stage} className="flex items-start gap-3 py-3 first:pt-0 last:pb-0">
          <Icon className={cn("mt-0.5 size-4 shrink-0", state === PROBE_STEP_STATE.RUNNING ? "animate-spin text-primary"
            : state === PROBE_STEP_STATE.SUCCEEDED ? "text-emerald-600 dark:text-emerald-400"
            : state === PROBE_STEP_STATE.FAILED ? "text-destructive" : "text-muted-foreground")} />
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
