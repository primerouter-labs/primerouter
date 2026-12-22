import { useEffect, useRef, useState, type MouseEvent, type PointerEvent } from "react";
import { Check, Copy } from "lucide-react";
import { cn } from "../../lib/utils";

type ModelIdCopyProps = {
  modelId: string;
  copyLabel: string;
  copiedLabel: string;
  className?: string;
  codeClassName?: string;
  buttonClassName?: string;
};

export function ModelIdCopy({
  modelId,
  copyLabel,
  copiedLabel,
  className,
  codeClassName,
  buttonClassName
}: ModelIdCopyProps) {
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  function stopEvent(event: MouseEvent | PointerEvent) {
    event.preventDefault();
    event.stopPropagation();
  }

  async function handleCopy(event: MouseEvent<HTMLButtonElement>) {
    stopEvent(event);
    try {
      await navigator.clipboard.writeText(modelId);
      setCopied(true);
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
      timerRef.current = window.setTimeout(() => {
        setCopied(false);
        timerRef.current = null;
      }, 1600);
    } catch (error) {
      console.error("Failed to copy model ID", error);
    }
  }

  const label = copied ? copiedLabel : copyLabel;

  return (
    <span className={cn("inline-flex min-w-0 max-w-full items-center gap-1", className)}>
      <code
        className={cn("min-w-0 truncate font-mono text-[11px] text-muted-foreground", codeClassName)}
        title={modelId}
      >
        {modelId}
      </code>
      <button
        type="button"
        title={label}
        aria-label={label}
        onPointerDown={stopEvent}
        onMouseDown={stopEvent}
        onClick={(event) => void handleCopy(event)}
        className={cn(
          "inline-flex size-5 shrink-0 items-center justify-center rounded text-muted-foreground transition-colors",
          "hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          copied && "text-emerald-600 hover:text-emerald-600 dark:text-emerald-400 dark:hover:text-emerald-400",
          buttonClassName
        )}
      >
        {copied ? <Check className="size-3" /> : <Copy className="size-3" />}
      </button>
    </span>
  );
}
