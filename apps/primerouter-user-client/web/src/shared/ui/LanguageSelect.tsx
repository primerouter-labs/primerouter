import { Check, Languages } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger
} from "../../components/ui/dropdown-menu";
import { cn } from "../../lib/utils";
import { normalizeLocale, type Locale } from "../../constants/locale";

const LANGUAGES: Array<{ code: Locale; flag: string; labelKey: string }> = [
  { code: "zh", flag: "cn", labelKey: "language.zh" },
  { code: "en", flag: "us", labelKey: "language.en" },
  { code: "ru", flag: "ru", labelKey: "language.ru" }
];

export function LanguageSelect({ compact = false, className }: { compact?: boolean; className?: string }) {
  const { t, i18n } = useTranslation("app");
  const locale = normalizeLocale(i18n.resolvedLanguage);
  const activeLanguage = LANGUAGES.find((language) => language.code === locale) ?? LANGUAGES[0];

  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button
          aria-label={t("language.label")}
          title={`${t("language.label")}: ${t(activeLanguage.labelKey)}`}
          className={cn(
            "min-w-0 max-w-full overflow-hidden",
            compact ? "size-8 shrink-0 p-0" : "h-10 w-full gap-2 px-3",
            className
          )}
          variant={compact ? "ghost" : "outline"}
        >
          <Languages className="size-4" />
          {!compact ? <img
            src={`/flags/1x1/${activeLanguage.flag}.svg`}
            alt={t(activeLanguage.labelKey)}
            width={16}
            height={16}
            className="size-4 rounded-sm object-cover"
          /> : null}
          {!compact ? <span className="min-w-0 max-w-28 truncate text-sm">
            {t(activeLanguage.labelKey)}
          </span> : null}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-44">
        {LANGUAGES.map((language) => (
          <DropdownMenuItem
            key={language.code}
            className="gap-2"
            onClick={() => void i18n.changeLanguage(language.code)}
          >
            <img
              src={`/flags/1x1/${language.flag}.svg`}
              alt={t(language.labelKey)}
              width={16}
              height={16}
              className="size-4 rounded-sm object-cover"
            />
            <span className="flex-1">{t(language.labelKey)}</span>
            {locale === language.code ? <Check className="size-4" /> : null}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
