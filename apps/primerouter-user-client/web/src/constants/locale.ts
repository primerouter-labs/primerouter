export const LOCALES = ["zh", "en", "ru"] as const;
export type Locale = (typeof LOCALES)[number];

export const DEFAULT_LOCALE: Locale = "en";
export const LOCALE_COOKIE_NAME = "lang";

export function normalizeLocale(value?: string | null): Locale {
  const normalized = value?.trim().toLowerCase();
  if (normalized?.startsWith("zh")) return "zh";
  if (normalized?.startsWith("ru")) return "ru";
  return "en";
}

export function intlLocale(value?: string | null): string {
  const locale = normalizeLocale(value);
  if (locale === "zh") return "zh-CN";
  if (locale === "ru") return "ru-RU";
  return "en-US";
}
