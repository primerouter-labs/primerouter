import { useTranslation } from "react-i18next";
import type { ClientLocalKeyImageSpecOption } from "../../shared/api/types";

type ImageInputPrice = Pick<ClientLocalKeyImageSpecOption,
  "inputTextUnitPriceUsd" | "inputImageUnitPriceUsd" |
  "cacheReadTextUnitPriceUsd" | "cacheReadImageUnitPriceUsd">;

export function ImageInputPrices({ price }: { price?: ImageInputPrice | null }) {
  const { t, i18n } = useTranslation("app");
  const format = new Intl.NumberFormat(i18n.resolvedLanguage, { maximumFractionDigits: 8 });
  const rows = [
    ["localKeys.imageTextInputPrice", price?.inputTextUnitPriceUsd],
    ["localKeys.imageReferenceInputPrice", price?.inputImageUnitPriceUsd],
    ["localKeys.imageCachedTextInputPrice", price?.cacheReadTextUnitPriceUsd],
    ["localKeys.imageCachedReferenceInputPrice", price?.cacheReadImageUnitPriceUsd]
  ] as const;

  return <div className="mb-3 flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
    {rows.map(([label, value]) => {
      const amount = value == null || value === "" ? null : Number(value) * 1_000_000;
      return <span key={label}>{t(label, {
        price: amount != null && Number.isFinite(amount) && amount >= 0
          ? format.format(amount) : t("common.notConfigured")
      })}</span>;
    })}
  </div>;
}
