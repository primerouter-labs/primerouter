import { Skeleton } from "../../components/ui/skeleton";
import { useTranslation } from "react-i18next";
import { ClientLoginLayout } from "../../components/brand/ClientLoginLayout";
import { ClientLoginToolbar } from "./ClientLoginToolbar";

export function SessionCheckOverlay() {
  const { t } = useTranslation("app");

  return (
    <ClientLoginLayout productName={t("login.productName")} welcome={t("login.welcome")} toolbar={<ClientLoginToolbar />}>
      <div className="client-login-form" role="status">
        <span className="sr-only">{t("login.checkingTitle")} {t("login.checkingDescription")}</span>
        <Skeleton className="h-9 w-64" />
        <Skeleton className="mt-4 h-4 w-11/12" />
        <div className="mt-10 grid gap-2">
          <Skeleton className="h-5 w-24" />
          <Skeleton className="h-12" />
          <Skeleton className="mt-3 h-12 bg-primary/15" />
        </div>
        <div className="mt-7 grid gap-2 border-t pt-5">
          <Skeleton className="h-3" />
          <Skeleton className="h-3 w-3/4" />
        </div>
      </div>
    </ClientLoginLayout>
  );
}
