import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight, ChevronDown, ImageIcon, Layers3, LayoutGrid, MessageSquareText, SearchX, Volume2, Zap } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import { SearchField } from "../../components/ui/search-field";
import type { ClientEnterpriseCatalogSummary, ClientWorkspaceModel } from "../../shared/api/types";
import {
  MODEL_TYPE,
  WORKSPACE_MODEL_KIND_FILTER,
  type WorkspaceModelKindFilter,
} from "../../shared/constants/domain";
import { CatalogCard, CatalogFilter, InputCapacity, Segment } from "../platform-routing/ModelCatalog";
import { effortSortRank, groupRouteModels, matchesModel } from "../platform-routing/policy";

function groupModels(models: ClientWorkspaceModel[]) {
  return groupRouteModels(models.map(item => ({ ...item, modelId: item.model }))).map(group => {
    const { variants, defaultModel } = group;
    const efforts = group.isVariantGroup ? group.efforts : defaultModel.supportedReasoningEfforts;
    return {
      ...group,
      // An effort-only group without a default needs an explicit upstream ID for copying.
      model: group.isVariantGroup && !defaultModel.effortVariant?.isDefault ? defaultModel.model : group.model,
      author: defaultModel.authorName,
      audio: defaultModel.modelType === MODEL_TYPE.AUDIO,
      image: defaultModel.modelType === MODEL_TYPE.IMAGE_GENERATION || defaultModel.imageSizes.length > 0,
      supportsImageInput: variants.some(item => item.supportsImageInput),
      speedModes: [...new Set(variants.flatMap(item => item.speedModes))],
      efforts: [...efforts].sort((a, b) => effortSortRank(a) - effortSortRank(b)),
    };
  }).sort((a, b) => a.displayName.localeCompare(b.displayName, undefined, { numeric: true }));
}

type Group = ReturnType<typeof groupModels>[number];

const PAGE_SIZE = 20;

export function WorkspaceModels({ enterprise }: { enterprise: ClientEnterpriseCatalogSummary }) {
  const { t } = useTranslation("app");
  const [search, setSearch] = useState("");
  const [author, setAuthor] = useState<string>();
  const [kind, setKind] = useState<WorkspaceModelKindFilter>(WORKSPACE_MODEL_KIND_FILTER.ALL);
  const groups = useMemo(() => groupModels(enterprise.models), [enterprise.models]);
  const images = groups.filter(item => item.image).length;
  const audio = groups.filter(item => item.audio).length;
  const text = groups.length - images - audio;
  const [currentPage, setPage] = useState(1);
  const typed = kind === WORKSPACE_MODEL_KIND_FILTER.ALL
    ? groups
    : kind === WORKSPACE_MODEL_KIND_FILTER.AUDIO
      ? groups.filter(group => group.audio)
      : kind === WORKSPACE_MODEL_KIND_FILTER.IMAGE
        ? groups.filter(group => group.image)
        : groups.filter(group => !group.image && !group.audio);
  const authors = new Map<string, number>();
  for (const item of typed) {
    if (item.author) authors.set(item.author, (authors.get(item.author) ?? 0) + 1);
  }
  const selected = author && authors.has(author) ? author : undefined;
  const query = search.trim().toLowerCase();
  const visible = typed.filter(group =>
    (!selected || selected === group.author) &&
    (matchesModel(group, search) || group.author?.toLowerCase().includes(query))
  );

  const pages = Math.ceil(visible.length / PAGE_SIZE);
  const page = Math.min(currentPage, pages);
  const types = [
    [WORKSPACE_MODEL_KIND_FILTER.ALL, t("enterprise.allModels"), groups.length, LayoutGrid],
    [WORKSPACE_MODEL_KIND_FILTER.TEXT, t("enterprise.textModel"), text, MessageSquareText],
    [WORKSPACE_MODEL_KIND_FILTER.IMAGE, t("enterprise.imageModel"), images, ImageIcon],
    ...(audio > 0 ? [[WORKSPACE_MODEL_KIND_FILTER.AUDIO, t("enterprise.audioModel"), audio, Volume2] as const] : []),
  ] as const;
  return (
    <section className="@container min-w-0 overflow-hidden rounded-xl border bg-card/50">
      <div className="space-y-3 border-b p-3 sm:p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h3 className="text-sm font-semibold">{t("enterprise.availableModels", { count: groups.length })}</h3>
          <div className="w-full @min-[27rem]:w-64">
            <SearchField label={t("enterprise.searchModels")} value={search}
              onChange={value => { setSearch(value); setPage(1); }} />
          </div>
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 @max-[21rem]:[&_button]:px-1 @max-[21rem]:[&_button]:gap-1">
          {authors.size > 0 && (
            <div role="group" aria-label={t("enterprise.authors")}
              className="flex min-w-0 max-w-full flex-wrap items-center gap-1 [&_button]:max-w-full [&_button]:whitespace-normal [&_button]:[overflow-wrap:anywhere]">
              <CatalogFilter name={t("enterprise.allAuthors")} count={typed.length} active={!selected}
                icon={<Layers3 className="size-3.5" />}
                onClick={() => { setAuthor(undefined); setPage(1); }} />
              {[...authors].sort(([a], [b]) => a.localeCompare(b)).map(([name, count]) => (
                <CatalogFilter key={name} name={name} count={count} active={selected === name}
                  onClick={() => { setAuthor(name); setPage(1); }} />
              ))}
            </div>
          )}
          <div role="group" aria-label={t("enterprise.modelType")} className="inline-flex max-w-full flex-wrap gap-1 rounded-lg bg-muted p-1">
            {types.map(([type, label, count, Icon]) => (
              <Segment key={type} active={type === kind} onClick={() => { setKind(type); setAuthor(undefined); setPage(1); }}>
                <Icon className="size-3.5" />{label}<span className="text-[10px] tabular-nums text-muted-foreground">{count}</span>
              </Segment>
            ))}
          </div>
        </div>
      </div>
      {visible.length ? (
        <div className="grid min-w-0 auto-rows-fr gap-2.5 p-3 [grid-template-columns:repeat(auto-fill,minmax(min(100%,13rem),1fr))] has-[details[open]]:auto-rows-auto has-[details[open]]:items-start">
          {visible.slice((page - 1) * PAGE_SIZE, page * PAGE_SIZE).map(group => (
            <WorkspaceCard key={group.id} group={group}
              fallbacks={enterprise.modelFallbacks[group.id] ?? enterprise.modelFallbacks[group.defaultModel.model] ?? []} />
          ))}
        </div>
      ) : (
        <div className="m-3 grid min-h-40 place-content-center justify-items-center gap-2 rounded-md border border-dashed p-4 text-center text-sm text-muted-foreground">
          <SearchX className="size-5" /><p>{t(groups.length ? "platformRouting.noModels" : "enterprise.emptyModels")}</p>
          {groups.length > 0 && <Button size="sm" variant="outline"
            onClick={() => { setSearch(""); setKind(WORKSPACE_MODEL_KIND_FILTER.ALL); setAuthor(undefined); setPage(1); }}>{t("localKeys.clearSearch")}</Button>}
        </div>
      )}
      {pages > 1 && <div className="flex flex-wrap items-center justify-end gap-2 border-t p-3 text-xs">
        <span className="tabular-nums text-muted-foreground">{t("localKeys.paginationPage", { page, pages })}</span>
        <Button size="sm" variant="outline" disabled={page === 1} onClick={() => setPage(page - 1)}>{t("localKeys.previousPage")}</Button>
        <Button size="sm" variant="outline" disabled={page === pages} onClick={() => setPage(page + 1)}>{t("localKeys.nextPage")}</Button>
      </div>}
    </section>
  );
}

function WorkspaceCard({ group, fallbacks }: { group: Group; fallbacks: string[] }) {
  const { t } = useTranslation("app");
  const effortLabel = (value: string) => t("enterprise.effortLabels." + value.toLowerCase(), { defaultValue: value.toUpperCase() });
  const efforts = group.efforts.map(effortLabel).join(" · ");
  return (
    <CatalogCard group={group}>
      {efforts && <Badge variant="secondary" title={efforts}
        className="mt-0.5 w-fit max-w-full whitespace-normal rounded px-1.5 text-[10px] font-normal leading-4 text-muted-foreground">
        <span className="sr-only">{t("enterprise.effort")}</span>{efforts}
      </Badge>}
      <p className="mt-1 text-[11px] leading-4 tabular-nums text-muted-foreground">
        <InputCapacity tokens={group.maxInputTokens} />
      </p>
      <div className="mt-2 flex flex-wrap items-center gap-1.5 border-t pt-2.5">
        <Badge variant="outline" className="text-[10px] font-normal">
          {t(group.audio ? "enterprise.audioModel" : group.image ? "enterprise.imageModel" : "enterprise.textModel")}
        </Badge>
        {group.supportsImageInput && <Badge variant="secondary" className="text-[10px] font-normal">{t("enterprise.imageInput")}</Badge>}
        {group.defaultModel.imageSizes.map(size => <Badge key={size} variant="secondary" className="text-[10px] font-normal">{size}</Badge>)}
        {group.speedModes.map(speed => (
          <Badge key={speed} variant="secondary" className="text-[10px] font-normal">
            <Zap className="size-3 text-primary" />{t("agentProviders.speedModes." + speed, { defaultValue: speed })}
          </Badge>
        ))}
      </div>
      {group.isVariantGroup && <details className="border-t pt-2 text-xs">
        <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 text-muted-foreground hover:text-foreground">
          {t("enterprise.variantIds")}<ChevronDown className="size-3.5 in-open:rotate-180" />
        </summary>
        <div className="mt-2 grid gap-1.5">
          {group.variants.map(item => <div key={item.model} className="flex min-w-0 items-baseline justify-between gap-2">
            <span>{effortLabel(item.effortVariant!.effort)}</span><ModelIdCopy modelId={item.model} />
          </div>)}
        </div>
      </details>}
      {fallbacks.length > 0 && <div className="flex flex-wrap items-center gap-1.5 border-t pt-2 text-xs text-muted-foreground">
        {t("enterprise.fallback")}
        {fallbacks.map(target => <span key={target} className="inline-flex min-w-0 items-center gap-1">
          <ArrowRight className="size-3.5 shrink-0" /><ModelIdCopy modelId={target} />
        </span>)}
      </div>}
    </CatalogCard>
  );
}
