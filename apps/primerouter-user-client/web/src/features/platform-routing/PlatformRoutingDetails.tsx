import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpLeft, Check, CircleCheck, CircleMinus, GitCompareArrows, ShieldCheck, ShieldOff } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "../../components/ui/dialog";
import { cn } from "../../lib/utils";
import { MODERATION_EXECUTION_MODE, REVIEW_DECISION_SOURCE } from "../../shared/constants/domain";
import { ReviewStatusDetails } from "../local-keys/ReviewStatusDetails";
import { percentage, type CapacityConflict, type Quote, type Ratio, type Route } from "./policy";

export function QuoteReference({ quote, appliedPercent, onApply, layout = "inline" }: {
  quote?: Quote; appliedPercent?: string; onApply?: (percent: string) => void; layout?: "inline" | "tiles";
}) {
  const { t } = useTranslation("app");
  const references = [
    { label: "minimum", title: "marketLow", percent: percentage(quote?.minimumRatio) },
    { label: "median", title: "marketMid", percent: percentage(quote?.medianRatio) },
  ].filter(item => item.percent !== "");
  const applied = references.filter(item => appliedPercent && Number(item.percent) === Number(appliedPercent)).at(-1);

  if (layout === "tiles" && onApply && references.length) {
    return <div role="group" aria-label={t("platformRouting.marketReference")} className="grid grid-cols-2 gap-1.5">
      {references.map(item => {
        const selected = applied === item;
        const Icon = selected ? Check : ArrowUpLeft;
        return <Button key={item.label} type="button" variant="ghost" size="sm"
          aria-label={t(`platformRouting.${item.label}`, { ratio: item.percent })} aria-pressed={selected}
          className={cn("h-auto min-w-0 cursor-pointer flex-col items-start justify-start gap-0.5 whitespace-normal rounded-md border px-2 py-1.5 text-left",
            selected ? "border-primary/40 bg-primary/10 hover:bg-primary/20" : "bg-background hover:border-primary/35 hover:bg-muted/45")}
          onClick={() => onApply(item.percent)}>
          <span className="min-w-0 [overflow-wrap:anywhere] text-[10px] leading-3.5 text-muted-foreground">{t(`platformRouting.${item.title}`)}</span>
          <span className="mt-auto flex w-full min-w-0 items-center justify-between gap-1 text-xs font-semibold leading-4 tabular-nums">
            <span className="[overflow-wrap:anywhere]">{item.percent}%</span>
            <Icon aria-hidden="true" className={cn("size-3 shrink-0", selected ? "text-foreground" : "text-muted-foreground")} />
          </span>
        </Button>;
      })}
    </div>;
  }

  return <div className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1 text-[11px] leading-4 text-muted-foreground">
    <span>{t("platformRouting.marketReference")}</span>
    {!references.length && <span>{t("platformRouting.noQuote")}</span>}
    {references.map(item => {
      const label = t(`platformRouting.${item.label}`, { ratio: item.percent });
      return onApply ? <Button key={item.label} type="button" variant="ghost" size="sm" aria-pressed={applied === item}
        className={cn("h-6 px-2 text-[11px] tabular-nums",
          applied === item ? "bg-primary font-semibold text-primary-foreground hover:bg-primary/90 hover:text-primary-foreground"
            : "bg-muted/65 text-muted-foreground hover:bg-muted hover:text-foreground",
        )} onClick={() => onApply(item.percent)}>{label}</Button> : <span key={item.label} className="tabular-nums">{label}</span>;
    })}
  </div>;
}

export function ModelQuoteSummary({ quote, limit, capControl, privateRoute }: {
  quote?: Quote; limit?: string; capControl?: ReactNode; privateRoute: boolean;
}) {
  const { t } = useTranslation("app");
  const minimum = percentage(quote?.minimumRatio);
  const median = percentage(quote?.medianRatio);
  const compared = Boolean(minimum && limit);
  const above = compared && Number(quote?.minimumRatio) > Number(limit) / 100;
  return <div className="space-y-1.5 border-t pt-2 text-[11px] leading-4">
    <dl className={cn("grid gap-x-2", privateRoute ? "grid-cols-2" : "grid-cols-3")}>
      <div className="flex min-w-0 flex-col">
        <dt className="mb-1 grow text-muted-foreground">{t("platformRouting.myQuoteCap")}</dt>
        <dd className="font-semibold tabular-nums">{capControl ?? (limit ? `${limit}%` : "—")}</dd>
      </div>
      <div className="flex min-w-0 flex-col">
        <dt className="mb-1 grow text-muted-foreground">{t(privateRoute ? "platformRouting.roomQuote" : "platformRouting.marketLow")}</dt>
        <dd className="font-medium tabular-nums">{minimum ? `${minimum}%` : "—"}</dd>
      </div>
      {!privateRoute && <div className="flex min-w-0 flex-col">
        <dt className="mb-1 grow text-muted-foreground">{t("platformRouting.marketMid")}</dt>
        <dd className="font-medium tabular-nums">{median ? `${median}%` : "—"}</dd>
      </div>}
    </dl>
    <div className="flex flex-wrap gap-x-2 text-[10px] text-muted-foreground">
      <span>{t("platformRouting.quoteBasis")}</span>
      {compared && <span className={above ? "text-amber-800 dark:text-amber-300" : "text-emerald-800 dark:text-emerald-300"}>
        {above ? t(privateRoute ? "platformRouting.belowRoomPrice" : "platformRouting.quoteAbove", { cap: limit }) : t("platformRouting.quoteWithin")}
      </span>}
      {!minimum && !median && <span>{t("platformRouting.noQuote")}</span>}
    </div>
  </div>;
}

export function QuoteState({ minimum, limit, above, accountAvailable }: {
  minimum?: Ratio; limit?: string; above?: boolean; accountAvailable?: boolean;
}) {
  const { t } = useTranslation("app");
  const available = accountAvailable ?? minimum != null;
  const exceedsCap = available && (above ?? (minimum != null && limit && Number(minimum) > Number(limit) / 100));
  const label = accountAvailable === undefined
    ? !available ? "noQuote" : exceedsCap ? "aboveCap" : "hasQuote"
    : !accountAvailable ? "noAvailableAccounts" : exceedsCap ? "belowRoomPrice" : "hasAvailableAccounts";
  const Icon = available ? CircleCheck : CircleMinus;
  return <span className={cn("inline-flex w-fit shrink-0 items-center gap-1 rounded-full px-1.5 py-0.5 text-[10px] font-medium",
    !available ? "bg-muted text-muted-foreground" : exceedsCap ? "bg-amber-500/10 text-amber-800 dark:text-amber-300" : "bg-emerald-500/10 text-emerald-800 dark:text-emerald-300",
  )}><Icon className="size-3 shrink-0" />{t(`platformRouting.${label}`)}</span>;
}

export function ReviewBadge({ route }: { route: Route }) {
  const { t } = useTranslation("app");
  const decision = route.information?.moderation.defaultDecision;
  const disabled = decision?.plan.mode === MODERATION_EXECUTION_MODE.DISABLED;
  const exempt = disabled && (decision.source === REVIEW_DECISION_SOURCE.USER_RULE || decision.source === REVIEW_DECISION_SOURCE.USER_DEFAULT);
  const review = !decision ? "reviewUnknown" : exempt ? "reviewExempt" : disabled ? "reviewNo" : "reviewYes";
  const Icon = disabled ? ShieldOff : ShieldCheck;
  return <Dialog>
    <DialogTrigger asChild>
      <button type="button" className="relative z-[1] inline-flex w-fit items-center gap-1 rounded px-0.5 py-0.5 text-[11px] text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring">
        <Icon className="size-3.5 shrink-0" />{t(`platformRouting.${review}`)}
      </button>
    </DialogTrigger>
    <DialogContent className="gap-0" closeLabel={t("common.close")} aria-describedby={undefined}>
      <DialogHeader><DialogTitle>{t("routeStatus.reviewTitle")}</DialogTitle></DialogHeader>
      <div className="overflow-y-auto p-4"><ReviewStatusDetails decision={decision} targets={route.information?.moderation.reviewTargets} fresh={Boolean(decision)} /></div>
    </DialogContent>
  </Dialog>;
}

export function CapacityDialog({ conflicts, routeLabel, onCancel, onApply }: {
  conflicts: CapacityConflict[];
  routeLabel: (route: Route) => string;
  onCancel: () => void;
  onApply: (retained: Record<string, number>) => void;
}) {
  const { t, i18n } = useTranslation("app");
  const [retained, setRetained] = useState<Record<string, number>>({});
  const resolved = Object.keys(retained).length;
  const format = new Intl.NumberFormat(i18n.resolvedLanguage);
  return <Dialog open onOpenChange={open => { if (!open) onCancel(); }}>
    <DialogContent className="flex max-w-3xl flex-col gap-0" closeLabel={t("common.close")}>
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2"><GitCompareArrows className="size-4 text-primary" />{t("localKeys.resolveCapacity")}</DialogTitle>
        <DialogDescription>{t("platformRouting.capacityDescription")}</DialogDescription>
      </DialogHeader>
      <div className="min-h-0 space-y-5 overflow-y-auto px-5 py-4">
        {conflicts.map(({ id, model, candidates }) => {
          const capacities = [...new Set(candidates.map(candidate => candidate.tokens))].sort((a, b) => b - a);
          return <fieldset key={id} className="min-w-0">
            <legend className="mb-2 flex flex-wrap items-baseline gap-x-2 gap-y-0.5 text-sm font-semibold">
              <span>{model.displayName}</span>
              <code className="font-mono text-xs font-normal text-muted-foreground">{model.model}</code>
            </legend>
            <div className="grid gap-2 sm:grid-cols-2">
              {capacities.map(tokens => <label key={tokens} className={cn("flex min-w-0 cursor-pointer items-start gap-2 rounded-lg border p-3 hover:bg-muted/45", retained[id] === tokens && "border-primary/50 bg-primary/10")}>
                <input type="radio" name={id} checked={retained[id] === tokens} onChange={() => setRetained(current => ({ ...current, [id]: tokens }))} className="mt-0.5 accent-primary" />
                <span className="min-w-0 space-y-1">
                  <span className="block text-sm font-semibold tabular-nums">{t("localKeys.keepCapacity", { tokens: format.format(tokens) })}</span>
                  {candidates.filter(candidate => candidate.tokens === tokens).map(candidate => <span key={candidate.route.id} className="block break-words text-xs text-muted-foreground">{routeLabel(candidate.route)}</span>)}
                </span>
              </label>)}
            </div>
          </fieldset>;
        })}
      </div>
      <DialogFooter className="items-center">
        <span className="mr-auto text-xs text-muted-foreground">{t("localKeys.conflictProgress", { resolved, total: conflicts.length })}</span>
        <Button type="button" variant="outline" onClick={onCancel}>{t("common.cancel")}</Button>
        <Button type="button" disabled={resolved !== conflicts.length} onClick={() => onApply(retained)}>{t("platformRouting.applyDraft")}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
