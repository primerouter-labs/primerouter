import i18n from "i18next";
import LanguageDetector from "i18next-browser-languagedetector";
import { initReactI18next } from "react-i18next";
import {
  DEFAULT_LOCALE,
  LOCALE_COOKIE_NAME,
  LOCALES,
  normalizeLocale
} from "./constants/locale";
import { I18N_NAMESPACES, loadI18nResources } from "./i18n/resources";

const languageDetector = new LanguageDetector();
languageDetector.addDetector({
  name: "systemLocale",
  lookup() {
    const locale = (window as Window & { __PRIMEROUTER_SYSTEM_LOCALE__?: string | null })
      .__PRIMEROUTER_SYSTEM_LOCALE__;
    return locale ? normalizeLocale(locale) : undefined;
  }
});

function syncDocumentLanguage(language?: string) {
  document.documentElement.lang = normalizeLocale(language);
}

export const i18nReady = i18n
  .use(languageDetector)
  .use(initReactI18next)
  .init({
    resources: loadI18nResources(),
    defaultNS: "app",
    fallbackNS: "common",
    ns: [...I18N_NAMESPACES],
    fallbackLng: DEFAULT_LOCALE,
    supportedLngs: [...LOCALES],
    load: "languageOnly",
    interpolation: {
      escapeValue: false
    },
    detection: {
      order: ["localStorage", "cookie", "systemLocale", "navigator"],
      caches: ["localStorage", "cookie"],
      lookupLocalStorage: LOCALE_COOKIE_NAME,
      lookupCookie: LOCALE_COOKIE_NAME,
      cookieMinutes: 525_600,
      cookieOptions: { path: "/", sameSite: "lax" }
    }
  })
  .then(() => {
    syncDocumentLanguage(i18n.resolvedLanguage);
    i18n.on("languageChanged", syncDocumentLanguage);
  });

export default i18n;
