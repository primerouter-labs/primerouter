import type { ReactNode } from "react";
import { cn } from "../../lib/utils";

type AccountOverviewTileProps = {
  icon: ReactNode;
  label: string;
  value: string;
  detail: string;
  tone?: "neutral" | "success" | "warning";
};

export function AccountOverviewTile({
  icon,
  label,
  value,
  detail,
  tone = "neutral"
}: AccountOverviewTileProps) {
  return (
    <div className="grid min-h-24 grid-cols-[auto_minmax(0,1fr)] gap-3 rounded-md border bg-card p-3.5 shadow-sm">
      <div
        className={cn(
          "flex size-10 items-center justify-center rounded-md border shadow-sm",
          tone === "success"
            ? "border-emerald-300 bg-emerald-50 text-emerald-700"
            : tone === "warning"
              ? "border-amber-300 bg-amber-50 text-amber-700"
              : "border-border bg-secondary text-secondary-foreground"
        )}
      >
        {icon}
      </div>
      <div className="min-w-0">
        <div className="truncate text-xs font-medium text-muted-foreground">{label}</div>
        <div className="mt-1.5 text-2xl font-semibold leading-none text-foreground">{value}</div>
        <div className="mt-1.5 truncate text-xs text-muted-foreground">{detail}</div>
      </div>
    </div>
  );
}
