import { useTranslation } from "react-i18next";
import type { UserClientInstance } from "../../shared/api/types";
import { USER_CLIENT_INSTANCE_KIND } from "../../shared/constants/domain";

export function UsageClientInfo({ client }: { client?: UserClientInstance | null }) {
  const { t } = useTranslation("usage");
  if (!client) return <span className="text-muted-foreground">{t("unrecorded")}</span>;
  const suffix = client.name.match(/\s*\((Desktop|Client)(?:,\s*(\d+))?\)\s*$/i);
  const name = suffix ? client.name.slice(0, suffix.index).trim() : client.name;
  const kind = client.kind.toUpperCase() === USER_CLIENT_INSTANCE_KIND.DESKTOP ? t("desktop") : client.kind.toUpperCase() === USER_CLIENT_INSTANCE_KIND.GATEWAY ? t("gateway") : client.kind;
  const metadata = [kind, client.os, client.version].filter(Boolean).join(" · ");
  const details = [metadata, suffix?.[2] ? `:${suffix[2]}` : null].filter(Boolean).join(" · ");
  return <div className="min-w-0 space-y-0.5">
    <div className="truncate" title={client.name}>{name}</div>
    <div className="truncate whitespace-nowrap text-xs text-muted-foreground" title={details}>{metadata}</div>
  </div>;
}
