import { cn } from "../../lib/utils";

export function Skeleton({ className }: { className?: string }) {
  return (
    <div
      aria-hidden="true"
      className={cn("max-w-full rounded-md bg-foreground/10 motion-safe:animate-pulse", className)}
    />
  );
}
