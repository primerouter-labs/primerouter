import { browserError } from "../api";
import { PartnerWebErrorCode } from "../constants/error-codes";
import type { Resource } from "i18next";
import { LOCALES, type Locale } from "../constants/locale";
import enErrors from "./generated/en.json";
import zhErrors from "./generated/zh.json";
import ruErrors from "./generated/ru.json";

type DictionaryModule = { default: Record<string, unknown> };

const dictionaryModules: Record<string, DictionaryModule> = import.meta.glob<DictionaryModule>("./dic/*/*.json", {
  eager: true
});

export const I18N_NAMESPACES = ["content",
  "apiErrors",
  "app",
  "gate",
  "nav",
  "common",
  "localData",
  "status",
  "views",
  "metrics",
  "upload",
  "accounts",
  "byok",
  "notices",
  "proxies",
  "trust",
  "update",
  "primerouter",
  "providers",
  "languages"
] as const;

export function loadI18nResources(): Resource {
  const resources: Resource = Object.fromEntries(
    LOCALES.map((locale) => [locale, {}])
  );
  const errors = { en: enErrors, zh: zhErrors, ru: ruErrors };
  for (const locale of LOCALES) resources[locale].apiErrors = errors[locale];

  for (const [path, module] of Object.entries(dictionaryModules)) {
    const match = path.match(/\/dic\/([^/]+)\/(zh|en|ru)\.json$/);
    if (!match) continue;
    const [, namespace, locale] = match as [string, string, Locale];
    resources[locale][namespace] = module.default;
  }

  for (const locale of LOCALES) {
    for (const namespace of I18N_NAMESPACES) {
      if (!resources[locale][namespace]) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_I18N_DICTIONARY_MISSING);
      }
    }
  }

  return resources;
}
