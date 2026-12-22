import type { ReactNode } from "react";
import { cn } from "../../lib/utils";

export function ClientPage({
  title,
  description,
  action,
  children
}: {
  title: string;
  description?: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="client-page">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="min-w-0">
          <h1 className="truncate text-xl font-semibold tracking-normal text-foreground">{title}</h1>
          {description ? <p className="mt-1 max-w-3xl text-sm text-muted-foreground">{description}</p> : null}
        </div>
        {action ? <div className="flex shrink-0 flex-wrap items-center gap-2">{action}</div> : null}
      </div>
      {children}
    </div>
  );
}

export function ClientSurface({
  title,
  description,
  action,
  children,
  className
}: {
  title?: string;
  description?: string;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={cn("client-surface min-w-0 overflow-hidden rounded-lg border border-border/70 bg-card/90 shadow-sm backdrop-blur", className)}>
      {title || description || action ? (
        <div className="flex min-h-14 flex-col items-stretch gap-3 border-b border-border/70 px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0">
            {title ? <h2 className="break-words text-sm font-semibold sm:truncate">{title}</h2> : null}
            {description ? <p className="mt-0.5 break-words text-xs text-muted-foreground sm:truncate">{description}</p> : null}
          </div>
          {action ? <div className="flex flex-wrap items-center gap-2 sm:justify-end">{action}</div> : null}
        </div>
      ) : null}
      {children}
    </section>
  );
}

export function ClientToolbar({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className={cn("flex flex-wrap items-center gap-2 border-b border-border/70 px-4 py-3", className)}>
      {children}
    </div>
  );
}

export function ClientEmptyState({
  title,
  description,
  action
}: {
  title: string;
  description?: string;
  action?: ReactNode;
}) {
  return (
    <div className="grid min-h-44 place-items-center bg-background/20 px-4 py-8 text-center">
      <div className="max-w-md">
        <div className="text-sm font-medium text-foreground">{title}</div>
        {description ? <p className="mt-1 text-sm text-muted-foreground">{description}</p> : null}
        {action ? <div className="mt-4 flex justify-center">{action}</div> : null}
      </div>
    </div>
  );
}

export function InlineStat({
  label,
  value,
  className
}: {
  label: string;
  value: string;
  className?: string;
}) {
  return (
    <div className={cn("flex min-w-0 items-center gap-1.5 rounded-md border border-border/70 bg-background/70 px-2.5 py-1.5 text-xs", className)}>
      <span className="shrink-0 text-muted-foreground">{label}</span>
      <span className="truncate font-medium text-foreground">{value}</span>
    </div>
  );
}
