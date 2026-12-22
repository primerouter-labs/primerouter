import { Globe } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import type { Translate } from "../../domain/llm-provider";
import { cn } from "../../lib/utils";

export function OutboundDomainNotice({
  domains,
  t,
  compact = false,
  className
}: {
  domains: readonly string[];
  t: Translate;
  compact?: boolean;
  className?: string;
}) {
  if (!domains.length) return null;

  if (compact) {
    return (
      <div className={cn("flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground", className)}>
        <Globe className="size-3.5 shrink-0" aria-hidden="true" />
        <span>{t("upload:allowedOutboundDomains")}:</span>
        {domains.map((domain) => (
          <Badge key={domain} tone="neutral" className="font-mono text-[11px] font-normal">
            {domain}
          </Badge>
        ))}
      </div>
    );
  }

  return (
    <div
      className={cn(
        "grid gap-2 rounded-md border border-border/80 bg-muted/25 px-3.5 py-2.5",
        className
      )}
    >
      <div className="flex flex-wrap items-center gap-1.5 text-xs font-medium text-foreground">
        <Globe className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span>{t("upload:allowedOutboundDomains")}</span>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {domains.map((domain) => (
          <Badge key={domain} tone="neutral" className="font-mono text-[11px] font-normal">
            {domain}
          </Badge>
        ))}
      </div>
      <p className="text-xs leading-5 text-muted-foreground">
        {t("upload:allowedOutboundDomainsHint")}
      </p>
    </div>
  );
}
