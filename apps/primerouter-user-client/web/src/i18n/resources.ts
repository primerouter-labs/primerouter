import { browserFailure } from "../shared/api/browser-status";
import { UserClientWebErrorCode } from "../shared/constants/error-codes";
import type { Resource } from "i18next";
import { LOCALES, type Locale } from "../constants/locale";

type DictionaryModule = { default: Record<string, unknown> };

const dictionaryModules: Record<string, DictionaryModule> = import.meta.glob<DictionaryModule>("./dic/*/*.json", {
  eager: true
});

export const I18N_NAMESPACES = ["content","common","app", "usage", "diagnostic"] as const;

export function loadI18nResources(): Resource {
  const resources: Resource = Object.fromEntries(LOCALES.map((locale) => [locale, {}]));
  for (const [path, module] of Object.entries(dictionaryModules)) {
    const match = path.match(/\/dic\/([^/]+)\/(zh|en|ru)\.json$/);
    if (!match) continue;
    const [, namespace, locale] = match as [string, string, Locale];
    resources[locale][namespace] = module.default;
  }
  for (const locale of LOCALES) {
    for (const namespace of I18N_NAMESPACES) {
      if (!resources[locale][namespace]) throw browserFailure(UserClientWebErrorCode.USER_CLIENT_WEB_I18N_DICTIONARY_MISSING);
    }
  }
  return resources;
}
