import i18n from "../i18n";
import { intlLocale, normalizeLocale } from "../constants/locale";

export function currentIntlLocale(): string {
  return intlLocale(normalizeLocale(i18n.resolvedLanguage));
}

export function formatLocaleDateTime(
  value: Date | number,
  options?: Intl.DateTimeFormatOptions
): string {
  return new Intl.DateTimeFormat(currentIntlLocale(), options).format(value);
}

export function formatLocaleNumber(value: number): string {
  return new Intl.NumberFormat(currentIntlLocale()).format(value);
}
