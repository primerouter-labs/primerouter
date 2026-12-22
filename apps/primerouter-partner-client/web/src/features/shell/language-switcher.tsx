import { Check, Languages } from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger
} from "../../components/ui/dropdown-menu";
import { Button } from "../../components/ui/button";
import {
  languageName,
  supportedLanguages,
  type AppLanguage,
  type Translate
} from "../../domain/llm-provider";
import { cn } from "../../lib/utils";
import { useTranslation } from "react-i18next";

type LanguageSwitcherProps = {
  currentLanguage: AppLanguage;
  t: Translate;
  triggerClassName?: string;
  compact?: boolean;
};

export function LanguageSwitcher({
  currentLanguage,
  t,
  triggerClassName,
  compact = false
}: LanguageSwitcherProps) {
  const { i18n } = useTranslation();
  const activeLanguage =
    supportedLanguages.find((language) => language.code === currentLanguage) ??
    supportedLanguages[0];

  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button
          aria-label={t("app:language")}
          title={`${t("app:language")}: ${languageName(activeLanguage.code, t)}`}
          className={cn("min-w-0 max-w-full overflow-hidden", compact ? "size-8 shrink-0 p-0" : "h-10 gap-2 px-3", triggerClassName)}
          variant={compact ? "ghost" : "outline"}
        >
          <Languages className="size-4" />
          {!compact ? <img
            src={`/flags/1x1/${activeLanguage.flag}.svg`}
            alt={languageName(activeLanguage.code, t)}
            width={16}
            height={16}
            className="size-4 rounded-sm object-cover"
          /> : null}
          {!compact ? <span className="min-w-0 max-w-28 truncate text-sm">
            {languageName(activeLanguage.code, t)}
          </span> : null}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-44">
        {supportedLanguages.map((language) => (
          <DropdownMenuItem
            key={language.code}
            className="gap-2"
            onClick={() => void i18n.changeLanguage(language.code)}
          >
            <img
              src={`/flags/1x1/${language.flag}.svg`}
              alt={languageName(language.code, t)}
              width={16}
              height={16}
              className="size-4 rounded-sm object-cover"
            />
            <span className="flex-1">{languageName(language.code, t)}</span>
            {currentLanguage === language.code ? <Check className="size-4" /> : null}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
