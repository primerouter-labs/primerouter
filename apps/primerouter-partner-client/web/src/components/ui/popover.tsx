import * as React from "react";
import { createPortal } from "react-dom";
import { Slot } from "@radix-ui/react-slot";
import { cn } from "../../lib/utils";

type PopoverContextValue = {
  open: boolean;
  setOpen: (next: boolean) => void;
  triggerRef: React.RefObject<HTMLElement | null>;
  contentRef: React.RefObject<HTMLDivElement | null>;
  contentId: string;
};

const PopoverContext = React.createContext<PopoverContextValue | null>(null);

function usePopoverContext(componentName: string): PopoverContextValue {
  const context = React.useContext(PopoverContext);
  if (!context) {
    throw new Error(`${componentName} must be used within a Popover`);
  }
  return context;
}

function mergeRefs<T>(...refs: Array<React.Ref<T> | undefined>): React.RefCallback<T> {
  return (node) => {
    for (const ref of refs) {
      if (!ref) continue;
      if (typeof ref === "function") {
        ref(node);
      } else {
        (ref as { current: T | null }).current = node;
      }
    }
  };
}

type PopoverProps = {
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  children: React.ReactNode;
};

export function Popover({
  open: controlledOpen,
  defaultOpen = false,
  onOpenChange,
  children
}: PopoverProps) {
  const [uncontrolledOpen, setUncontrolledOpen] = React.useState(defaultOpen);
  const triggerRef = React.useRef<HTMLElement | null>(null);
  const contentRef = React.useRef<HTMLDivElement | null>(null);
  const contentId = React.useId();

  const open = controlledOpen !== undefined ? controlledOpen : uncontrolledOpen;
  const setOpen = React.useCallback(
    (next: boolean) => {
      if (controlledOpen === undefined) {
        setUncontrolledOpen(next);
      }
      onOpenChange?.(next);
    },
    [controlledOpen, onOpenChange]
  );

  const value = React.useMemo(
    () => ({ open, setOpen, triggerRef, contentRef, contentId }),
    [open, setOpen, contentId]
  );

  return <PopoverContext.Provider value={value}>{children}</PopoverContext.Provider>;
}

type PopoverTriggerProps = React.ButtonHTMLAttributes<HTMLButtonElement> & {
  asChild?: boolean;
};

export const PopoverTrigger = React.forwardRef<HTMLElement, PopoverTriggerProps>(
  ({ asChild = false, onClick, type = "button", ...props }, ref) => {
    const { open, setOpen, triggerRef, contentId } = usePopoverContext("PopoverTrigger");
    const combinedRef = mergeRefs<HTMLElement>(ref, triggerRef);
    const handleClick = (event: React.MouseEvent<HTMLElement>) => {
      onClick?.(event as React.MouseEvent<HTMLButtonElement>);
      if (!event.defaultPrevented) {
        setOpen(!open);
      }
    };

    if (asChild) {
      return (
        <Slot
          ref={combinedRef}
          aria-expanded={open}
          aria-haspopup="dialog"
          aria-controls={open ? contentId : undefined}
          data-state={open ? "open" : "closed"}
          onClick={handleClick}
          {...(props as React.HTMLAttributes<HTMLElement>)}
        />
      );
    }

    return (
      <button
        ref={combinedRef}
        type={type}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-controls={open ? contentId : undefined}
        data-state={open ? "open" : "closed"}
        onClick={handleClick}
        {...props}
      />
    );
  }
);
PopoverTrigger.displayName = "PopoverTrigger";

type PopoverCloseProps = React.ButtonHTMLAttributes<HTMLButtonElement> & {
  asChild?: boolean;
};

export const PopoverClose = React.forwardRef<HTMLElement, PopoverCloseProps>(
  ({ asChild = false, onClick, type = "button", ...props }, ref) => {
    const { setOpen } = usePopoverContext("PopoverClose");
    const handleClick = (event: React.MouseEvent<HTMLElement>) => {
      onClick?.(event as React.MouseEvent<HTMLButtonElement>);
      if (!event.defaultPrevented) {
        setOpen(false);
      }
    };

    if (asChild) {
      return (
        <Slot
          ref={ref}
          onClick={handleClick}
          {...(props as React.HTMLAttributes<HTMLElement>)}
        />
      );
    }

    return (
      <button
        ref={ref as React.Ref<HTMLButtonElement>}
        type={type}
        onClick={handleClick}
        {...props}
      />
    );
  }
);
PopoverClose.displayName = "PopoverClose";

type PopoverSide = "top" | "bottom" | "left" | "right";
type PopoverAlign = "start" | "center" | "end";

type PopoverContentProps = React.HTMLAttributes<HTMLDivElement> & {
  side?: PopoverSide;
  align?: PopoverAlign;
  sideOffset?: number;
  collisionPadding?: number;
  container?: HTMLElement | null;
};

function computePopoverPosition(
  triggerRect: DOMRect,
  contentRect: DOMRect,
  side: PopoverSide,
  align: PopoverAlign,
  sideOffset: number,
  padding: number
) {
  const viewportWidth = window.innerWidth;
  const viewportHeight = window.innerHeight;

  let resolvedSide = side;
  if (side === "top") {
    const spaceAbove = triggerRect.top - sideOffset - padding;
    const spaceBelow = viewportHeight - triggerRect.bottom - sideOffset - padding;
    if (contentRect.height > spaceAbove && spaceBelow > spaceAbove) {
      resolvedSide = "bottom";
    }
  } else if (side === "bottom") {
    const spaceBelow = viewportHeight - triggerRect.bottom - sideOffset - padding;
    const spaceAbove = triggerRect.top - sideOffset - padding;
    if (contentRect.height > spaceBelow && spaceAbove > spaceBelow) {
      resolvedSide = "top";
    }
  } else if (side === "left") {
    const spaceLeft = triggerRect.left - sideOffset - padding;
    const spaceRight = viewportWidth - triggerRect.right - sideOffset - padding;
    if (contentRect.width > spaceLeft && spaceRight > spaceLeft) {
      resolvedSide = "right";
    }
  } else if (side === "right") {
    const spaceRight = viewportWidth - triggerRect.right - sideOffset - padding;
    const spaceLeft = triggerRect.left - sideOffset - padding;
    if (contentRect.width > spaceRight && spaceLeft > spaceRight) {
      resolvedSide = "left";
    }
  }

  let top = 0;
  let left = 0;

  if (resolvedSide === "top" || resolvedSide === "bottom") {
    top = resolvedSide === "top"
      ? triggerRect.top - contentRect.height - sideOffset
      : triggerRect.bottom + sideOffset;
    if (align === "start") {
      left = triggerRect.left;
    } else if (align === "end") {
      left = triggerRect.right - contentRect.width;
    } else {
      left = triggerRect.left + (triggerRect.width - contentRect.width) / 2;
    }
  } else {
    left = resolvedSide === "left"
      ? triggerRect.left - contentRect.width - sideOffset
      : triggerRect.right + sideOffset;
    if (align === "start") {
      top = triggerRect.top;
    } else if (align === "end") {
      top = triggerRect.bottom - contentRect.height;
    } else {
      top = triggerRect.top + (triggerRect.height - contentRect.height) / 2;
    }
  }

  const maxLeft = Math.max(padding, viewportWidth - padding - contentRect.width);
  const maxTop = Math.max(padding, viewportHeight - padding - contentRect.height);

  return {
    left: Math.round(Math.min(Math.max(padding, left), maxLeft)),
    top: Math.round(Math.min(Math.max(padding, top), maxTop)),
    resolvedSide
  };
}

export const PopoverContent = React.forwardRef<HTMLDivElement, PopoverContentProps>(
  (
    {
      className,
      side = "bottom",
      align = "start",
      sideOffset = 6,
      collisionPadding = 12,
      container,
      style,
      onClick,
      children,
      ...props
    },
    ref
  ) => {
    const { open, setOpen, triggerRef, contentRef, contentId } = usePopoverContext("PopoverContent");
    const [position, setPosition] = React.useState<{
      left: number;
      top: number;
      triggerWidth: number;
      resolvedSide: PopoverSide;
      ready: boolean;
    }>({ left: 0, top: 0, triggerWidth: 0, resolvedSide: side, ready: false });

    const updatePosition = React.useCallback(() => {
      const triggerEl = triggerRef.current;
      const contentEl = contentRef.current;
      if (!triggerEl || !contentEl) return;
      const triggerRect = triggerEl.getBoundingClientRect();
      const next = computePopoverPosition(
        triggerRect,
        contentEl.getBoundingClientRect(),
        side,
        align,
        sideOffset,
        collisionPadding
      );
      setPosition((current) =>
        current.ready
        && current.left === next.left
        && current.top === next.top
        && current.triggerWidth === triggerRect.width
        && current.resolvedSide === next.resolvedSide
          ? current
          : { ...next, triggerWidth: triggerRect.width, ready: true }
      );
    }, [align, collisionPadding, contentRef, side, sideOffset, triggerRef]);

    React.useLayoutEffect(() => {
      if (!open) {
        setPosition((current) => (current.ready ? { ...current, ready: false } : current));
        return;
      }
      updatePosition();
      const contentEl = contentRef.current;
      const observer = typeof ResizeObserver !== "undefined" && contentEl
        ? new ResizeObserver(() => updatePosition())
        : null;
      if (observer && contentEl) {
        observer.observe(contentEl);
      }

      const handleResize = () => updatePosition();
      const handleScroll = (event: Event) => {
        const target = event.target as Node | null;
        if (target && contentRef.current?.contains(target)) {
          return;
        }
        updatePosition();
      };

      window.addEventListener("resize", handleResize);
      window.addEventListener("scroll", handleScroll, true);
      return () => {
        observer?.disconnect();
        window.removeEventListener("resize", handleResize);
        window.removeEventListener("scroll", handleScroll, true);
      };
    }, [open, updatePosition, contentRef]);

    React.useEffect(() => {
      if (!open) return;

      const handlePointerDown = (event: PointerEvent) => {
        const target = event.target as Node | null;
        if (
          target
          && (contentRef.current?.contains(target) || triggerRef.current?.contains(target))
        ) {
          return;
        }
        setOpen(false);
      };

      const handleKeyDown = (event: KeyboardEvent) => {
        if (event.key === "Escape" && !event.isComposing) {
          event.preventDefault();
          event.stopPropagation();
          setOpen(false);
          triggerRef.current?.focus();
        }
      };

      document.addEventListener("pointerdown", handlePointerDown, true);
      window.addEventListener("keydown", handleKeyDown, true);
      return () => {
        document.removeEventListener("pointerdown", handlePointerDown, true);
        window.removeEventListener("keydown", handleKeyDown, true);
      };
    }, [open, setOpen, contentRef, triggerRef]);

    if (!open || typeof document === "undefined") {
      return null;
    }

    return createPortal(
      <div
        ref={mergeRefs(ref, contentRef)}
        id={contentId}
        role="dialog"
        tabIndex={-1}
        data-state="open"
        data-side={position.resolvedSide}
        onClick={(event) => {
          event.stopPropagation();
          onClick?.(event);
        }}
        style={{
          position: "fixed",
          left: position.left,
          top: position.top,
          visibility: position.ready ? "visible" : "hidden",
          "--popover-trigger-width": `${position.triggerWidth}px`,
          ...style
        } as React.CSSProperties}
        className={cn(
          "z-[110] max-w-[calc(100vw-1.5rem)] select-text rounded-md border bg-popover text-xs leading-5 text-popover-foreground shadow-lg outline-none",
          className
        )}
        {...props}
      >
        {children}
      </div>,
      container ?? document.body
    );
  }
);
PopoverContent.displayName = "PopoverContent";
