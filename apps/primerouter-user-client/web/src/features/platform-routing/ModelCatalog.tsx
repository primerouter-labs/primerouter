import type { ReactNode } from "react";
import { Building2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import { cn } from "../../lib/utils";
import type { ModelGroup } from "./policy";

export function Segment({ active, onClick, children }: { active: boolean; onClick: () => void; children: ReactNode }) {
  return <button type="button" aria-pressed={active} onClick={onClick} className={cn(
    "flex h-7 items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium focus-visible:outline-2 focus-visible:outline-ring",
    active ? "bg-background text-foreground shadow-xs" : "text-muted-foreground hover:bg-background/50 hover:text-foreground",
  )}>{children}</button>;
}

export function CatalogFilter({ active, name, count, onClick, icon = <Building2 className="size-3.5" /> }: {
  active: boolean; name: string; count: number; onClick: () => void; icon?: ReactNode;
}) {
  return <button type="button" aria-pressed={active} onClick={onClick} className={cn(
    "flex h-8 items-center gap-1.5 whitespace-nowrap rounded-md border px-2.5 text-xs font-medium focus-visible:outline-2 focus-visible:outline-ring",
    active ? "border-primary/35 bg-primary/10" : "border-transparent text-muted-foreground hover:bg-muted/55 hover:text-foreground",
  )}>{icon}{name}<span className="text-[10px] tabular-nums text-muted-foreground">{count}</span></button>;
}

export function CatalogCard({ group, children, selected, choice, titleAction, leading, className }: {
  group: Pick<ModelGroup, "displayName" | "model">;
  children: ReactNode;
  selected?: boolean;
  choice?: ReactNode;
  titleAction?: ReactNode;
  leading?: ReactNode;
  className?: string;
}) {
  const title = <span className={cn("min-w-0 font-semibold leading-5 [overflow-wrap:anywhere]", leading ? "text-[15px]" : "text-xs")}>
    {group.displayName}
  </span>;
  return (
    <article className={cn("flex min-w-0 flex-col gap-1 rounded-lg border p-3",
      selected ? "border-primary/35 bg-primary/[.05]" : "bg-background", className)}>
      <div className="flex min-w-0 items-start gap-2.5">
        {leading}
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <div className="flex min-w-0 items-start justify-between gap-1.5">
            {choice ? <label className="flex min-w-0 cursor-pointer items-start gap-2">{choice}{title}</label> : title}
            {titleAction}
          </div>
          <ModelIdCopy modelId={group.model} className={cn(choice && "pl-6", leading && "[&_code]:text-xs")} />
        </div>
      </div>
      {children}
    </article>
  );
}

export function InputCapacity({ tokens }: { tokens: number | null }) {
  const { t, i18n } = useTranslation("app");
  return <>{tokens ? t("localKeys.maximumInputTokens", { tokens: tokens.toLocaleString(i18n.resolvedLanguage) }) : t("platformRouting.noCapacity")}</>;
}
