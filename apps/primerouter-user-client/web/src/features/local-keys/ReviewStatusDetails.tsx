import { Check, LockKeyhole, Minus, ShieldCheck, ShieldOff } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ClientReviewDecision, ClientReviewPlan, ClientReviewTarget } from "../../shared/api/types";
import {
  MODERATION_EXECUTION_MODE,
  MODERATION_USER_RULE_FIELD,
  MODERATION_USER_RULE_OPERATOR,
  REVIEW_DECISION_SOURCE,
  REVIEW_RULE_LOGIC,
} from "../../shared/constants/domain";

const DAYS_RULE_FIELDS: readonly string[] = [
  MODERATION_USER_RULE_FIELD.REGISTRATION_AGE_DAYS,
  MODERATION_USER_RULE_FIELD.DAYS_SINCE_LAST_CONFIRMED_VIOLATION,
];

const OPERATOR_SYMBOLS: Record<string, string> = {
  [MODERATION_USER_RULE_OPERATOR.LT]: "<",
  [MODERATION_USER_RULE_OPERATOR.LTE]: "≤",
  [MODERATION_USER_RULE_OPERATOR.EQ]: "=",
  [MODERATION_USER_RULE_OPERATOR.GTE]: "≥",
  [MODERATION_USER_RULE_OPERATOR.GT]: ">",
};

export function ReviewStatusDetails({ decision, targets, fresh }: {
  decision?: ClientReviewDecision;
  targets?: ClientReviewTarget[];
  fresh: boolean;
}) {
  const { t, i18n } = useTranslation("app");
  const planName = (plan: ClientReviewPlan) => plan.mode === MODERATION_EXECUTION_MODE.DISABLED ? t("routeStatus.noReview")
    : `${t(plan.mode === MODERATION_EXECUTION_MODE.ASYNC_MODEL ? "routeStatus.async" : "routeStatus.sync")}${plan.sampleRateBasisPoints < 10000 ? ` · ${t("routeStatus.sampled", { rate: plan.sampleRateBasisPoints / 100 })}` : ""} · ${Number(plan.billingMultiplier ?? 0) > 0 ? t("routeStatus.paid", { percent: Number(plan.billingMultiplier) * 100 }) : t("routeStatus.free")}`;
  const userPolicy = decision?.source === REVIEW_DECISION_SOURCE.USER_RULE || decision?.source === REVIEW_DECISION_SOURCE.USER_DEFAULT;
  const label = !fresh || !decision ? t("routeStatus.unknownReview")
    : decision.plan.mode === MODERATION_EXECUTION_MODE.DISABLED && userPolicy ? t("routeStatus.currentExemption") : planName(decision.plan);
  const metric = (field: string, value: string | number | null) => value == null ? t("routeStatus.missing")
    : `${new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 8 }).format(Number(value))}${DAYS_RULE_FIELDS.includes(field) ? ` ${t("routeStatus.days")}` : field === MODERATION_USER_RULE_FIELD.SETTLED_TOTAL_SPEND_USD ? " USD" : ` ${t("routeStatus.count")}`}`;
  const Icon = fresh && decision?.plan.mode === MODERATION_EXECUTION_MODE.DISABLED ? ShieldOff : ShieldCheck;
  const reviewPossible = Boolean(fresh && decision && decision.source !== REVIEW_DECISION_SOURCE.POLICY_DISABLED
    && (decision.plan.mode !== MODERATION_EXECUTION_MODE.DISABLED || decision.defaultPlan?.mode !== MODERATION_EXECUTION_MODE.DISABLED || decision.rules.some(rule => rule.plan.mode !== MODERATION_EXECUTION_MODE.DISABLED)));
  const showTargets = reviewPossible && Boolean(targets?.length);
  return <div className="max-h-[calc(100dvh-4rem)] space-y-3 overflow-y-auto">
    <div className="flex items-start gap-2.5">
      <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted"><Icon className="size-4" /></span>
      <div className="min-w-0"><p className="text-[11px] text-muted-foreground">{t("routeStatus.reviewTitle")}{fresh && userPolicy ? ` · ${t("routeStatus.byUserPolicy")}` : ""}</p><p className="font-semibold">{label}</p></div>
    </div>
    {fresh && decision ? <div className="space-y-2">
      <p className="text-xs text-muted-foreground">{decision.source === REVIEW_DECISION_SOURCE.USER_RULE && decision.matchedRuleOrder != null ? t("routeStatus.matchedRule", { order: decision.matchedRuleOrder })
        : t(`routeStatus.sources.${decision.source}`)}</p>
      {decision.rules.length ? <div className="divide-y border-y">
        {decision.rules.map((rule) => <div key={rule.order} className={`space-y-2 px-1 py-2.5 ${rule.selected ? "bg-muted/50" : ""}`}>
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
            <span className="text-muted-foreground">{t("routeStatus.rule", { order: rule.order })}{rule.conditions.length > 1 ? ` · ${t(rule.logic === REVIEW_RULE_LOGIC.ANY ? "routeStatus.any" : "routeStatus.all")}` : ""}</span>
            <span className="font-semibold">{planName(rule.plan)}</span>
          </div>
          {rule.conditions.map((condition, index) => <div key={index} className="flex items-start gap-2">
            {condition.matched ? <Check className="mt-0.5 size-3.5 shrink-0 text-emerald-600 dark:text-emerald-400" /> : <Minus className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />}
            <div className="min-w-0 flex-1 text-[11px] leading-4">
              <p>{t(`routeStatus.fields.${condition.field}`)}{condition.category ? ` (${condition.category})` : ""}</p>
              <div className="mt-1 flex flex-wrap justify-between gap-x-3 gap-y-1 text-muted-foreground">
                <span>{OPERATOR_SYMBOLS[condition.operator]} {metric(condition.field, condition.value)}</span>
                <span>{t("routeStatus.actual")}: <span className="font-medium text-foreground">{metric(condition.field, condition.actual)}</span></span>
              </div>
            </div>
          </div>)}
        </div>)}
      </div> : null}
      {decision.defaultPlan ? <div className="flex flex-wrap justify-between gap-2 text-[11px]"><span className="text-muted-foreground">{t("routeStatus.defaultPlan")}</span><span className="font-semibold">{planName(decision.defaultPlan)}</span></div> : null}
    </div> : <p className="text-xs text-muted-foreground">{t("routeStatus.unknownHint")}</p>}
    {showTargets ? <div className="space-y-1.5 border-t pt-3">
      <p className="text-xs font-medium">{t("routeStatus.reviewTargetsTitle")}</p>
      <p className="text-[11px] text-muted-foreground">{t("routeStatus.reviewTargetsHint")}</p>
      <div className="divide-y rounded-md border">
        {targets!.map((target) => {
          const channelLabel = target.providerName && target.channelName && target.providerName.toLowerCase() !== target.channelName.toLowerCase()
            ? `${target.providerName} / ${target.channelName}`
            : (target.channelName || target.providerName);
          return <div key={`${target.priority}:${target.providerCode}:${target.channelCode}:${target.model}`} className="flex flex-wrap items-center justify-between gap-2 px-2.5 py-1.5 text-[11px]">
            <span className="text-muted-foreground">#{target.priority} · <span className="text-foreground">{channelLabel}</span></span>
            <code className="font-mono text-[11px] text-foreground">{target.model}</code>
          </div>;
        })}
      </div>
    </div> : null}
    <div className="flex items-start gap-2 border-t pt-3 text-[11px] leading-5 text-muted-foreground">
      <LockKeyhole className="mt-1 size-3.5 shrink-0" />
      <div className="space-y-1"><p>{t("routeStatus.reviewHint")}</p><p>{t("routeStatus.reviewAccountHint")}</p><p>{t("routeStatus.retentionHint")}</p></div>
    </div>
  </div>;
}
