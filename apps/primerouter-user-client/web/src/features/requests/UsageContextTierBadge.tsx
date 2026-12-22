import { useTranslation } from "react-i18next";
import type { UsageChargeBreakdown } from "../../shared/api/types";
import { usageDecimal, usageNumber } from "./usage-display";

export function UsageContextTierBadge({ breakdown }: { breakdown: UsageChargeBreakdown }) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  if (breakdown.contextThreshold == null || !breakdown.contextMultipliers) return null;
  const rows = Object.entries(breakdown.contextMultipliers)
    .filter(([, value]) => Number.isFinite(Number(value)) && Number(value) >= 0)
    .map(([type, value]) => ({ type, multiplier: usageDecimal(value) }));
  const multipliers = [...new Set(rows.filter(row => Number(row.multiplier) !== 1).map(row => row.multiplier))];
  if (!multipliers.length) return null;
  const description = [
    t("pricing.tier", { tokens: usageNumber(breakdown.contextThreshold, locale) }),
    ...rows.map(row => `${t(`lineTypes.${row.type}`, { defaultValue: row.type })} ×${row.multiplier}`),
  ].join("; ");
  return <span aria-label={description} title={description} className="inline-flex shrink-0 items-center rounded-sm border border-amber-300/70 bg-amber-50 px-1.5 py-0.5 text-[11px] font-medium leading-none text-amber-700 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-300">
    {multipliers.map(value => `×${new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(Number(value))}`).join(" / ")}
  </span>;
}
