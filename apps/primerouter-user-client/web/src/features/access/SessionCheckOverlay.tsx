import { useTranslation } from "react-i18next";

export function SessionCheckOverlay() {
  const { t } = useTranslation("app");

  return (
    <div className="flex min-h-screen items-center justify-center bg-background text-muted-foreground" role="status">
      <span className="sr-only">{t("login.checkingTitle")} {t("login.checkingDescription")}</span>
      <span className="size-6 animate-spin rounded-full border-2 border-current border-t-transparent" />
    </div>
  );
}
