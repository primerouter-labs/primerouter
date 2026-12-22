import { useEffect, useRef, useState, type MouseEvent, type PointerEvent } from "react";
import { Check, Copy } from "lucide-react";
import { cn } from "../../lib/utils";

type CopyTextButtonProps = {
  text: string;
  copyLabel: string;
  copiedLabel: string;
  className?: string;
  showLabel?: boolean;
};

async function copyStringToClipboard(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to legacy textarea copy.
    }
  }
  if (typeof document === "undefined") return false;
  try {
    const textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.opacity = "0";
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(textarea);
    return ok;
  } catch {
    return false;
  }
}

export function CopyTextButton({
  text,
  copyLabel,
  copiedLabel,
  className,
  showLabel = false
}: CopyTextButtonProps) {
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
    event.stopPropagation();
  }

  async function handleCopy(event: MouseEvent<HTMLButtonElement>) {
    event.preventDefault();
    event.stopPropagation();
    const ok = await copyStringToClipboard(text);
    if (!ok) return;
    setCopied(true);
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
    }
    timerRef.current = window.setTimeout(() => {
      setCopied(false);
      timerRef.current = null;
    }, 1600);
  }

  const label = copied ? copiedLabel : copyLabel;

  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onPointerDown={stopEvent}
      onMouseDown={stopEvent}
      onClick={(event) => void handleCopy(event)}
      className={cn(
        "inline-flex shrink-0 items-center justify-center gap-1 rounded text-[11px] font-medium text-muted-foreground transition-colors",
        showLabel ? "h-6 px-1.5" : "size-6",
        "hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
        copied && "text-emerald-600 hover:text-emerald-600 dark:text-emerald-400 dark:hover:text-emerald-400",
        className
      )}
    >
      {copied ? <Check className="size-3" /> : <Copy className="size-3" />}
      {showLabel ? <span>{label}</span> : null}
    </button>
  );
}
