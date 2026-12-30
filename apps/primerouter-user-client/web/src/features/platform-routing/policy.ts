import type { ClientLocalKeyImageSpecOption, ClientRouteInformation, LocalKeyRouteScope, ModelEffortVariant, PriceSummary } from "../../shared/api/types";
import { REASONING_EFFORT_LEVEL, ROUTE_SCOPE_TYPE, ROUTE_SELECTION_MODE, type RouteSelectionMode } from "../../shared/constants/domain";
import { normalizeDomainList, presetDomainsForProvider } from "../../shared/lib/outbound-domains";

export type Ratio = string | number | null;
export type Model = {
  modelId: string; model: string; displayName: string; maxInputTokens: number | null; priceSummary: PriceSummary;
  effortVariant?: ModelEffortVariant | null;
};

const EFFORT_ORDER = [
  REASONING_EFFORT_LEVEL.NONE,
  REASONING_EFFORT_LEVEL.MINIMAL,
  REASONING_EFFORT_LEVEL.LOW,
  REASONING_EFFORT_LEVEL.MEDIUM,
  REASONING_EFFORT_LEVEL.HIGH,
  REASONING_EFFORT_LEVEL.XHIGH,
  REASONING_EFFORT_LEVEL.MAX,
  REASONING_EFFORT_LEVEL.ULTRA,
] as const;

export function effortSortRank(effort: string) {
  const index = EFFORT_ORDER.indexOf(effort.trim().toLowerCase() as (typeof EFFORT_ORDER)[number]);
  return index === -1 ? EFFORT_ORDER.length : index;
}

export function effortDisplayLabel(effort: string) {
  switch (effort.trim().toLowerCase()) {
    case REASONING_EFFORT_LEVEL.LOW: return "Low";
    case REASONING_EFFORT_LEVEL.MEDIUM: return "Medium";
    case REASONING_EFFORT_LEVEL.HIGH: return "High";
    case REASONING_EFFORT_LEVEL.XHIGH: return "XHigh";
    case REASONING_EFFORT_LEVEL.MINIMAL: return "Minimal";
    case REASONING_EFFORT_LEVEL.MAX: return "Max";
    case REASONING_EFFORT_LEVEL.ULTRA: return "Ultra";
    default: {
      const trimmed = effort.trim();
      return trimmed ? `${trimmed[0].toUpperCase()}${trimmed.slice(1)}` : "";
    }
  }
}

type CatalogModel = Pick<Model, "modelId" | "model" | "displayName" | "maxInputTokens" | "effortVariant">;

export type ModelGroup<T extends CatalogModel = Model> = {
  id: string;
  model: string;
  displayName: string;
  isVariantGroup: boolean;
  variants: T[];
  defaultModel: T;
  efforts: string[];
  maxInputTokens: number | null;
  hasAvailableCapacity: boolean;
};

export function matchesModel<T extends CatalogModel>(group: ModelGroup<T>, search: string) {
  const query = search.trim().toLowerCase();
  return !query || [group, ...group.variants].some(item =>
    item.displayName.toLowerCase().includes(query) || item.model.toLowerCase().includes(query)
  );
}

export function groupRouteModels<T extends CatalogModel>(models: readonly T[]): ModelGroup<T>[] {
  const nonVariantModels = new Set(
    models
      .filter(model => !model.effortVariant?.baseModel?.trim() || !model.effortVariant?.effort?.trim())
      .map(model => model.model),
  );
  const buckets = new Map<string, {
    id: string;
    model: string;
    displayName: string;
    isVariantGroup: boolean;
    variants: T[];
  }>();

  for (const model of models) {
    const baseModel = model.effortVariant?.baseModel?.trim();
    const effort = model.effortVariant?.effort?.trim().toLowerCase();
    if (baseModel && effort && !nonVariantModels.has(baseModel)) {
      const key = `variant:${baseModel}`;
      const existing = buckets.get(key);
      const baseDisplayName = model.effortVariant?.baseDisplayName?.trim() || baseModel;
      if (existing) {
        existing.variants.push(model);
      } else {
        buckets.set(key, {
          id: baseModel,
          model: baseModel,
          displayName: baseDisplayName,
          isVariantGroup: true,
          variants: [model],
        });
      }
    } else {
      buckets.set(`exact:${model.modelId}`, {
        id: model.modelId,
        model: model.model,
        displayName: model.displayName,
        isVariantGroup: false,
        variants: [model],
      });
    }
  }

  return [...buckets.values()].map(bucket => {
    const variants = bucket.isVariantGroup
      ? [...bucket.variants].sort((left, right) => {
        const leftEffort = left.effortVariant?.effort?.trim().toLowerCase() ?? "";
        const rightEffort = right.effortVariant?.effort?.trim().toLowerCase() ?? "";
        return effortSortRank(leftEffort) - effortSortRank(rightEffort)
          || leftEffort.localeCompare(rightEffort)
          || left.model.localeCompare(right.model);
      })
      : bucket.variants;
    const defaultModel = variants.find(item => item.effortVariant?.isDefault) ?? variants[0];
    const efforts = bucket.isVariantGroup
      ? [...new Set(variants.map(item => item.effortVariant?.effort?.trim().toLowerCase() ?? "").filter(Boolean))]
      : [];
    const positiveLimits = variants
      .map(item => item.maxInputTokens)
      .filter((limit): limit is number => typeof limit === "number" && limit > 0);
    return {
      id: bucket.id,
      model: bucket.model,
      displayName: bucket.displayName,
      isVariantGroup: bucket.isVariantGroup,
      variants,
      defaultModel,
      efforts,
      maxInputTokens: positiveLimits.length ? Math.min(...positiveLimits) : null,
      hasAvailableCapacity: positiveLimits.length > 0,
    };
  });
}

export function groupSelectedModels(choice: ChoiceRule, group: ModelGroup) {
  return group.variants.filter(model => hasModel(choice, model));
}

export function hasModelGroup(choice: ChoiceRule, group: ModelGroup) {
  return group.variants.some(model => hasModel(choice, model));
}

export function groupOverrideValue(choice: ChoiceRule, group: ModelGroup) {
  const selected = groupSelectedModels(choice, group);
  const target = selected.length ? selected : group.variants;
  const defaultSelected = target.some(item => item.modelId === group.defaultModel.modelId);
  const defaultValue = defaultSelected ? (choice.models[group.defaultModel.modelId] ?? "") : "";
  if (defaultValue) return defaultValue;
  return target.map(model => choice.models[model.modelId] ?? "").find(Boolean) ?? "";
}

export function setGroupModelsCap(choice: ChoiceRule, group: ModelGroup, value: string): ChoiceRule {
  const models = { ...choice.models };
  for (const variant of group.variants) {
    if (hasModel(choice, variant)) {
      models[variant.modelId] = value;
    }
  }
  return { ...choice, models };
}

export function toggleModelGroupChoice(route: Route, choice: ChoiceRule, group: ModelGroup, checked: boolean): ChoiceRule {
  if (!checked) {
    return removeModels(route, choice, group.variants.map(model => model.modelId));
  }
  const available = group.variants.filter(model => Boolean(model.maxInputTokens));
  if (!available.length) return choice;
  const fallbackCap = groupOverrideValue(choice, group);
  const models = { ...choice.models };
  for (const variant of available) {
    models[variant.modelId] = choice.models[variant.modelId] ?? fallbackCap;
  }
  return { ...choice, enabled: true, models };
}
type ModelPolicy = { modelId: string; priceRatio: Ratio; sortOrder: number };
type Rule = { priceRatio: Ratio; allModelsAllowed: boolean; models: ModelPolicy[] };
type Plan = { planId: string; planCode: string; planName: string; models: Model[] };
type Channel = { channelId: string; channelCode: string; channelName: string; models: Model[]; plans: Plan[]; allowedUpstreamDomains?: string[] };
type Provider = { llmProviderId: string; providerCode: string; providerName: string; channels: Channel[] };
export type ChannelPolicy = Omit<Rule, "models"> & {
  llmProviderId: string; channelId: string; plans: (Rule & { planId: string; sortOrder: number })[];
  channelModels: ModelPolicy[]; sortOrder: number;
};
export type ImageSpec = {
  id: string; modelId: string; model: string; displayName: string; size: string;
  platformPrices: Pick<ClientLocalKeyImageSpecOption, "size" | "unitPriceUsd" | "inputTextUnitPriceUsd" | "inputImageUnitPriceUsd" | "cacheReadTextUnitPriceUsd" | "cacheReadImageUnitPriceUsd">[];
};
export type Mode = RouteSelectionMode;
export type PlatformPolicy = {
  updatedAt?: number | string;
  spendLimitUsd?: Ratio;
  channelPolicies: ChannelPolicy[];
  imageModelPolicies: { imageModelSpecId: string }[];
  routeSelection?: { mode: Mode; scopes: LocalKeyRouteScope[] };
};
export type Quote = { minimumRatio: Ratio; medianRatio?: Ratio };
type Reference = Quote & { channelId: string; planId: string | null };
type RouteInformation = Omit<ClientRouteInformation, "models"> & { models: (Quote & { model: string })[] };
type PrivateOffer = {
  channelId: string; planId: string | null; availableAccountCount: number; offeredAllModelsAllowed: boolean; offeredModels: string[];
  sellerPriceRatio: Ratio; acceptedMaxSellRatio: Ratio;
  modelPriceRatios: Record<string, Ratio>;
  allowedUpstreamDomains?: string[];
};
type PrivateRoom = { privateSpaceId: string; spaceCode: string; spaceName: string; accessConfigured: boolean; routes: PrivateOffer[] };
export type EditorData = {
  policy: PlatformPolicy;
  options: { providers: Provider[]; imageModelSpecs: ImageSpec[] };
  privateCoverage: { spaces: PrivateRoom[] };
  privateInformation: RouteInformation[];
  market: { items: Reference[]; routeInformation: RouteInformation[] };
};
export type Route = {
  id: string; provider: Provider; channel: Channel; plan?: Plan;
  models: Model[]; scope: LocalKeyRouteScope; information?: RouteInformation; reference?: Reference;
  room?: PrivateRoom; privateOffer?: PrivateOffer; publicRouteId?: string;
};
export type ChoiceRule = { enabled: boolean; all: boolean; ratio: string; models: Record<string, string> };
export type Draft = Record<string, ChoiceRule>;

export function routeAllowedDomains(route: Route): string[] {
  const privateDomains = normalizeDomainList(route.privateOffer?.allowedUpstreamDomains);
  if (privateDomains.length) return privateDomains;
  const channelDomains = normalizeDomainList(route.channel.allowedUpstreamDomains);
  if (channelDomains.length) return channelDomains;
  return presetDomainsForProvider(route.provider.providerCode);
}

export function hasRouteSupply(route: Route) {
  return route.privateOffer
    ? route.privateOffer.availableAccountCount > 0
    : route.reference?.minimumRatio != null;
}

export function percentage(value?: Ratio) {
  return value == null ? "" : String(Number((Number(value) * 100).toPrecision(12)));
}

export function ratio(value: string) {
  return value === "" ? null : Number(value) / 100;
}

export function scopeKey(scope: LocalKeyRouteScope) {
  return [scope.providerCode, scope.channelCode, scope.planCode, scope.privateSpaceId ?? scope.privateSpaceCode].join("/");
}

export function routesFor(data: EditorData): Route[] {
  const imageModelIds = new Set(data.options.imageModelSpecs.map(spec => spec.modelId));
  const publicRoutes = data.options.providers.flatMap(provider => provider.channels.flatMap(channel => {
    const plans = channel.plans.length ? channel.plans : [undefined];
    return plans.map(plan => {
      const scope: LocalKeyRouteScope = {
        scopeType: plan ? ROUTE_SCOPE_TYPE.PLAN : ROUTE_SCOPE_TYPE.CHANNEL, providerCode: provider.providerCode, channelCode: channel.channelCode,
        planCode: plan?.planCode, allModelsAllowed: true, models: [],
      };
      const matches = (entry: { channelId: string; planId: string | null }) =>
        entry.channelId === channel.channelId && (entry.planId ?? null) === (plan?.planId ?? null);
      const reference = data.market.items.find(matches);
      return {
        id: scopeKey(scope), provider, channel, plan, scope,
        models: (plan?.models ?? channel.models).filter(model => !imageModelIds.has(model.modelId)),
        reference,
        information: data.market.routeInformation.find(matches),
      };
    });
  }));
  const privateRoutes = data.privateCoverage.spaces.filter(room => room.accessConfigured).flatMap(room => room.routes.flatMap(privateOffer => {
    const route = publicRoutes.find(item => item.channel.channelId === privateOffer.channelId &&
      (item.plan?.planId ?? null) === (privateOffer.planId ?? null));
    if (!route) return [];
    const scope: LocalKeyRouteScope = {
      ...route.scope, scopeType: ROUTE_SCOPE_TYPE.PRIVATE_SPACE, privateSpaceId: room.privateSpaceId, privateSpaceCode: room.spaceCode,
    };
    return [{
      ...route, id: scopeKey(scope), scope, room, privateOffer, reference: undefined,
      publicRouteId: route.id,
      information: data.privateInformation.find(item => item.privateSpaceId === room.privateSpaceId &&
        item.channelId === privateOffer.channelId && (item.planId ?? null) === (privateOffer.planId ?? null)),
      models: route.models.filter(model => privateOffer.offeredAllModelsAllowed || privateOffer.offeredModels.includes(model.model)),
    }];
  }));
  return [...publicRoutes, ...privateRoutes];
}

export function makeDraft(routes: Route[], policy: PlatformPolicy): Draft {
  return Object.fromEntries(routes.map(route => {
    const savedScope = policy.routeSelection?.scopes.find(scope => scopeKey(scope) === route.id);
    if (route.room) return [route.id, {
      enabled: Boolean(savedScope), all: savedScope?.allModelsAllowed ?? false, ratio: "",
      models: Object.fromEntries(route.models.filter(model => savedScope?.models.includes(model.model)).map(model => [model.modelId, ""])),
    }];
    const channel = policy.channelPolicies.find(item => item.channelId === route.channel.channelId);
    const rule = channel && (route.plan
      ? channel.plans.find(item => item.planId === route.plan?.planId)
      : { ...channel, models: channel.channelModels });
    const models = Object.fromEntries(rule?.models.map(model => [model.modelId, percentage(model.priceRatio)]) ?? []);
    return [route.id, {
      enabled: Boolean(rule?.allModelsAllowed || Object.keys(models).length), all: rule?.allModelsAllowed ?? false,
      ratio: percentage(rule?.priceRatio ?? channel?.priceRatio), models,
    }];
  }));
}

export function makeOrder(routes: Route[], policy: PlatformPolicy) {
  return [...new Set([...(policy.routeSelection?.scopes.map(scopeKey) ?? []), ...routes.map(route => route.id)])];
}

export function hasModel(choice: ChoiceRule, model: Model) {
  return choice.enabled && (choice.all || Object.hasOwn(choice.models, model.modelId));
}

export function removeModels(route: Route, choice: ChoiceRule, removed: readonly string[]): ChoiceRule {
  const models = choice.all ? Object.fromEntries(route.models.map(model => [model.modelId, choice.models[model.modelId] ?? ""])) : { ...choice.models };
  for (const id of removed) delete models[id];
  return { ...choice, all: false, enabled: Object.keys(models).length > 0, models };
}

export type CapacityConflict = {
  id: string; model: Model;
  candidates: { route: Route; modelId: string; tokens: number }[];
};

export function capacityConflicts(routes: Route[], draft: Draft) {
  const groups = new Map<string, CapacityConflict>();
  for (const route of routes) {
    for (const model of route.models) {
      if (!hasModel(draft[route.id], model) || !model.maxInputTokens) continue;
      const id = `${route.provider.providerCode}/${model.model}`;
      const group = groups.get(id) ?? { id, model, candidates: [] };
      group.candidates.push({ route, modelId: model.modelId, tokens: model.maxInputTokens });
      groups.set(id, group);
    }
  }
  return [...groups.values()].filter(({ candidates }) => new Set(candidates.map(candidate => candidate.tokens)).size > 1);
}

export function resolveCapacity(draft: Draft, conflicts: CapacityConflict[], retained: Record<string, number>) {
  const resolved = { ...draft };
  for (const conflict of conflicts) {
    for (const candidate of conflict.candidates) {
      if (candidate.tokens === retained[conflict.id]) continue;
      const { route, modelId } = candidate;
      resolved[route.id] = removeModels(route, resolved[route.id], [modelId]);
    }
  }
  return resolved;
}

export function routingUpdate(routes: Route[], draft: Draft, saved: Draft, policy: PlatformPolicy, order: string[], mode: Mode) {
  const channels = new Map(policy.channelPolicies.map(channel => [channel.channelId, channel]));
  const savedScopes = new Map(policy.routeSelection?.scopes.map(scope => [scopeKey(scope), scope]));
  const routesById = new Map(routes.map(route => [route.id, route]));
  let channelsChanged = false;
  const scopes = order.flatMap((id, sortOrder) => {
    const route = routesById.get(id);
    if (!route) {
      const scope = savedScopes.get(id);
      return scope ? [scope] : [];
    }
    const choice = draft[id];
    const models = route.models.filter(model => Object.hasOwn(choice.models, model.modelId));
    if (!route.room && choice !== saved[id] && (choice.enabled || saved[id].enabled)) {
      channelsChanged = true;
      const channel = { ...(channels.get(route.channel.channelId) ?? {
        llmProviderId: route.provider.llmProviderId, channelId: route.channel.channelId, plans: [], channelModels: [],
        priceRatio: null, allModelsAllowed: false, sortOrder,
      }) };
      const modelPolicies = Object.entries(choice.models).filter(([, value]) => !choice.all || value !== "")
        .map(([modelId, value], index) => ({ modelId, priceRatio: ratio(value), sortOrder: index }));
      if (route.plan) {
        const oldPlan = channel.plans.find(item => item.planId === route.plan?.planId);
        channel.plans = channel.plans.filter(item => item.planId !== route.plan?.planId);
        if (choice.enabled) channel.plans.push({
          planId: route.plan.planId, priceRatio: ratio(choice.ratio), allModelsAllowed: choice.all,
          models: modelPolicies, sortOrder: oldPlan?.sortOrder ?? sortOrder,
        });
        if (channel.plans.length || channel.allModelsAllowed || channel.channelModels.length) channels.set(channel.channelId, channel);
        else channels.delete(channel.channelId);
      } else if (choice.enabled) {
        channels.set(channel.channelId, { ...channel, priceRatio: ratio(choice.ratio), allModelsAllowed: choice.all, channelModels: modelPolicies });
      } else {
        channels.delete(channel.channelId);
      }
    }
    if (!choice.enabled) return [];
    return [route.room ? { ...route.scope, allModelsAllowed: choice.all, models: models.map(model => model.model) } : route.scope];
  });
  const selection = mode === ROUTE_SELECTION_MODE.ORDERED || scopes.some(scope => scope.scopeType === ROUTE_SCOPE_TYPE.PRIVATE_SPACE) ? scopes : [];
  return { channelPolicies: channelsChanged ? [...channels.values()] : undefined, routeSelection: { mode, scopes: selection } };
}
