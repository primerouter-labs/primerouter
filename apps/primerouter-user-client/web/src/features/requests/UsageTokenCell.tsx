import { ArrowDown, ArrowUp, Archive, Info } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { UsageRecord } from "../../shared/api/types";
import { Button } from "../../components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "../../components/ui/tooltip";
import { cacheRate, usageNumber, usageUpstreamCredits } from "./usage-display";

export function UsageTokenCell({ record, onInspect }: { record: UsageRecord; onInspect: () => void }) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const exact = (value?: number | null) => usageNumber(value, locale);
  const compact = (value?: number | null) => value == null ? "-" : value < 10_000
    ? exact(value) : new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 }).format(value);
  const splitCreation = (record.cacheCreation5mTokens ?? 0) + (record.cacheCreation1hTokens ?? 0);
  const creation = Math.max(record.cacheCreationTokens ?? 0, splitCreation);
  const cache = [record.cacheReadTokens, record.cacheCreationTokens, record.cacheCreation5mTokens, record.cacheCreation1hTokens].some(value => value != null)
    ? (record.cacheReadTokens ?? 0) + creation : null;
  const upstreamCredits = usageUpstreamCredits(record.chargeBreakdown);
  const hasTokens = [record.inputTokens, record.outputTokens, record.totalTokens].some(value => value != null);
  const creditOnly = upstreamCredits != null && !hasTokens;
  const groups = [
    [
      { label: t("input"), value: record.inputTokens },
      { label: t("output"), value: record.outputTokens },
      { label: t("total"), value: record.totalTokens },
      { label: t("reasoningTokens"), value: record.reasoningTokens },
    ],
    [
      { label: t("cacheTokens"), value: cache },
      { label: t("cacheRead"), value: record.cacheReadTokens },
      { label: t("cacheWrite"), value: record.cacheCreationTokens ?? (splitCreation > 0 ? splitCreation : null) },
      { label: t("cacheWrite5m"), value: record.cacheCreation5mTokens },
      { label: t("cacheWrite1h"), value: record.cacheCreation1hTokens },
    ],
    [
      { label: `${t("input")} / ${t("textTokens")}`, value: record.inputTextTokens },
      { label: `${t("input")} / ${t("imageTokenCount")}`, value: record.inputImageTokens },
      { label: `${t("output")} / ${t("textTokens")}`, value: record.outputTextTokens },
      { label: `${t("output")} / ${t("imageTokenCount")}`, value: record.outputImageTokens },
      { label: t("imageCount"), value: record.imageCount },
    ],
    [
      { label: `${t("imageGenerationTokens")} / ${t("input")}`, value: record.imageGenerationInputTokens },
      { label: `${t("imageGenerationTokens")} / ${t("output")}`, value: record.imageGenerationOutputTokens },
      { label: `${t("imageGenerationTokens")} / ${t("total")}`, value: record.imageGenerationTotalTokens },
      { label: `${t("imageGenerationShort")} / ${t("input")} / ${t("textTokens")}`, value: record.imageGenerationInputTextTokens },
      { label: `${t("imageGenerationShort")} / ${t("input")} / ${t("imageTokenCount")}`, value: record.imageGenerationInputImageTokens },
      { label: `${t("imageGenerationShort")} / ${t("output")} / ${t("textTokens")}`, value: record.imageGenerationOutputTextTokens },
      { label: `${t("imageGenerationShort")} / ${t("output")} / ${t("imageTokenCount")}`, value: record.imageGenerationOutputImageTokens },
    ],
  ].map(group => group.filter(row => row.value != null)).filter(group => group.length);
  return <Tooltip>
    <TooltipTrigger asChild>
      <Button variant="ghost" onClick={onInspect} aria-label={t("tokenDetails")} className="h-auto justify-start gap-3 rounded-sm p-0 text-left text-xs font-normal hover:bg-transparent">
        {creditOnly ? (
          <span className="whitespace-nowrap font-medium tabular-nums">
            {t("pricing.creditUnit", { count: upstreamCredits })}
          </span>
        ) : (
          <span className="grid gap-1 whitespace-nowrap tabular-nums">
            <span className="flex items-center gap-3">
              <span className="inline-flex items-center gap-1" aria-label={`${t("input")}: ${exact(record.inputTokens)}`}><ArrowDown aria-hidden="true" className="size-3.5 text-emerald-600 dark:text-emerald-400" />{compact(record.inputTokens)}</span>
              <span className="inline-flex items-center gap-1" aria-label={`${t("output")}: ${exact(record.outputTokens)}`}><ArrowUp aria-hidden="true" className="size-3.5 text-violet-500 dark:text-violet-400" />{compact(record.outputTokens)}</span>
            </span>
            <span className="inline-flex items-center gap-1 text-sky-600 dark:text-sky-400" aria-label={`${t("cacheTokens")}: ${exact(cache)}`}><Archive aria-hidden="true" className="size-3.5" />{compact(cache)}</span>
          </span>
        )}
        <Info aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground/60" />
      </Button>
    </TooltipTrigger>
    <TooltipContent className="min-w-60 max-w-sm text-xs">
      <div className="divide-y divide-border/70">
        {upstreamCredits != null ? (
          <dl className="space-y-1 py-2 first:pt-0">
            <div className="flex justify-between gap-6">
              <dt className="text-muted-foreground">{t("lineTypes.UPSTREAM_CREDITS")}</dt>
              <dd className="tabular-nums">{t("pricing.creditUnit", { count: upstreamCredits })}</dd>
            </div>
          </dl>
        ) : null}
        {groups.map((group, index) => <dl key={index} className="space-y-1 py-2 first:pt-0">
          {group.map(row => <div key={row.label} className="flex justify-between gap-6"><dt className="text-muted-foreground">{row.label}</dt><dd className="tabular-nums">{exact(row.value)}</dd></div>)}
        </dl>)}
        {!creditOnly ? (
          <div className="space-y-1 pt-2">
            <div className="flex justify-between gap-6"><span className="text-muted-foreground">{t("cacheHitRate")}</span><span className="tabular-nums">{cacheRate(record)}</span></div>
            <p className="text-muted-foreground">{t("cacheFormula")}</p>
          </div>
        ) : null}
      </div>
    </TooltipContent>
  </Tooltip>;
}
