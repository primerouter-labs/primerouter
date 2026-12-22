import lightMark from "../../assets/brand/primerouter-mark-light.png";
import darkMark from "../../assets/brand/primerouter-mark-dark.png";
import { cn } from "../../lib/utils";

export function PrimeRouterMark({ className, variant = "auto" }: { className?: string; variant?: "auto" | "dark" }) {
  return (
    <span className={cn("inline-block size-9 shrink-0", className)} aria-hidden="true">
      {variant === "auto" ? <img src={lightMark} width={384} height={384} alt="" className="block size-full object-contain dark:hidden" /> : null}
      <img src={darkMark} width={384} height={384} alt="" className={cn("size-full object-contain", variant === "dark" ? "block" : "hidden dark:block")} />
    </span>
  );
}
