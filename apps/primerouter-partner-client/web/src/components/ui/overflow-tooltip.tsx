import { cn } from "../../lib/utils";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "./tooltip";

type OverflowTooltipProps = {
  value: string;
  className?: string;
  contentClassName?: string;
};

export function OverflowTooltip({ value, className, contentClassName }: OverflowTooltipProps) {
  return (
    <TooltipProvider delayDuration={250}>
      <Tooltip>
        <TooltipTrigger asChild>
          <span className={cn("block min-w-0 truncate", className)}>{value}</span>
        </TooltipTrigger>
        <TooltipContent className={cn("whitespace-pre-wrap break-words", contentClassName)}>
          {value}
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}
