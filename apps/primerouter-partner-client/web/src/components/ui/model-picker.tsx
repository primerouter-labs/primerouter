import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Search, X } from "lucide-react";
import { cn } from "../../lib/utils";
import { Button } from "./button";
import { Input } from "./input";
import { Popover, PopoverContent, PopoverTrigger } from "./popover";

export type ModelPickerOption = {
  value: string;
  displayName: string;
  modelId?: string;
  subtitle?: string;
  badge?: string;
  keywords?: string;
};

export type ModelPickerGroup = {
  heading?: string;
  options: ModelPickerOption[];
};

export type ModelPickerProps = {
  value: string;
  onValueChange: (value: string) => void;
  options?: ModelPickerOption[];
  groups?: ModelPickerGroup[];
  allOption?: { value: string; label: string };
  placeholder?: string;
  searchPlaceholder?: string;
  emptyLabel?: string;
  ariaLabel?: string;
  disabled?: boolean;
  align?: "start" | "center" | "end";
  triggerClassName?: string;
  clearable?: boolean;
  clearLabel?: string;
};

export function ModelPicker({
  value,
  onValueChange,
  options,
  groups,
  allOption,
  placeholder,
  searchPlaceholder,
  emptyLabel,
  ariaLabel,
  disabled = false,
  align = "start",
  triggerClassName,
  clearable = false,
  clearLabel,
}: ModelPickerProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const [container, setContainer] = useState<HTMLElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);

  const normalizedGroups = useMemo<ModelPickerGroup[]>(() => {
    if (groups && groups.length > 0) return groups;
    if (options && options.length > 0) return [{ options }];
    return [];
  }, [groups, options]);

  const allFlatOptions = useMemo(
    () => normalizedGroups.flatMap((group) => group.options),
    [normalizedGroups]
  );

  const selected = useMemo(() => {
    if (allOption && value === allOption.value) {
      return { value: allOption.value, displayName: allOption.label, modelId: undefined };
    }
    return allFlatOptions.find((item) => item.value === value) ?? null;
  }, [allFlatOptions, allOption, value]);

  const keyword = query.trim().toLowerCase();

  const matchesOption = (item: ModelPickerOption) => {
    if (!keyword) return true;
    const haystack = [item.displayName, item.modelId ?? "", item.subtitle ?? "", item.keywords ?? ""]
      .join(" ")
      .toLowerCase();
    return haystack.includes(keyword);
  };

  const showAllOption = Boolean(
    allOption && (!keyword || allOption.label.toLowerCase().includes(keyword))
  );

  const filteredGroups = useMemo(
    () =>
      normalizedGroups
        .map((group) => ({
          ...group,
          options: group.options.filter(matchesOption),
        }))
        .filter((group) => group.options.length > 0),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [normalizedGroups, keyword]
  );

  const flatSelectableValues = useMemo(() => {
    const list: string[] = [];
    if (showAllOption && allOption) list.push(allOption.value);
    for (const group of filteredGroups) {
      for (const option of group.options) {
        list.push(option.value);
      }
    }
    return list;
  }, [allOption, filteredGroups, showAllOption]);

  useEffect(() => {
    if (!open) return;
    const selectedIdx = flatSelectableValues.indexOf(value);
    setActiveIndex(selectedIdx >= 0 ? selectedIdx : 0);
    const frame = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    setActiveIndex(0);
  }, [keyword, open]);

  useEffect(() => {
    if (!open) return;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-picker-index="${activeIndex}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [activeIndex, open]);

  function select(nextValue: string) {
    onValueChange(nextValue);
    setOpen(false);
    setQuery("");
  }

  let runningIndex = 0;

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        if (disabled) return;
        setOpen(next);
        if (!next) setQuery("");
      }}
    >
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          role="combobox"
          aria-expanded={open}
          aria-label={ariaLabel}
          disabled={disabled}
          title={selected?.modelId || selected?.displayName || undefined}
          onClick={(event) => {
            setContainer(event.currentTarget.closest<HTMLElement>('[role="dialog"]'));
          }}
          className={cn(
            "h-9 w-full min-w-0 justify-between gap-2 px-3 text-left text-xs font-normal",
            triggerClassName
          )}
        >
          <span className={cn("truncate", !selected && "text-muted-foreground")}>
            {selected ? selected.displayName : placeholder}
          </span>
          <ChevronDown className="size-3.5 shrink-0 text-muted-foreground opacity-70" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        container={container}
        align={align}
        collisionPadding={12}
        className="flex max-h-[21rem] w-[max(18rem,var(--popover-trigger-width))] max-w-[calc(100vw-1.5rem)] flex-col overflow-hidden p-0"
      >
        <div className="relative shrink-0 border-b border-border/70 p-2">
          <Search className="pointer-events-none absolute left-4 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input
            ref={inputRef}
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={searchPlaceholder}
            aria-label={searchPlaceholder}
            className="h-8 pl-7 text-xs"
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) return;
              if (event.key === "ArrowDown") {
                event.preventDefault();
                if (flatSelectableValues.length > 0) {
                  setActiveIndex((idx) => (idx + 1) % flatSelectableValues.length);
                }
              } else if (event.key === "ArrowUp") {
                event.preventDefault();
                if (flatSelectableValues.length > 0) {
                  setActiveIndex((idx) => (idx - 1 + flatSelectableValues.length) % flatSelectableValues.length);
                }
              } else if (event.key === "Enter") {
                event.preventDefault();
                const target = flatSelectableValues[activeIndex] ?? (flatSelectableValues.length === 1 ? flatSelectableValues[0] : undefined);
                if (target !== undefined) select(target);
              }
            }}
          />
        </div>
        <div
          ref={listRef}
          role="listbox"
          className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-1"
        >
          {flatSelectableValues.length === 0 ? (
            <p className="px-3 py-5 text-center text-xs text-muted-foreground">{emptyLabel}</p>
          ) : null}
          {showAllOption && allOption
            ? (() => {
                const idx = runningIndex++;
                const isSelected = value === allOption.value;
                const isActive = activeIndex === idx;
                return (
                  <button
                    key={allOption.value}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    data-picker-index={idx}
                    onMouseEnter={() => setActiveIndex(idx)}
                    onClick={() => select(allOption.value)}
                    className={cn(
                      "flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-2 text-left text-xs transition-colors",
                      isSelected
                        ? "bg-primary/10 text-foreground"
                        : isActive
                          ? "bg-accent text-accent-foreground"
                          : "hover:bg-accent"
                    )}
                  >
                    <span className="truncate font-medium">{allOption.label}</span>
                    {isSelected ? <Check className="size-3.5 shrink-0 text-primary" /> : null}
                  </button>
                );
              })()
            : null}
          {filteredGroups.map((group, groupIdx) => (
            <div key={group.heading ?? `group-${groupIdx}`} className={cn(groupIdx > 0 || showAllOption ? "mt-1 border-t border-border/50 pt-1" : "")}>
              {group.heading ? (
                <div className="px-2.5 py-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">
                  {group.heading}
                </div>
              ) : null}
              {group.options.map((option) => {
                const idx = runningIndex++;
                const isSelected = value === option.value;
                const isActive = activeIndex === idx;
                const showModelId = Boolean(option.modelId && option.modelId !== option.displayName);
                const isRawIdOnly = Boolean(option.modelId && !showModelId);
                const showSubline = showModelId || Boolean(option.subtitle);
                return (
                  <button
                    key={option.value}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    data-picker-index={idx}
                    onMouseEnter={() => setActiveIndex(idx)}
                    onClick={() => select(option.value)}
                    className={cn(
                      "flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left transition-colors",
                      isSelected
                        ? "bg-primary/10 text-foreground"
                        : isActive
                          ? "bg-accent text-accent-foreground"
                          : "hover:bg-accent"
                    )}
                  >
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span
                        className={cn(
                          "truncate font-medium leading-tight",
                          isRawIdOnly ? "font-mono text-[12px] text-muted-foreground" : "text-[13px]"
                        )}
                      >
                        {option.displayName}
                      </span>
                      {showSubline ? (
                        <span className="flex flex-wrap items-center gap-x-1 text-[11px] leading-4 text-muted-foreground">
                          {showModelId ? (
                            <code className="truncate font-mono">{option.modelId}</code>
                          ) : null}
                          {option.subtitle ? (
                            <span className="truncate">
                              {showModelId ? `· ${option.subtitle}` : option.subtitle}
                            </span>
                          ) : null}
                        </span>
                      ) : null}
                    </span>
                    <span className="flex shrink-0 items-center gap-1.5">
                      {option.badge ? (
                        <span className="rounded bg-muted px-1.5 py-0.5 text-[10px] font-medium tabular-nums text-muted-foreground">
                          {option.badge}
                        </span>
                      ) : null}
                      {isSelected ? <Check className="size-3.5 shrink-0 text-primary" /> : null}
                    </span>
                  </button>
                );
              })}
            </div>
          ))}
        </div>
        {clearable && selected && (!allOption || value !== allOption.value) ? (
          <div className="shrink-0 border-t border-border/70 p-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-7 w-full justify-start gap-1.5 px-2 text-xs text-muted-foreground"
              onClick={() => select(allOption ? allOption.value : "")}
            >
              <X className="size-3.5" />
              {clearLabel}
            </Button>
          </div>
        ) : null}
      </PopoverContent>
    </Popover>
  );
}
