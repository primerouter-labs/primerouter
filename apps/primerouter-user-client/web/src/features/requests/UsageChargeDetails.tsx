import { type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { UsageChargeBreakdown, UsageRecord } from "../../shared/api/types";
import { CHARGE_UNIT, SKIPPED_REQUEST_MODERATION_STATUSES } from "../../shared/constants/domain";
import { usageDecimal, usageNumber, usagePercent } from "./usage-display";
import { UsageContextTierBadge } from "./UsageContextTierBadge";

export const chargePopoverClassName = "pointer-events-auto w-[min(30rem,calc(100vw_-_2rem))] max-w-[calc(100vw_-_2rem)] max-h-[min(42rem,var(--radix-tooltip-content-available-height))] overflow-y-auto overscroll-contain p-0";

export function UsageServiceTierMultiplierBadge({ breakdown, multiplierOnly }: { breakdown: UsageChargeBreakdown; multiplierOnly?: boolean }) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  const tier = breakdown.serviceTier?.trim();
  const mult = breakdown.serviceTierMultiplier != null ? Number(breakdown.serviceTierMultiplier) : NaN;
  if (!tier || !Number.isFinite(mult) || mult <= 0 || mult === 1) return null;
  const label = t(`serviceTiers.${tier}`, { defaultValue: tier });
  const formatted = new Intl.NumberFormat(locale, { maximumFractionDigits: 4 }).format(mult);
  return <span
    title={t("pricing.serviceTierMultiplierHint", { tier: label, multiplier: formatted })}
    className="inline-flex shrink-0 items-center rounded-sm border border-sky-300/70 bg-sky-50 px-1.5 py-0.5 text-[11px] font-medium leading-none text-sky-700 dark:border-sky-700 dark:bg-sky-950/40 dark:text-sky-300"
  >
    {!multiplierOnly && label + " "}×{formatted}
  </span>;
}

export function UsageChargeDetails({ breakdown, title, footer, compact = false }: {
  breakdown: UsageChargeBreakdown; title?: string; footer?: ReactNode; compact?: boolean;
}) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  return <section className="min-w-0 text-popover-foreground" data-charge-details>
    {!compact ? <header className="border-b px-4 py-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="break-words text-sm font-semibold">{title ?? t("pricing.title")}</h3>
        <UsageServiceTierMultiplierBadge breakdown={breakdown} />
      </div>
      <p className="mt-1 break-words text-xs text-muted-foreground">{t("pricing.subtitle", { ratio: usagePercent(breakdown.billingRatio) })}</p>
    </header> : null}
    {breakdown.contextTokens != null ? <div className="flex flex-wrap justify-between gap-2 border-b bg-muted/30 px-4 py-2 text-xs text-muted-foreground">
      <span>{t("pricing.context", { tokens: usageNumber(breakdown.contextTokens, locale) })}</span>
      <span className="inline-flex items-center gap-2 font-medium">{breakdown.contextThreshold != null ? t("pricing.tier", { tokens: usageNumber(breakdown.contextThreshold, locale) }) : t("pricing.baseTier")}<UsageContextTierBadge breakdown={breakdown} /></span>
    </div> : null}
    <div className="divide-y px-4">
      {breakdown.lineItems.map((line, index) => {
        const image = line.unit === CHARGE_UNIT.IMAGE;
        const search = line.unit === CHARGE_UNIT.REQUEST;
        const credit = line.unit === CHARGE_UNIT.CREDIT;
        const count = Number(line.quantity);
        const price = (value: number | string) => usageDecimal(value, image || search || credit ? 0 : 6);
        const unit = search ? t("pricing.searchUnit", { count: 1 }) : image ? t("pricing.imageUnit", { count: 1 }) : credit ? t("pricing.creditUnit", { count: 1 }) : t("pricing.millionTokens");
        const quantity = search ? t("pricing.searchUnit", { count }) : image ? t("pricing.imageUnit", { count }) : credit ? t("pricing.creditUnit", { count }) : t("pricing.tokenUnit", { count });
        return <div key={`${line.type}-${index}`} className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-1 py-3 text-xs">
          <span className="min-w-0 font-medium">{t(`lineTypes.${line.type}`, { defaultValue: line.type })}
            {image ? <span className="ml-1 break-words font-normal text-muted-foreground">{[line.model, line.size, line.quality].filter(Boolean).join(" · ")}</span> : null}
          </span>
          <span className="font-mono tabular-nums">{usageDecimal(line.amount)} USD</span>
          <span className="col-span-2 break-words font-mono text-[11px] leading-5 text-muted-foreground">
            {compact || image ? `${quantity} · ${price(line.unitPrice)} USD / ${unit}`
              : `${t("pricing.officialUnitPrice")} ${price(line.originalUnitPrice)} × ${usagePercent(line.priceRatio ?? (Number(line.originalUnitPrice) > 0 ? String(Number(line.unitPrice) / Number(line.originalUnitPrice)) : "1"))} = ${price(line.unitPrice)} USD / ${unit}`}
          </span>
          {!compact ? <span className="col-span-2 break-words font-mono text-[11px] leading-5 text-muted-foreground">
            {quantity} {image || search || credit ? "×" : `÷ ${usageNumber(1000000, locale)} ×`} {price(line.unitPrice)} = {usageDecimal(line.amount)} USD
          </span> : null}
        </div>;
      })}
    </div>
    {!compact ? <dl className="grid gap-2 border-t bg-muted/20 px-4 py-3 text-xs">
      <div className="flex justify-between gap-4 text-muted-foreground"><dt>{t("pricing.officialAmount")}</dt><dd className="font-mono tabular-nums">{breakdown.officialReferenceComplete === false ? "-" : `${usageDecimal(breakdown.apiReferenceAmount ?? breakdown.originalTotalAmount)} USD`}</dd></div>
      <div className="flex justify-between gap-4 font-semibold"><dt>{t("pricing.finalAmount")}</dt><dd className="font-mono tabular-nums">{usageDecimal(breakdown.totalAmount)} USD</dd></div>
    </dl> : null}
    {breakdown.cacheWriteIncludedInInput ? <p className="px-4 py-2 text-xs text-muted-foreground">{t("pricing.cacheWriteIncludedInInput")}</p> : null}
    {footer}
  </section>;
}

export function UsageChargeFooter({ record }: { record: UsageRecord }) {
  const { t } = useTranslation("usage");
  if (!record.moderation || SKIPPED_REQUEST_MODERATION_STATUSES.includes(record.moderation.status)) return null;
  return <div className="flex justify-between gap-4 border-t px-4 py-3 text-xs text-muted-foreground">
    <span>{t("moderationCharged")}</span><span className="font-mono tabular-nums">{usageDecimal(record.moderation.chargedAmount)} USD</span>
  </div>;
}
