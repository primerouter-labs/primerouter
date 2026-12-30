import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { arrayMove } from "@dnd-kit/sortable";
import { AlertTriangle, Check, ChevronUp, Globe, ImageIcon, ListOrdered, LockKeyhole, MessageSquare, Minus, Pencil, ReceiptText, RotateCcw, Save, ShieldAlert, Store } from "lucide-react";
import { Badge, badgeVariants } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "../../components/ui/dialog";
import { SearchField } from "../../components/ui/search-field";
import { Input } from "../../components/ui/input";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import { Switch } from "../../components/ui/switch";
import { ImageInputPrices } from "../../components/pricing/image-input-prices";
import { ModelPriceTable } from "../../components/pricing/model-price-table";
import { clientErrorPresentation } from "../../shared/api/errors";
import { requestJson } from "../../shared/api/http";
import type { TeeTrustPolicyUpdate, TeeTrustStatus } from "../../shared/api/types";
import { ROUTE_SELECTION_MODE } from "../../shared/constants/domain";
import { appendProviderConfirmedDomains, unapprovedDomainsForProvider } from "../../shared/lib/outbound-domains";
import { cn } from "../../lib/utils";
import { CapacityDialog, ModelQuoteSummary, QuoteReference, QuoteState, ReviewBadge } from "./PlatformRoutingDetails";
import { PlatformRoutingSkeleton } from "./PlatformRoutingSkeleton";
import { CatalogCard, CatalogFilter, InputCapacity, Segment } from "./ModelCatalog";
import { PlatformRoutingOrder } from "./PlatformRoutingOrder";
import { platformRoutingPath } from "./usePlatformRoutingSnapshot";
import {
  capacityConflicts, effortDisplayLabel, groupOverrideValue, groupRouteModels, matchesModel, groupSelectedModels,
  hasModel, hasModelGroup, hasRouteSupply, makeDraft, makeOrder, percentage, resolveCapacity,
  routeAllowedDomains, routesFor, routingUpdate, setGroupModelsCap, toggleModelGroupChoice,
  type ChoiceRule, type Draft, type EditorData, type ImageSpec, type Mode, type Model, type ModelGroup,
  type PlatformPolicy, type Quote, type Route,
} from "./policy";

export function PlatformRoutingPage({ data, error, keyName, preferenceId, editing, browseActions, trustStatus, trustBusy, onSaveTrustPolicy, onEnterEdit, onExitEdit, onSaved }: {
  data?: EditorData;
  preferenceId: string;
  error?: string;
  keyName?: string | null;
  editing: boolean;
  browseActions: ReactNode;
  trustStatus?: TeeTrustStatus | null;
  trustBusy?: boolean;
  onSaveTrustPolicy?: (update: TeeTrustPolicyUpdate) => Promise<void>;
  onEnterEdit: () => boolean;
  onExitEdit: () => void;
  onSaved: (policy: PlatformPolicy) => void;
}) {
  return <>
    {error && <p role="alert" className="px-3 pt-2 text-xs text-destructive sm:px-5">{error}</p>}
    {data
      ? <Editor data={data} keyName={keyName} preferenceId={preferenceId} readOnly={!editing} browseActions={browseActions}
          trustStatus={trustStatus} trustBusy={trustBusy} onSaveTrustPolicy={onSaveTrustPolicy}
          onEnterEdit={onEnterEdit} onExitEdit={onExitEdit} onSaved={onSaved} />
      : !error && <PlatformRoutingSkeleton />}
  </>;
}

function Editor({ data: incoming, keyName, preferenceId, readOnly, browseActions, trustStatus, trustBusy, onSaveTrustPolicy, onEnterEdit, onExitEdit, onSaved }: {
  data: EditorData;
  preferenceId: string;
  keyName?: string | null;
  readOnly: boolean;
  browseActions: ReactNode;
  trustStatus?: TeeTrustStatus | null;
  trustBusy?: boolean;
  onSaveTrustPolicy?: (update: TeeTrustPolicyUpdate) => Promise<void>;
  onEnterEdit: () => boolean;
  onExitEdit: () => void;
  onSaved: (policy: PlatformPolicy) => void;
}) {
  const { t, i18n } = useTranslation("app");
  const [data, setData] = useState(incoming);
  const routes = useMemo(() => routesFor(data), [data]);
  const [policy, setPolicy] = useState(data.policy);
  const [saved, setSaved] = useState(() => makeDraft(routes, data.policy));
  const [draft, setDraft] = useState<Draft>(saved);
  const [pending, setPending] = useState<Draft>();
  const conflicts = useMemo(() => capacityConflicts(routes, draft), [routes, draft]);
  const pendingConflicts = pending && capacityConflicts(routes, pending);
  const [mode, setMode] = useState<Mode>(policy.routeSelection?.mode ?? ROUTE_SELECTION_MODE.SMART);
  const [order, setOrder] = useState(() => makeOrder(routes, policy));
  const [initialRoute] = useState(() =>
    routes.filter(route => !route.room).sort((left, right) => routeRank(right, saved) - routeRank(left, saved))[0],
  );
  const [activeId, setActive] = useState(initialRoute?.id);
  const [provider, setProvider] = useState(initialRoute?.provider.llmProviderId);
  const [channelSearch, setChannelSearch] = useState("");
  const [modelEditor, setModelEditor] = useState<string>();
  const [priceDetail, setPriceDetail] = useState<{ group: ModelGroup; route: Route }>();
  const [confirmDomainTarget, setConfirmDomainTarget] = useState<{ providerCode: string; routeName: string; domains: string[] }>();
  const [showOrder, setShowOrder] = useState(mode === ROUTE_SELECTION_MODE.ORDERED);
  const [privateSource, setPrivateSource] = useState(false);
  const availabilityPreferenceKey = `primerouter.routing.only-available.${preferenceId}`;
  const [supplyOnly, setSupplyOnly] = useState(() => localStorage.getItem(availabilityPreferenceKey) !== "false");
  const [roomId, setRoomId] = useState<string>();
  const [search, setSearch] = useState("");
  const [images, setImages] = useState(() => new Set(policy.imageModelPolicies.map(item => item.imageModelSpecId)));
  const [imageTab, setImageTab] = useState(false);
  const [saving, setSaving] = useState(false);
  const [feedback, setFeedback] = useState<{ error: boolean; message: string }>();

  const shownRules = readOnly ? saved : draft;
  const rooms = data.privateCoverage.spaces.filter(room => room.accessConfigured);
  const activeRoomId = (rooms.find(room => room.privateSpaceId === roomId) ?? rooms[0])?.privateSpaceId;
  const sourceRoutes = routes.filter(route => privateSource
    ? route.room != null && route.room.privateSpaceId === activeRoomId
    : !route.room);
  const providers = data.options.providers.filter(item => sourceRoutes.some(route => route.provider.llmProviderId === item.llmProviderId));
  const currentProvider = providers.find(item => item.llmProviderId === provider) ?? providers[0];
  const providerRoutes = sourceRoutes.filter(route => route.provider === currentProvider);
  const supplyRoutes = supplyOnly ? sourceRoutes.filter(hasRouteSupply) : sourceRoutes;
  const sortedRoutes = supplyRoutes.filter(route => route.provider === currentProvider &&
    routeLabel(route).toLowerCase().includes(channelSearch.trim().toLowerCase()))
    .sort((left, right) => routeRank(right, shownRules) - routeRank(left, shownRules));
  const configuredCount = providerRoutes.filter(route => shownRules[route.id].enabled).length;
  const active = sortedRoutes.find(route => route.id === activeId) ?? sortedRoutes[0];
  const choice = active && shownRules[active.id];
  const activeDomains = useMemo(() => (active ? routeAllowedDomains(active) : []), [active]);
  const activeUnapprovedDomains = useMemo(
    () => (active
      ? unapprovedDomainsForProvider(
          active.provider.providerCode,
          activeDomains,
          trustStatus?.upstreamDomainPolicy
        )
      : []),
    [active, activeDomains, trustStatus?.upstreamDomainPolicy]
  );
  const activeGroups = useMemo(() => active ? groupRouteModels(active.models) : [], [active]);
  const displayedGroups = active && choice ? activeGroups.filter(group => {
    if (readOnly && choice.enabled && !hasModelGroup(choice, group)) return false;
    return matchesModel(group, search);
  }) : [];
  const selected = order.flatMap(id => routes.filter(route => route.id === id && draft[id].enabled));
  const selectedProviders = new Set(selected.map(route => route.provider.llmProviderId)).size;
  const selectedRooms = new Set(selected.flatMap(route => route.room ? [route.room.privateSpaceId] : [])).size;

  function planLabel(route: Route) {
    return route.plan ? t("platformRouting.subscription", { plan: route.plan.planName }) : "";
  }

  function routeTitle(route: Route) {
    return route.room?.spaceName ?? route.channel.channelName;
  }

  function routeSubtitle(route: Route) {
    return [route.room && route.channel.channelName, planLabel(route)].filter(Boolean).join(" · ");
  }

  function routeLabel(route: Route) {
    return [routeTitle(route), routeSubtitle(route)].filter(Boolean).join(" · ");
  }

  function resetSearch() {
    setSearch("");
    setModelEditor(undefined);
  }

  function change(route: Route, next: ChoiceRule, selecting = false) {
    const current = draft[route.id];
    if (next.enabled && !current.enabled && !route.room && !next.ratio) {
      next = { ...next, ratio: percentage(route.reference?.medianRatio) || "100" };
    }
    const tentative = { ...draft, [route.id]: next };
    const introduced = selecting && capacityConflicts(routes, tentative).some(conflict =>
      conflict.candidates.some(candidate => candidate.route.id === route.id &&
        !(current.enabled && (current.all || Object.hasOwn(current.models, candidate.modelId)))) ||
      !conflicts.some(existing => existing.id === conflict.id));
    if (introduced) setPending(tentative);
    else setDraft(tentative);
    setFeedback(undefined);
  }

  function toggleRoute(route: Route, enabled: boolean) {
    const current = draft[route.id];
    if (!enabled) return change(route, { ...current, enabled: false, all: false, models: {} });
    const available = route.models.filter(model => model.maxInputTokens);
    if (!available.length) return;
    const all = available.length === route.models.length;
    change(route, { ...current, enabled: true, all,
      models: all ? current.models : Object.fromEntries(available.map(model => [model.modelId, current.models[model.modelId] ?? ""])),
    }, true);
  }

  function toggleModelGroup(route: Route, group: ModelGroup, checked: boolean) {
    const current = draft[route.id];
    change(route, toggleModelGroupChoice(route, current, group, checked), checked);
  }

  // Keep the current provider, channel and search when live data replaces the preview.
  if (readOnly && data !== incoming) {
    setData(incoming);
    adopt(incoming.policy, routesFor(incoming));
    setPriceDetail(undefined);
    return null;
  }

  function adopt(next: PlatformPolicy, nextRoutes = routes) {
    const nextDraft = makeDraft(nextRoutes, next);
    const nextMode = next.routeSelection?.mode ?? ROUTE_SELECTION_MODE.SMART;
    setPolicy(next);
    setSaved(nextDraft);
    setDraft(nextDraft);
    setOrder(makeOrder(nextRoutes, next));
    setMode(nextMode);
    setShowOrder(nextMode === ROUTE_SELECTION_MODE.ORDERED);
    setImages(new Set(next.imageModelPolicies.map(item => item.imageModelSpecId)));
    if (nextRoutes === routes) resetSearch();
  }

  function cancelEdit() {
    adopt(policy);
    setFeedback(undefined);
    onExitEdit();
  }

  async function save() {
    const imageEdited = images.size !== policy.imageModelPolicies.length ||
      policy.imageModelPolicies.some(item => !images.has(item.imageModelSpecId));
    setSaving(true);
    setFeedback(undefined);
    try {
      const next = await requestJson<PlatformPolicy>(platformRoutingPath, { method: "POST", body: JSON.stringify({
        ...routingUpdate(routes, draft, saved, policy, order, mode),
        imageModelPolicies: imageEdited ? [...images].map((imageModelSpecId, sortOrder) => ({ imageModelSpecId, sortOrder })) : undefined,
      }) });
      adopt(next);
      onSaved(next);
      setFeedback({ error: false, message: t("platformRouting.saved") });
      onExitEdit();
    } catch (cause) {
      setFeedback({ error: true, message: clientErrorPresentation(cause).title });
    } finally {
      setSaving(false);
    }
  }

  function quoteFor(route: Route, model: Model): Quote | undefined {
    if (route.privateOffer) {
      const { modelPriceRatios, sellerPriceRatio } = route.privateOffer;
      return { minimumRatio: Object.hasOwn(modelPriceRatios, model.model) ? modelPriceRatios[model.model] : sellerPriceRatio };
    }
    return route.information?.models.find(item => item.model === model.model);
  }

  function quoteForGroup(route: Route, group: ModelGroup): Quote | undefined {
    const quotes = group.variants
      .map(variant => quoteFor(route, variant))
      .filter((item): item is Quote => item != null);
    if (!quotes.length) return undefined;
    const minQuote = quotes
      .filter(item => item.minimumRatio != null)
      .sort((left, right) => Number(left.minimumRatio) - Number(right.minimumRatio))[0];
    const medianQuote = quotes
      .filter(item => item.medianRatio != null)
      .sort((left, right) => Number(left.medianRatio) - Number(right.medianRatio))[0];
    if (!minQuote && !medianQuote) return undefined;
    return {
      minimumRatio: minQuote?.minimumRatio ?? null,
      medianRatio: medianQuote?.medianRatio,
    };
  }

  function roomModelLimit(route: Route, model: Model) {
    const rule = route.publicRouteId && shownRules[route.publicRouteId];
    if (!rule || !hasModel(rule, model)) return "";
    const cap = rule.models[model.modelId] || rule.ratio;
    const accepted = percentage(route.privateOffer?.acceptedMaxSellRatio);
    return cap && accepted && Number(accepted) < Number(cap) ? accepted : cap;
  }

  function roomModelLimitForGroup(route: Route, group: ModelGroup) {
    const caps = group.variants.map(variant => roomModelLimit(route, variant)).filter(Boolean);
    if (!caps.length) return "";
    return String(Math.min(...caps.map(Number)));
  }

  function roomLimit(route: Route) {
    const caps = route.models.map(model => roomModelLimit(route, model)).filter(Boolean);
    return caps.length ? String(Math.max(...caps.map(Number))) : "";
  }

  const missingCapacity = routes.some(route => route.models.some(model => hasModel(draft[route.id], model) && !model.maxInputTokens));
  const missingCap = selected.some(route => !route.room && !draft[route.id].ratio);
  const canSave = !readOnly && !saving && !missingCapacity && !missingCap && !conflicts.length && (mode === ROUTE_SELECTION_MODE.SMART || selected.length > 0);
  const number = new Intl.NumberFormat(i18n.resolvedLanguage);
  return <form className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden" onSubmit={event => {
    event.preventDefault();
    if (canSave) void save();
  }}>
    <fieldset disabled={saving} className={cn("min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain px-3 sm:px-5",
      readOnly ? "py-2" : "py-3 sm:py-4")}>
      <div className="@container mx-auto grid w-full min-w-0 max-w-[1440px] gap-3">
        {!readOnly && <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 rounded-md border bg-muted/20 px-3 py-2">
            <p className="min-w-0 break-words text-xs leading-5 text-muted-foreground">
              {[keyName, policy.updatedAt && t("platformRouting.syncedAt", {
                date: new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: "short", timeStyle: "medium" }).format(new Date(policy.updatedAt)),
              })].filter(Boolean).join(" · ")}
            </p>
          <div className="flex flex-wrap gap-1.5">
            <Badge variant="secondary">{t("platformRouting.providerCount", { count: selectedProviders })}</Badge>
            <Badge variant="secondary">{t("localKeys.selectedRouteCount", { count: selected.length })}</Badge>
            <Badge variant="secondary">{policy.spendLimitUsd == null
              ? t("platformRouting.unlimited") : t("platformRouting.budget", { amount: number.format(Number(policy.spendLimitUsd)) })}</Badge>
          </div>
        </div>}
        {!readOnly && <details className="text-xs text-muted-foreground">
          <summary className="w-fit cursor-pointer font-medium">{t("platformRouting.channelHelp")}</summary>
          <p className="mt-1 max-w-3xl leading-5">{t("platformRouting.channelHelpText")}</p>
        </details>}
        <div className={cn("flex flex-wrap justify-between gap-2 border-b", readOnly
          ? "items-center pb-2 @min-[56rem]:grid @min-[56rem]:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]"
          : "items-start pb-3")}>
          <div role="group" aria-label={t("platformRouting.capabilities")} className="inline-flex justify-self-start gap-1 rounded-lg bg-muted/70 p-1">
            <Segment active={!imageTab} onClick={() => setImageTab(false)}>{t("platformRouting.text")}</Segment>
            <Segment active={imageTab} onClick={() => setImageTab(true)}>{t("platformRouting.images")}
              {images.size > 0 && <Badge variant="secondary" className="rounded px-1.5 text-[10px]">{images.size}</Badge>}
            </Segment>
          </div>
          {readOnly && browseActions}
          {readOnly && <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground @min-[56rem]:justify-end">
            {feedback && !feedback.error && <span role="status" className="text-emerald-700 dark:text-emerald-400">{feedback.message}</span>}
            {!imageTab && <>
              <Badge variant="secondary">{t(`localKeys.routeSelectionMode.${mode}`)}</Badge>
              {!!conflicts.length && <button type="button" aria-haspopup="dialog" title={t("localKeys.resolveCapacity")}
                onClick={() => { if (onEnterEdit()) setPending(draft); }}
                className="inline-flex items-center gap-1 rounded text-amber-800 underline decoration-amber-600/40 underline-offset-4 hover:decoration-current focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring dark:text-amber-300">
                <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />{t("platformRouting.conflictCount", { count: conflicts.length })}
              </button>}
            </>}
          </div>}
          {!readOnly && !imageTab && <div className="flex min-w-0 max-w-md flex-col gap-1.5 sm:items-end">
            <div role="group" aria-label={t("localKeys.routeSelection")} className="flex flex-wrap items-center gap-2">
            <div className="inline-flex gap-1 rounded-lg bg-muted/65 p-1">
              <Segment active={mode === ROUTE_SELECTION_MODE.SMART} onClick={() => setMode(ROUTE_SELECTION_MODE.SMART)}>{t("platformRouting.smart")}</Segment>
              <Segment active={mode === ROUTE_SELECTION_MODE.ORDERED} onClick={() => { setMode(ROUTE_SELECTION_MODE.ORDERED); setShowOrder(true); }}>{t("platformRouting.ordered")}</Segment>
            </div>
            {mode === ROUTE_SELECTION_MODE.ORDERED && <Button type="button" size="sm" variant="ghost" className="h-8 gap-1.5 text-xs" aria-expanded={showOrder} onClick={() => setShowOrder(value => !value)}>
              <ListOrdered className="size-4" />{t("platformRouting.priority")}
            </Button>}
            </div>
            <p className="text-xs leading-5 text-muted-foreground sm:text-end">{t(`localKeys.routeSelectionDescription.${mode}`)}</p>
          </div>}
        </div>
        {!readOnly && !imageTab && mode === ROUTE_SELECTION_MODE.ORDERED && showOrder && <PlatformRoutingOrder selected={selected} rules={draft} routeLabel={routeLabel}
          onMove={(id, target) => {
            setOrder(current => {
              const from = current.indexOf(id);
              const to = current.indexOf(target);
              return from < 0 || to < 0 || from === to ? current : arrayMove(current, from, to);
            });
            setFeedback(undefined);
          }} />}
        {!readOnly && !!conflicts.length && <div role="alert" className="mb-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2">
          <span className="text-xs">{t("platformRouting.conflictCount", { count: conflicts.length })}</span>
          <Button type="button" variant="outline" size="sm" onClick={() => setPending(draft)}>{t("localKeys.resolveCapacity")}</Button>
        </div>}
        {!readOnly && missingCapacity && <p role="alert" className="mb-3 rounded-lg border border-amber-500/30 bg-amber-500/10 p-3 text-xs">{t("platformRouting.missingCapacitySelection")}</p>}
        {imageTab ? <ImagePanel specs={readOnly ? data.options.imageModelSpecs.filter(spec => images.has(spec.id)) : data.options.imageModelSpecs}
          images={images} onChange={setImages} readOnly={readOnly} /> : <>
          <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-2">
            <div role="group" aria-label={t("platformRouting.source")} className="inline-flex w-fit gap-1 rounded-lg bg-muted/65 p-1">
              <Segment active={!privateSource} onClick={() => { setPrivateSource(false); setChannelSearch(""); resetSearch(); }}><Store className="size-3.5" />{t("platformRouting.public")}</Segment>
              <Segment active={privateSource} onClick={() => { setPrivateSource(true); setChannelSearch(""); resetSearch(); }}><LockKeyhole className="size-3.5" />{t("platformRouting.private")}</Segment>
            </div>
            {privateSource && rooms.length > 0 && <div role="group" aria-label={t("localKeys.selectPrivateSpace")} className="flex min-w-0 max-w-full flex-wrap gap-1.5">
              {rooms.map(room => {
                const selected = room.privateSpaceId === activeRoomId;
                const content = <>
                  <LockKeyhole className="size-3.5 shrink-0" aria-hidden="true" />
                  <span className="min-w-0 [overflow-wrap:anywhere]">{room.spaceName}</span>
                </>;
                const style = "inline-flex min-h-8 min-w-0 max-w-full items-center gap-1.5 rounded-md border px-2.5 py-1 text-left text-xs font-medium";
                return rooms.length === 1 ? <span key={room.privateSpaceId} className={cn(style, "bg-background")}>{content}</span>
                  : <button key={room.privateSpaceId} type="button" aria-pressed={selected}
                    onClick={() => { setRoomId(room.privateSpaceId); setChannelSearch(""); resetSearch(); }}
                    className={cn(style, "cursor-pointer focus-visible:outline-2 focus-visible:outline-ring",
                      selected ? "border-primary/35 bg-primary/10 hover:bg-primary/15" : "text-muted-foreground hover:bg-muted")}>{content}</button>;
              })}
            </div>}
            <div role="group" aria-label={t("platformRouting.providers")} className="flex min-w-0 max-w-full gap-1.5 overflow-x-auto px-0.5 py-1 [scrollbar-width:thin]">
              {providers.map(item => <CatalogFilter key={item.llmProviderId} name={item.providerName}
                active={currentProvider === item} count={supplyRoutes.filter(route => route.provider === item).length}
                onClick={() => { setProvider(item.llmProviderId); setChannelSearch(""); resetSearch(); }} />)}
            </div>
          </div>

          {!sourceRoutes.length ? <p className="rounded-xl border border-dashed px-4 py-12 text-center text-sm text-muted-foreground">
            {t(privateSource ? "localKeys.noPrivateSpacesFound" : "platformRouting.noChannels")}
          </p> : <div className="grid min-w-0 items-start gap-3 md:grid-cols-[15rem_minmax(0,1fr)] xl:grid-cols-[17rem_minmax(0,1fr)]">
            <aside className="min-w-0 overflow-hidden rounded-xl border bg-card/50">
              <div className="space-y-2 border-b p-3">
                <div className="flex items-center justify-between gap-2">
                  <h2 className="text-sm font-semibold">{currentProvider?.providerName ?? t("platformRouting.channels")}</h2>
                  <span className="text-right text-xs tabular-nums text-muted-foreground">
                    {t("platformRouting.configuredChannelCount", { count: configuredCount })}
                  </span>
                </div>
                <SearchField label={t("platformRouting.searchChannels")} value={channelSearch} onChange={value => { setChannelSearch(value); resetSearch(); }} />
                <div className="flex items-center justify-between gap-2 text-xs">
                  <label htmlFor="platform-routing-supply" className="cursor-pointer">
                    {t(privateSource ? "platformRouting.onlyWithAvailableAccounts" : "platformRouting.onlyWithQuotes")}
                  </label>
                  <Switch id="platform-routing-supply" checked={supplyOnly} onCheckedChange={value => {
                    localStorage.setItem(availabilityPreferenceKey, String(value));
                    setSupplyOnly(value);
                    resetSearch();
                  }} />
                </div>
              </div>
              <div className="space-y-1 p-2">
                {sortedRoutes.map(route => {
                  const focused = active?.id === route.id;
                  const rule = shownRules[route.id];
                  const routeGroups = groupRouteModels(route.models);
                  const count = routeGroups.filter(group => hasModelGroup(rule, group)).length;
                  const limit = route.privateOffer ? roomLimit(route) : rule.enabled ? rule.ratio : "";
                  const supply = (rule.enabled ? route.models.filter(model => hasModel(rule, model)) : route.models)
                    .map(model => ({ quote: quoteFor(route, model)?.minimumRatio, cap: route.room ? roomModelLimit(route, model) : rule.models[model.modelId] || limit }))
                    .filter(entry => entry.quote != null);
                  const matching = supply.filter(({ quote, cap }) => !cap || Number(quote) <= Number(cap) / 100);
                  const minimum = route.room ? route.privateOffer?.sellerPriceRatio : route.reference?.minimumRatio;
                  const hasSupply = hasRouteSupply(route);
                  const Icon = route.room ? LockKeyhole : Store;
                  return <div key={route.id} className={cn("relative grid min-w-0 gap-2 rounded-lg border px-2.5 py-2",
                    !readOnly && "grid-cols-[auto_minmax(0,1fr)]",
                    focused ? "border-primary/45 bg-primary/[.08]" : hasSupply ? "border-emerald-600/25 bg-emerald-500/[.06]" : "border-transparent hover:bg-muted/45")}>
                    <button type="button" aria-label={routeLabel(route)} aria-current={focused || undefined}
                      onClick={() => { setActive(route.id); resetSearch(); }}
                      className="absolute inset-0 cursor-pointer rounded-lg focus-visible:outline-2 focus-visible:outline-ring" />
                    {!readOnly && <Choice className="relative z-[1] mt-0.5" label={t("platformRouting.selectRoute", { route: routeLabel(route) })}
                      checked={rule.enabled} disabled={!rule.enabled && !route.models.some(model => model.maxInputTokens)}
                      onChange={value => toggleRoute(route, value)} />}
                    <div className="pointer-events-none grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-start gap-x-2">
                      <span className="mt-px grid size-5 place-items-center rounded-md bg-muted text-muted-foreground"><Icon className="size-3" /></span>
                      <div className="min-w-0">
                      <div className="flex flex-wrap items-center justify-between gap-x-1.5 gap-y-0.5">
                        <span className="min-w-0 break-words text-xs font-semibold leading-5">{routeTitle(route)}</span>
                        <span className={cn(badgeVariants({ variant: rule.enabled ? "default" : "outline" }),
                          "gap-1 px-1.5 font-semibold", !rule.enabled && "border-foreground/30 bg-background")}>
                          {rule.enabled ? <Check className="size-3" aria-hidden="true" /> : <Minus className="size-3" aria-hidden="true" />}
                          {t(rule.enabled ? "common.configured" : "common.notConfigured")}
                        </span>
                      </div>
                      {routeSubtitle(route) && <p className="break-words text-[11px] leading-4 text-muted-foreground">{routeSubtitle(route)}</p>}
                      <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] leading-4 text-muted-foreground">
                        <QuoteState minimum={minimum} above={supply.length ? matching.length === 0 : undefined} limit={limit}
                          accountAvailable={route.room ? hasSupply : undefined} />
                        <span className="inline-flex items-center gap-1 tabular-nums"><MessageSquare className="size-3" />{rule.enabled ? t("platformRouting.selectedModels", { selected: count, total: routeGroups.length }) : t("platformRouting.modelCount", { count: routeGroups.length })}</span>
                        {limit && <span>{t("localKeys.apiKeyMaximumShort", { ratio: `${limit}%` })}</span>}
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5">
                        <span className="pointer-events-auto"><ReviewBadge route={route} /></span>
                        {minimum != null && <span className={cn("text-[11px]", route.room ? "text-muted-foreground" : "text-emerald-800 dark:text-emerald-300")}>{route.room ? t("platformRouting.privateQuote", { ratio: percentage(minimum) }) : t("platformRouting.quote", { ratio: percentage(minimum) })}</span>}
                      </div>
                      </div>
                    </div>
                  </div>;
                })}
                {!sortedRoutes.length && <p className="px-2 py-5 text-center text-xs text-muted-foreground">
                  {t(!supplyOnly ? "platformRouting.noChannels" : privateSource
                    ? "platformRouting.noMatchingAvailableChannels" : "platformRouting.noMatchingQuotedChannels")}
                </p>}
              </div>
            </aside>

            {active && choice ? <section className="min-w-0 overflow-hidden rounded-xl border bg-card/50">
              <div className="space-y-2 border-b px-3 py-2.5">
                <div className="flex min-w-0 flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
                  <h2 className="break-words text-base font-semibold">{routeTitle(active)}</h2>
                  <span className="text-xs text-muted-foreground">{[routeSubtitle(active), choice.enabled ? t("platformRouting.selectedModels", {
                    selected: activeGroups.filter(group => hasModelGroup(choice, group)).length, total: activeGroups.length,
                  }) : t("platformRouting.modelCount", { count: activeGroups.length })].filter(Boolean).join(" · ")}</span>
                  {!readOnly && !choice.enabled && <span className="text-xs text-muted-foreground">{t("localKeys.modelSelectionAddsRoute")}</span>}
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                  <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1.5">
                  {active.room || readOnly ? (active.room || choice.enabled) && <span className="inline-flex items-center gap-2 text-xs font-medium">
                    {t("platformRouting.cap")}<span className="rounded-md bg-primary/10 px-2 py-1 font-semibold tabular-nums">
                      {formatPercent(active.room ? roomLimit(active) : choice.ratio)}
                    </span>
                  </span> : <RateField label={t("platformRouting.cap")} value={choice.ratio} required={choice.enabled}
                    placeholder={percentage(active.reference?.medianRatio) || "100"} onChange={value => change(active, { ...choice, ratio: value })} />}
                  {!active.room && <QuoteReference quote={active.reference}
                    appliedPercent={choice.ratio} onApply={readOnly ? undefined : value => change(active, { ...choice, ratio: value })} />}
                  </div>
                  <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                  <div className="w-40 max-w-full"><SearchField label={t("platformRouting.search")} value={search} onChange={setSearch} /></div>
                  {!readOnly && <>
                    {choice.enabled && <Button type="button" variant="ghost" size="sm" className="h-8 px-2 text-xs" onClick={() => toggleRoute(active, false)}>{t("localKeys.clearSelection")}</Button>}
                    <Button type="button" variant="ghost" size="sm" className="h-7 px-2 text-xs"
                      disabled={!active.models.some(model => model.maxInputTokens && !hasModel(choice, model))} onClick={() => toggleRoute(active, true)}>{t("platformRouting.selectAvailableModels")}</Button>
                  </>}
                  </div>
                </div>
                {activeDomains.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5 border-t border-border/60 pt-2 text-[11px] text-muted-foreground">
                    <Globe className="size-3.5 shrink-0" aria-hidden="true" />
                    <span>{t("platformRouting.allowedOutboundDomains")}:</span>
                    {activeDomains.map((domain) => {
                      const unapproved = activeUnapprovedDomains.includes(domain);
                      return (
                        <Badge
                          key={domain}
                          variant="outline"
                          className={cn(
                            "font-mono text-[10px] font-normal",
                            unapproved && "border-amber-500/40 bg-amber-500/10 text-amber-800 dark:text-amber-300"
                          )}
                        >
                          {domain}
                        </Badge>
                      );
                    })}
                    {activeUnapprovedDomains.length > 0 && onSaveTrustPolicy && trustStatus && (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        className="ml-1 h-6 gap-1 border-amber-500/40 px-2 text-[11px] text-amber-800 shadow-none hover:bg-amber-500/10 dark:text-amber-300"
                        disabled={trustBusy}
                        onClick={() => setConfirmDomainTarget({
                          providerCode: active.provider.providerCode,
                          routeName: routeLabel(active),
                          domains: activeUnapprovedDomains
                        })}
                      >
                        <ShieldAlert className="size-3" />
                        {t("trust.outboundDomains.confirmAction")}
                      </Button>
                    )}
                  </div>
                )}
              </div>
              <div className="grid min-w-0 auto-rows-fr grid-cols-[repeat(auto-fill,minmax(min(100%,13rem),1fr))] gap-2.5 p-3 has-[[aria-expanded=true]]:auto-rows-auto has-[[aria-expanded=true]]:items-start">
                {displayedGroups.map(group => {
                  const selectedVariants = groupSelectedModels(choice, group);
                  const checked = selectedVariants.length > 0;
                  const partiallySelected = group.isVariantGroup && selectedVariants.length > 0 && selectedVariants.length < group.variants.length;
                  const override = groupOverrideValue(choice, group);
                  const limit = active.room ? roomModelLimitForGroup(active, group) : override || choice.ratio;
                  const quote = quoteForGroup(active, group);
                  const expanded = !readOnly && !active.room && checked && modelEditor === group.id;
                  return <CatalogCard key={group.id} group={group} selected={checked && !readOnly}
                    choice={!readOnly && <Choice className="mt-0.5" checked={checked} disabled={!checked && !group.hasAvailableCapacity} onChange={value => toggleModelGroup(active, group, value)} />}
                    titleAction={expanded && <Button type="button" variant="ghost" size="icon" aria-expanded={true}
                      aria-label={`${t("platformRouting.cap")} · ${group.displayName}`} title={t("common.close")}
                      className="size-6 bg-primary/10 hover:bg-primary/20" onClick={() => setModelEditor(undefined)}>
                      <ChevronUp className="size-3.5" />
                    </Button>}>
                    {group.isVariantGroup && group.efforts.length > 0 && <div className={cn("flex flex-wrap items-center gap-1 pt-0.5", !readOnly && "pl-6")}>
                      <Badge variant="secondary" className="rounded px-1.5 py-0 text-[10px] font-medium">
                        {group.efforts.map(effortDisplayLabel).join(" · ")}
                      </Badge>
                      {partiallySelected && <span className="text-[10px] text-amber-700 dark:text-amber-300">
                        {t("platformRouting.partialVariantsSelected", { selected: selectedVariants.length, total: group.variants.length })}
                      </span>}
                    </div>}
                    <p className="text-[11px] text-muted-foreground"><InputCapacity tokens={group.maxInputTokens} /></p>
                    {expanded ? <div className="my-0.5 space-y-2 rounded-lg border bg-background/75 p-2">
                      <RateField compact label={t("platformRouting.cap")} value={override} placeholder={choice.ratio}
                        onChange={value => change(active, setGroupModelsCap(choice, group, value))} />
                      <QuoteReference layout="tiles" quote={quote} appliedPercent={limit}
                        onApply={value => change(active, setGroupModelsCap(choice, group, value))} />
                    </div> : <ModelQuoteSummary quote={quote} limit={checked || active.room ? limit : undefined} privateRoute={Boolean(active.room)}
                      capControl={!readOnly && !active.room && checked ? <button type="button"
                        aria-label={`${t("platformRouting.cap")} · ${group.displayName}`} aria-expanded={false}
                        onClick={() => setModelEditor(group.id)}
                        className="inline-flex items-center gap-1 rounded bg-primary/10 px-1 tabular-nums hover:bg-primary/20">
                        {limit ? `${limit}%` : t("common.edit")}<Pencil className="size-2.5 shrink-0" />
                      </button> : undefined} />}
                    <button type="button" onClick={() => setPriceDetail({ group, route: active })} className="mt-auto inline-flex w-fit items-center gap-1 rounded pt-1 text-[11px] text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">
                      <ReceiptText className="size-3.5" />{t("platformRouting.priceDetails")}
                    </button>
                  </CatalogCard>;
                })}
                {!displayedGroups.length && <p className="col-span-full py-7 text-center text-xs text-muted-foreground">{t("platformRouting.noModels")}</p>}
              </div>
            </section> : null}
          </div>}
        </>}
      </div>
    </fieldset>

    {!readOnly && <footer className="z-10 flex min-w-0 shrink-0 flex-wrap items-center justify-between gap-2 border-t bg-background px-3 py-2.5 sm:px-5">
      <Button type="button" variant="outline" size="sm" disabled={saving} onClick={() => { adopt(policy); setFeedback(undefined); }}>
        <RotateCcw className="size-3.5" />{t("platformRouting.reset")}
      </Button>
      <div className="min-w-0 space-y-1">
        <p className="text-xs text-muted-foreground">{imageTab ? t("platformRouting.selectedImages", { count: images.size }) : t("localKeys.flatSelectionSummary", { providers: selectedProviders, routes: selected.length, rooms: selectedRooms })}</p>
        {feedback?.error && <p role="alert" className="break-words text-xs text-destructive">{feedback.message}</p>}
      </div>
      <div className="ml-auto flex items-center gap-2">
        <Button type="button" variant="outline" size="sm" disabled={saving} onClick={cancelEdit}>{t("common.cancel")}</Button>
        <Button type="submit" size="sm" disabled={!canSave}><Save className="size-4" />{t("platformRouting.save")}</Button>
      </div>
    </footer>}

    {pending && pendingConflicts && <CapacityDialog conflicts={pendingConflicts} routeLabel={routeLabel} onCancel={() => setPending(undefined)}
      onApply={retained => { setDraft(resolveCapacity(pending, pendingConflicts, retained)); setPending(undefined); }} />}
    {priceDetail && <PriceDetailDialog
      key={`${priceDetail.route.id}:${priceDetail.group.id}`}
      group={priceDetail.group}
      routeLabel={routeLabel(priceDetail.route)}
      quoteFor={model => quoteFor(priceDetail.route, model)}
      onClose={() => setPriceDetail(undefined)}
    />}
    {confirmDomainTarget && onSaveTrustPolicy && trustStatus && (
      <Dialog open onOpenChange={(open) => { if (!open && !trustBusy) setConfirmDomainTarget(undefined); }}>
        <DialogContent className="max-w-lg gap-0" closeLabel={t("common.close")}>
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <ShieldAlert className="size-4 text-amber-600 dark:text-amber-400" />
              {t("trust.outboundDomains.confirmDialogTitle")}
            </DialogTitle>
            <DialogDescription>
              {t("trust.outboundDomains.confirmDialogDescription", { route: confirmDomainTarget.routeName })}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-3 px-5 py-4">
            <div className="flex flex-wrap gap-1.5 rounded-md border bg-muted/30 p-3">
              {confirmDomainTarget.domains.map((domain) => (
                <Badge key={domain} variant="outline" className="font-mono text-xs font-normal">
                  {domain}
                </Badge>
              ))}
            </div>
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" size="sm" disabled={trustBusy} onClick={() => setConfirmDomainTarget(undefined)}>
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              size="sm"
              disabled={trustBusy}
              onClick={() => {
                const target = confirmDomainTarget;
                const next = appendProviderConfirmedDomains(
                  trustStatus.upstreamDomainPolicy,
                  target.providerCode,
                  target.domains
                );
                void onSaveTrustPolicy({ upstreamDomainPolicy: next }).then(() => setConfirmDomainTarget(undefined));
              }}
            >
              {t("trust.outboundDomains.confirmDialogAction")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    )}
  </form>;
}

function PriceDetailDialog({ group, routeLabel, quoteFor, onClose }: {
  group: ModelGroup;
  routeLabel: string;
  quoteFor: (model: Model) => Quote | undefined;
  onClose: () => void;
}) {
  const { t } = useTranslation("app");
  const [selectedId, setSelectedId] = useState(group.defaultModel.modelId);
  const activeVariant = group.variants.find(item => item.modelId === selectedId) ?? group.defaultModel;
  const distinctPricing = group.variants.length > 1 && new Set(
    group.variants.map(variant => JSON.stringify([variant.priceSummary, quoteFor(variant)?.minimumRatio ?? null])),
  ).size > 1;
  const shownVariant = distinctPricing ? activeVariant : group.defaultModel;
  const offer = quoteFor(shownVariant)?.minimumRatio;
  return <Dialog open onOpenChange={open => { if (!open) onClose(); }}>
    <DialogContent className="max-w-[760px] gap-0" closeLabel={t("common.close")}>
      <DialogHeader className="space-y-1">
        <DialogTitle>{group.displayName}</DialogTitle>
        <div className="flex flex-wrap items-center gap-2">
          <ModelIdCopy modelId={group.model} />
          {group.isVariantGroup && group.efforts.length > 0 && <Badge variant="secondary" className="rounded px-1.5 py-0 text-[10px] font-medium">
            {group.efforts.map(effortDisplayLabel).join(" · ")}
          </Badge>}
        </div>
        <DialogDescription>{routeLabel}</DialogDescription>
      </DialogHeader>
      <div className="overflow-y-auto">
        {distinctPricing && <div className="flex flex-wrap items-center justify-between gap-2 border-b px-5 py-2.5">
          <div role="group" className="inline-flex flex-wrap gap-1 rounded-lg bg-muted/65 p-1">
            {group.variants.map(variant => {
              const effort = variant.effortVariant?.effort ?? variant.model;
              return <Segment key={variant.modelId} active={variant.modelId === shownVariant.modelId} onClick={() => setSelectedId(variant.modelId)}>
                {effortDisplayLabel(effort)}
              </Segment>;
            })}
          </div>
          <ModelIdCopy modelId={shownVariant.model} />
        </div>}
        <ModelPriceTable summary={shownVariant.priceSummary} ratio={offer == null ? undefined : Number(offer)} />
      </div>
    </DialogContent>
  </Dialog>;
}

function routeRank(route: Route, rules: Draft) {
  return (rules[route.id].enabled ? 2 : 0) + (hasRouteSupply(route) ? 1 : 0);
}

function formatPercent(percent: string) {
  return percent ? `${percent}%` : "—";
}

function ImagePanel({ specs, images, onChange, readOnly }: { specs: ImageSpec[]; images: Set<string>; onChange: (images: Set<string>) => void; readOnly: boolean }) {
  const { t, i18n } = useTranslation("app");
  const [search, setSearch] = useState("");
  const format = new Intl.NumberFormat(i18n.resolvedLanguage, { minimumFractionDigits: 2, maximumFractionDigits: 8 });
  const filtered = specs.filter(spec => `${spec.displayName} ${spec.model} ${spec.size}`.toLowerCase().includes(search.trim().toLowerCase()));
  const groups = new Map<string, ImageSpec[]>();
  for (const spec of filtered) {
    const group = groups.get(spec.modelId) ?? [];
    group.push(spec);
    groups.set(spec.modelId, group);
  }
  function toggle(items: ImageSpec[], checked: boolean) {
    const next = new Set(images);
    for (const item of items) {
      if (checked) next.add(item.id);
      else next.delete(item.id);
    }
    onChange(next);
  }
  return <section className="min-w-0 space-y-2.5">
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg border bg-card/50 px-3 py-2">
      <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground tabular-nums">
        <ImageIcon className="size-4 text-muted-foreground" />{t("localKeys.imageSpecSelectionSummary", { selected: specs.filter(spec => images.has(spec.id)).length, total: specs.length })}
      </span>
      <div className="w-52 max-w-full"><SearchField label={t("localKeys.imageSpecSearchPlaceholder")} value={search} onChange={setSearch} /></div>
      {!readOnly && <><Button type="button" size="sm" variant="ghost" disabled={!images.size} onClick={() => onChange(new Set())}>{t("localKeys.clearSelection")}</Button>
      <Button type="button" size="sm" variant="outline" disabled={specs.every(spec => images.has(spec.id))} onClick={() => toggle(specs, true)}>{t("localKeys.selectAllImageSpecs")}</Button></>}
    </div>
    <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,22rem),1fr))] items-start gap-2.5">
      {[...groups.values()].map(group => {
        const model = group[0];
        const shownPrice = model.platformPrices?.[0];
        const modelSpecs = specs.filter(spec => spec.modelId === model.modelId);
        const enabled = modelSpecs.some(spec => images.has(spec.id));
        return <article key={model.modelId} className={cn("min-w-0 space-y-2.5 rounded-xl border bg-card/60 p-3", enabled && !readOnly && "border-primary/30")}>
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0 space-y-0.5">
              <h2 className="text-sm font-semibold">{model.displayName}</h2>
              <ModelIdCopy modelId={model.model} />
            </div>
            {!readOnly && <Switch aria-label={`${t("localKeys.selectAllImageSpecs")} · ${model.displayName}`} checked={enabled}
              onCheckedChange={checked => toggle(modelSpecs, checked)} />}
          </div>
          <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,5.75rem),1fr))] gap-1.5">
            {group.map(spec => {
              const Item = readOnly ? "div" : "label";
              const price = spec.platformPrices?.find(item => item.size === spec.size)?.unitPriceUsd;
              return <Item key={spec.id} className={cn("flex min-w-0 items-start gap-1.5 rounded-md border bg-background p-2",
                !readOnly && "cursor-pointer", !readOnly && images.has(spec.id) && "border-primary/40 bg-primary/10")}>
                {!readOnly && <Choice checked={images.has(spec.id)} onChange={checked => toggle([spec], checked)} />}
                <span className="min-w-0"><span className="block text-xs font-semibold">{spec.size}</span><span className="text-[11px] text-muted-foreground">{price == null ? t("localKeys.imagePriceUnavailable") :
                  t("localKeys.imageOutputPriceValue", { price: format.format(Number(price)) })}</span></span>
              </Item>;
            })}
          </div>
          {shownPrice && <details className="rounded-md border bg-background px-2.5 py-1.5 text-[11px] text-muted-foreground">
            <summary className="cursor-pointer">{t("localKeys.imagePricingDetails")}</summary>
            <div className="pt-2"><ImageInputPrices price={shownPrice} /></div>
          </details>}
        </article>;
      })}
      {!filtered.length && <p className="col-span-full py-8 text-center text-xs text-muted-foreground">{t("platformRouting.noModels")}</p>}
    </div>
  </section>;
}

function Choice({ checked, disabled, onChange, label, className }: { checked: boolean; disabled?: boolean; onChange: (value: boolean) => void; label?: string; className?: string }) {
  return <span className={cn("relative inline-flex size-4 shrink-0 items-center justify-center", className)}>
    <input type="checkbox" checked={checked} disabled={disabled} aria-label={label} onChange={event => onChange(event.target.checked)} className="peer absolute inset-0 z-[1] size-4 cursor-pointer opacity-0" />
    <span aria-hidden="true" className="grid size-4 place-content-center rounded-full border border-input bg-background text-primary-foreground peer-checked:border-primary peer-checked:bg-primary peer-focus-visible:ring-2 peer-focus-visible:ring-ring/65 peer-disabled:opacity-40">
      {checked && <Check className="size-3" strokeWidth={2.8} />}
    </span>
  </span>;
}

function RateField({ label, placeholder, value, onChange, required, compact }: {
  label: string; placeholder?: string; value: string; onChange: (value: string) => void; required?: boolean; compact?: boolean;
}) {
  return <label className={cn("flex min-w-0 items-center gap-2 text-xs font-semibold", compact ? "justify-between" : "flex-wrap")}>
    <span className={compact ? "min-w-0 [overflow-wrap:anywhere]" : undefined}>{label}</span>
    <span className={cn("relative block shrink-0", compact ? "w-[4.25rem]" : "w-20")}>
      <Input value={value} required={required} autoFocus={compact} placeholder={placeholder} type="number" min="0" step="any" inputMode="decimal" onChange={event => onChange(event.target.value)}
        className={cn("h-8 appearance-none border-primary/25 bg-primary/[.06] px-2 pr-5 text-right text-xs tabular-nums md:text-xs [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none",
          compact && "h-7 bg-background")} />
      <span aria-hidden="true" className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 text-[11px]">%</span>
    </span>
  </label>;
}
