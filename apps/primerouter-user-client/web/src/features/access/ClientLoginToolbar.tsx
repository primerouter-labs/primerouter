import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getClientBuild, type ClientUpdateSnapshot } from "../../shared/api/client";
import { clientErrorPresentation } from "../../shared/api/errors";
import { LanguageSelect } from "../../shared/ui/LanguageSelect";
import { ClientUpdateTrigger } from "../update/ClientUpdateDialog";
import { Badge } from "../../components/ui/badge";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "../../components/ui/dialog";

export function ClientLoginToolbar() {
  const { t } = useTranslation("app");
  const [build, setBuild] = useState<ClientUpdateSnapshot["build"] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    void getClientBuild().then(setBuild).catch(cause => setError(clientErrorPresentation(cause).title));
  }, []);
  return <>
    {build ? <ClientUpdateTrigger status={null} version={build.version} onClick={() => setOpen(true)} /> : null}
    {error ? <span role="alert" className="max-w-56 text-xs text-destructive">{error}</span> : null}
    <LanguageSelect className="h-8 w-auto gap-1.5 px-2.5 text-xs" />
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="w-[min(32rem,calc(100vw-2rem))] max-w-none gap-0" closeLabel={t("common.close")}>
        <DialogHeader><DialogTitle>{t("settings.currentVersionTitle")}</DialogTitle><DialogDescription>{t("login.versionDescription")}</DialogDescription></DialogHeader>
        {build ? <div className="px-5 py-7 text-center">
          <div className="text-4xl font-semibold tabular-nums">v{build.version}</div>
          <div className="mt-3 flex flex-wrap justify-center gap-1.5">
            <Badge variant="secondary">{t(`settings.distribution.${build.distributionKind}`)}</Badge>
            <Badge variant="secondary">{build.targetOs} / {build.targetArch}</Badge>
          </div>
        </div> : null}
      </DialogContent>
    </Dialog>
  </>;
}
