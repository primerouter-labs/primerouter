import { useMemo, useState } from "react";
import { DndContext, KeyboardSensor, PointerSensor, closestCenter, useSensor, useSensors } from "@dnd-kit/core";
import { SortableContext, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { ArrowDown, ArrowUp, Building2, Eye, GripVertical, ListOrdered, LockKeyhole, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import {
  Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectSeparator, SelectTrigger, SelectValue,
} from "../../components/ui/select";
import { cn } from "../../lib/utils";
import { groupRouteModels, hasModelGroup, type Draft, type ModelGroup, type Route } from "./policy";

const ALL_ROUTES_VALUE = "__all__";
const SUMMARY_VISIBLE_COUNT = 3;

type PreviewModelOption = {
  model: string;
  displayName: string;
  routeCount: number;
};

export function PlatformRoutingOrder({ selected, rules, routeLabel, onMove }: {
  selected: Route[];
  rules: Draft;
  routeLabel: (route: Route) => string;
  onMove: (id: string, target: string) => void;
}) {
  const { t } = useTranslation("app");
  const sensors = useSensors(useSensor(PointerSensor), useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }));
  const [previewModel, setPreviewModel] = useState(ALL_ROUTES_VALUE);
  const [expandedRoutes, setExpandedRoutes] = useState<Record<string, boolean>>({});

  const modelsByRoute = useMemo(() => {
    const map = new Map<string, ModelGroup[]>();
    for (const route of selected) {
      const choice = rules[route.id];
      const groups = choice
        ? groupRouteModels(route.models).filter(group => hasModelGroup(choice, group))
        : [];
      map.set(route.id, groups);
    }
    return map;
  }, [selected, rules]);

  const { contestedModels, singleRouteModels, validModelIds } = useMemo(() => {
    const counts = new Map<string, PreviewModelOption>();
    for (const route of selected) {
      const seen = new Set<string>();
      for (const group of modelsByRoute.get(route.id) ?? []) {
        if (seen.has(group.model)) continue;
        seen.add(group.model);
        const existing = counts.get(group.model);
        if (existing) {
          existing.routeCount += 1;
        } else {
          counts.set(group.model, {
            model: group.model,
            displayName: group.displayName,
            routeCount: 1,
          });
        }
      }
    }
    const all = [...counts.values()];
    const contested = all
      .filter(item => item.routeCount >= 2)
      .sort((left, right) => right.routeCount - left.routeCount
        || left.displayName.localeCompare(right.displayName)
        || left.model.localeCompare(right.model));
    const single = all
      .filter(item => item.routeCount < 2)
      .sort((left, right) => left.displayName.localeCompare(right.displayName)
        || left.model.localeCompare(right.model));
    return {
      contestedModels: contested,
      singleRouteModels: single,
      validModelIds: new Set(all.map(item => item.model)),
    };
  }, [selected, modelsByRoute]);

  const activePreviewModel = previewModel !== ALL_ROUTES_VALUE && validModelIds.has(previewModel)
    ? previewModel
    : ALL_ROUTES_VALUE;
  const previewActive = activePreviewModel !== ALL_ROUTES_VALUE;

  const hitRankByRoute = useMemo(() => {
    const ranks = new Map<string, number>();
    if (!previewActive) return ranks;
    let rank = 0;
    for (const route of selected) {
      const groups = modelsByRoute.get(route.id) ?? [];
      if (groups.some(group => group.model === activePreviewModel)) {
        rank += 1;
        ranks.set(route.id, rank);
      }
    }
    return ranks;
  }, [previewActive, activePreviewModel, selected, modelsByRoute]);

  if (!selected.length) return <p className="mb-3 text-xs text-muted-foreground">{t("platformRouting.orderEmpty")}</p>;

  function toggleExpanded(routeId: string) {
    setExpandedRoutes(current => ({ ...current, [routeId]: !current[routeId] }));
  }

  return <section className="min-w-0 max-w-4xl rounded-lg border bg-muted/20 p-2.5">
    <div className="mb-2 flex flex-wrap items-center justify-between gap-2 px-1">
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="flex items-center gap-1.5 text-xs font-semibold">
          <ListOrdered className="size-3.5 text-muted-foreground" />{t("localKeys.orderedRoutesLabel")}
        </h3>
        <span className="text-[11px] text-muted-foreground tabular-nums">{t("localKeys.selectedRouteCount", { count: selected.length })}</span>
      </div>
      {validModelIds.size > 0 && <div className="flex min-w-0 items-center gap-1.5">
        <span className="hidden items-center gap-1 text-[11px] text-muted-foreground sm:inline-flex">
          <Eye className="size-3.5 shrink-0" aria-hidden="true" />
          {t("platformRouting.orderPreviewByModel")}
        </span>
        <Select value={activePreviewModel} onValueChange={setPreviewModel}>
          <SelectTrigger aria-label={t("platformRouting.orderPreviewByModel")} className="h-7 min-w-[11rem] px-2.5 py-1 text-xs sm:w-64">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            <SelectItem value={ALL_ROUTES_VALUE} className="text-xs">{t("platformRouting.orderPreviewAllRoutes")}</SelectItem>
            {contestedModels.length > 0 && <>
              <SelectSeparator />
              <SelectGroup>
                <SelectLabel className="py-1 text-[11px] font-medium text-muted-foreground">{t("platformRouting.orderPreviewSharedModels")}</SelectLabel>
                {contestedModels.map(item => <SelectItem key={item.model} value={item.model} className="text-xs">
                  {item.displayName} ({item.routeCount})
                </SelectItem>)}
              </SelectGroup>
            </>}
            {singleRouteModels.length > 0 && <>
              <SelectSeparator />
              <SelectGroup>
                <SelectLabel className="py-1 text-[11px] font-medium text-muted-foreground">{t("platformRouting.orderPreviewSingleModels")}</SelectLabel>
                {singleRouteModels.map(item => <SelectItem key={item.model} value={item.model} className="text-xs">
                  {item.displayName}
                </SelectItem>)}
              </SelectGroup>
            </>}
          </SelectContent>
        </Select>
        {previewActive && <Button type="button" size="icon" variant="ghost" className="size-7 shrink-0"
          aria-label={t("platformRouting.orderPreviewClear")} title={t("platformRouting.orderPreviewClear")}
          onClick={() => setPreviewModel(ALL_ROUTES_VALUE)}>
          <X className="size-3.5" />
        </Button>}
      </div>}
    </div>
    <DndContext id="platform-routing-order" sensors={sensors} collisionDetection={closestCenter} onDragEnd={({ active, over }) => {
      if (over && active.id !== over.id) onMove(String(active.id), String(over.id));
    }}>
      <SortableContext items={selected.map(route => route.id)} strategy={verticalListSortingStrategy}>
        <ol aria-label={t("localKeys.orderedRoutesLabel")} className="space-y-1.5">
          {selected.map((route, index) => <OrderRow key={route.id} route={route} label={routeLabel(route)} index={index}
            models={modelsByRoute.get(route.id) ?? []}
            previewModel={previewActive ? activePreviewModel : undefined}
            hitRank={hitRankByRoute.get(route.id)}
            expanded={Boolean(expandedRoutes[route.id])}
            onToggleExpand={() => toggleExpanded(route.id)}
            up={index > 0 ? () => onMove(route.id, selected[index - 1].id) : undefined}
            down={index + 1 < selected.length ? () => onMove(route.id, selected[index + 1].id) : undefined} />)}
        </ol>
      </SortableContext>
    </DndContext>
  </section>;
}

function OrderRow({ route, label, index, models, previewModel, hitRank, expanded, onToggleExpand, up, down }: {
  route: Route;
  label: string;
  index: number;
  models: ModelGroup[];
  previewModel?: string;
  hitRank?: number;
  expanded: boolean;
  onToggleExpand: () => void;
  up?: () => void;
  down?: () => void;
}) {
  const { t } = useTranslation("app");
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: route.id });
  const accessibleName = `${route.provider.providerName} · ${label}`;
  const previewMatched = Boolean(previewModel && hitRank != null);
  const previewExcluded = Boolean(previewModel && hitRank == null);
  const orderedModels = useMemo(() => {
    if (!previewModel) return models;
    const matchIndex = models.findIndex(group => group.model === previewModel);
    if (matchIndex <= 0) return models;
    return [models[matchIndex], ...models.slice(0, matchIndex), ...models.slice(matchIndex + 1)];
  }, [models, previewModel]);
  const visibleModels = expanded ? orderedModels : orderedModels.slice(0, SUMMARY_VISIBLE_COUNT);
  const remainingCount = orderedModels.length - visibleModels.length;
  const fullModelsTitle = orderedModels.map(group => `${group.displayName} (${group.model})`).join(" · ");

  return <li ref={setNodeRef} style={{ transform: CSS.Transform.toString(transform), transition }}
    className={cn(
      "relative flex min-w-0 items-start gap-2 rounded-lg border bg-card/70 px-2 py-1.5 transition-colors",
      previewMatched && "border-primary/45 bg-primary/[.06]",
      previewExcluded && "bg-muted/25 opacity-55",
      isDragging && "z-10 opacity-100 shadow-md",
    )}>
    <button type="button" {...attributes} {...listeners} aria-label={t("localKeys.dragRoute", { route: accessibleName })}
      className="mt-0.5 touch-none cursor-grab rounded p-1 text-muted-foreground hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring active:cursor-grabbing">
      <GripVertical className="size-4" />
    </button>
    <span className="mt-0.5 grid size-6 shrink-0 place-items-center rounded-md bg-primary/10 text-xs font-semibold tabular-nums">{index + 1}</span>
    <div className="min-w-0 flex-1 space-y-1">
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <Badge variant="secondary" className="gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium">
          <Building2 className="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />
          {route.provider.providerName}
        </Badge>
        <span className="inline-flex min-w-0 items-center gap-1 break-words text-xs font-medium">
          {route.room && <LockKeyhole className="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />}
          {label}
        </span>
        {previewMatched && hitRank != null && <Badge className="rounded px-1.5 py-0 text-[10px] font-semibold tabular-nums">
          {t("platformRouting.orderPreviewHit", { rank: hitRank })}
        </Badge>}
        {previewExcluded && <Badge variant="outline" className="rounded px-1.5 py-0 text-[10px] font-normal text-muted-foreground">
          {t("platformRouting.orderPreviewExcluded")}
        </Badge>}
      </div>
      {orderedModels.length > 0 && (expanded ? <div className="flex flex-wrap items-center gap-1 pt-0.5" aria-label={t("platformRouting.orderRouteModels")}>
        {orderedModels.map(group => <span key={group.id} title={group.model} className={cn(
          "inline-flex items-center rounded border px-1.5 py-0.5 text-[11px] leading-4",
          previewModel === group.model
            ? "border-primary/45 bg-primary/10 font-medium text-foreground"
            : "bg-background/80 text-muted-foreground",
        )}>{group.displayName}</span>)}
        <button type="button" onClick={onToggleExpand}
          className="rounded px-1.5 py-0.5 text-[11px] font-medium text-primary hover:bg-primary/10 focus-visible:outline-2 focus-visible:outline-ring">
          {t("platformRouting.orderCollapseModels")}
        </button>
      </div> : <div className="flex min-w-0 flex-wrap items-center gap-x-1 gap-y-0.5 text-[11px] leading-4 text-muted-foreground" title={fullModelsTitle}>
        {visibleModels.map((group, modelIndex) => <span key={group.id} className="inline-flex items-center gap-1">
          {modelIndex > 0 && <span aria-hidden="true">·</span>}
          <span className={cn(previewModel === group.model && "font-semibold text-foreground")}>{group.displayName}</span>
        </span>)}
        {remainingCount > 0 && <>
          <span aria-hidden="true">·</span>
          <button type="button" onClick={onToggleExpand} aria-expanded={false}
            className="rounded px-1 font-medium text-primary hover:bg-primary/10 focus-visible:outline-2 focus-visible:outline-ring">
            {t("platformRouting.orderShowAllModels", { count: remainingCount })}
          </button>
        </>}
      </div>)}
    </div>
    <span className="inline-flex shrink-0">
      <Button type="button" size="icon" variant="ghost" className="size-7" aria-label={t("platformRouting.up")} disabled={!up} onClick={up}><ArrowUp className="size-3.5" /></Button>
      <Button type="button" size="icon" variant="ghost" className="size-7" aria-label={t("platformRouting.down")} disabled={!down} onClick={down}><ArrowDown className="size-3.5" /></Button>
    </span>
  </li>;
}
