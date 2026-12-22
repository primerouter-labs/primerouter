import { gatewayProtocolGroups, gatewayRootUrls } from "../lib/format";
import { useTranslation } from "react-i18next";

export function GatewayUrlTooltip({ bindAddr }: { bindAddr?: string }) {
  const { t } = useTranslation("app");
  const rootUrls = gatewayRootUrls(bindAddr);
  const protocolGroups = gatewayProtocolGroups(bindAddr);

  return (
    <div className="grid max-h-[28rem] gap-3 overflow-y-auto pr-1">
      <div>
        <div className="mb-1 font-medium text-popover-foreground">{t("gateway.root")}</div>
        <div className="grid gap-1">
          {rootUrls.map((item) => (
            <UrlLine key={`${item.label}-${item.url}`} label={item.label} url={item.url} />
          ))}
        </div>
      </div>

      {protocolGroups.map((group) => (
        <div key={group.title} className="border-t border-border pt-2">
          <div className="mb-1 font-medium text-popover-foreground">{group.title}</div>
          <div className="grid gap-1">
            {group.endpoints.map((item) => (
              <UrlLine
                key={`${group.title}-${item.label}-${item.url}`}
                label={item.method ? `${item.method} · ${item.label}` : item.label}
                url={item.url}
              />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

function UrlLine({ label, url }: { label: string; url: string }) {
  return (
    <div className="grid gap-0.5">
      <div className="text-[11px] text-muted-foreground">{label}</div>
      <div className="break-all font-mono text-xs text-popover-foreground">{url}</div>
    </div>
  );
}
