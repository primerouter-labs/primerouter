import { Table, TableHeader, TableBody, TableRow, TableHead, TableCell } from "../ui/table";
import { useTranslation } from "react-i18next";
import type { PriceSummary } from "../../shared/api/types";

const fields = ["input", "output", "cacheRead", "cacheCreation", "cacheCreation1h", "cacheCreation30m", "cacheCreation12h"] as const;

export function ModelPriceTable({ summary, ratio }: { summary: PriceSummary; ratio?: number | null }) {
  const { t, i18n } = useTranslation("app");
  const format = (value: number) => new Intl.NumberFormat(i18n.resolvedLanguage, { maximumFractionDigits: 8 }).format(value);
  const tiers = summary.contextTiers?.length ? summary.contextTiers : [{ ...summary, minTokensExclusive: 0, maxTokensInclusive: null }];
  const rows = fields.filter(field => tiers.some(tier => tier[field] != null && tier[field] !== ""));
  const display = (value: string | number | null | undefined, multiplier = 1) => value == null || value === "" ? "-" : format(Number(value) * multiplier * 1_000_000);
  return <section className="min-w-0 px-4 py-4 sm:px-5" data-price-table>
    
    <div className="overflow-hidden rounded-md border border-border">
      <Table className="w-full text-xs">
        <TableHeader><TableRow className="bg-muted/40 hover:bg-muted/40">
          <TableHead className="whitespace-nowrap border-r px-3 py-3 font-medium normal-case">{t("pricing.context")}</TableHead>
          <TableHead className="whitespace-nowrap border-r px-3 py-3 font-medium normal-case">{t("pricing.item")}</TableHead>
          <TableHead className="whitespace-nowrap border-r px-3 py-3 text-right font-medium normal-case">{ratio !== undefined ? t("pricing.official") : t("pricing.price")}</TableHead>
          {ratio !== undefined ? <TableHead className="whitespace-nowrap px-3 py-3 text-right font-medium normal-case">{t("pricing.effective")}</TableHead> : null}
        </TableRow></TableHeader>
        <TableBody>{tiers.flatMap(tier => {
          
          const lower = format(tier.minTokensExclusive);
          const upper = tier.maxTokensInclusive == null ? null : format(tier.maxTokensInclusive);
          const range = tier.maxTokensInclusive == null ? (tier.minTokensExclusive === 0 ? t("pricing.allInputs") : `> ${lower} Token`) : tier.minTokensExclusive === 0 ? `≤ ${upper} Token` : `${lower} < Token ≤ ${upper}`;
          return rows.map((field, index) => <TableRow key={`${tier.minTokensExclusive}-${field}`} className="border-b last:border-b-0">
            {index === 0 ? <TableCell rowSpan={rows.length} className="whitespace-nowrap border-r bg-muted/20 px-3 py-3 align-middle font-medium tabular-nums">{range}</TableCell> : null}
            <TableHead scope="row" className="h-auto whitespace-nowrap border-r px-3 py-3 font-normal normal-case">{t(`pricing.${field}`)}</TableHead>
            <TableCell className="whitespace-nowrap border-r px-3 py-3 text-right tabular-nums">{display(tier[field])} <span className="text-[11px] text-muted-foreground">{t("pricing.unit")}</span></TableCell>
            {ratio !== undefined ? <TableCell className="whitespace-nowrap px-3 py-3 text-right tabular-nums"><span className="font-semibold">{ratio === null ? "-" : display(tier[field], ratio)}</span> <span className="text-[11px] text-muted-foreground">{t("pricing.unit")}</span></TableCell> : null}
          </TableRow>);
        })}
          {summary.webSearch != null ? <TableRow>
            <TableCell className="whitespace-nowrap border-r bg-muted/20 px-3 py-3">{t("pricing.allInputs")}</TableCell>
            <TableHead scope="row" className="h-auto whitespace-nowrap border-r px-3 py-3 font-normal normal-case">{t("pricing.webSearch")}</TableHead>
            <TableCell className="whitespace-nowrap border-r px-3 py-3 text-right tabular-nums">{format(Number(summary.webSearch))} <span className="text-[11px] text-muted-foreground">{t("pricing.searchUnit")}</span></TableCell>
            {ratio !== undefined ? <TableCell className="whitespace-nowrap px-3 py-3 text-right font-semibold tabular-nums">{ratio === null ? "-" : format(Number(summary.webSearch) * ratio)} <span className="text-[11px] text-muted-foreground">{t("pricing.searchUnit")}</span></TableCell> : null}
          </TableRow> : null}
          {summary.credit != null && summary.credit !== "" ? <TableRow>
            <TableCell className="whitespace-nowrap border-r bg-muted/20 px-3 py-3">{t("pricing.allInputs")}</TableCell>
            <TableHead scope="row" className="h-auto whitespace-nowrap border-r px-3 py-3 font-normal normal-case">{t("pricing.credit")}</TableHead>
            <TableCell className="whitespace-nowrap border-r px-3 py-3 text-right tabular-nums">{format(Number(summary.credit))} <span className="text-[11px] text-muted-foreground">{t("pricing.creditUnit")}</span></TableCell>
            {ratio !== undefined ? <TableCell className="whitespace-nowrap px-3 py-3 text-right font-semibold tabular-nums">{ratio === null ? "-" : format(Number(summary.credit) * ratio)} <span className="text-[11px] text-muted-foreground">{t("pricing.creditUnit")}</span></TableCell> : null}
          </TableRow> : null}
        </TableBody>
      </Table>
    </div>
    {summary.serviceTierMultipliers?.length ? (
      <div className="mt-2.5 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <span className="font-medium text-foreground/80">{t("pricing.serviceTierMultipliers")}</span>
        {summary.serviceTierMultipliers.map(item => (
          <span key={item.serviceTier} className="inline-flex items-center rounded-sm border border-sky-300/70 bg-sky-50 px-1.5 py-0.5 text-[11px] font-medium leading-none text-sky-700 dark:border-sky-700 dark:bg-sky-950/40 dark:text-sky-300">
            {t(`pricing.serviceTiers.${item.serviceTier}`, { defaultValue: item.serviceTier })} ×{format(Number(item.multiplier))}
          </span>
        ))}
        <span className="text-[11px]">{t("pricing.serviceTierMultipliersNote")}</span>
      </div>
    ) : null}
    {summary.cacheWriteIncludedInInput ? <p className="mt-2 text-xs text-muted-foreground">{t("pricing.cacheWriteIncludedInInput")}</p> : null}
    {summary.webSearch != null ? <p className="mt-2 text-xs text-muted-foreground">{t("pricing.searchPricingNote")}</p> : null}
  </section>;
}
