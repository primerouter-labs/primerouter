import type { ClientLocalKeyRouteOption, UsageRecord } from "../../shared/api/types";

export function usageProviderNames(routes: ClientLocalKeyRouteOption[]): Map<string, string> {
  return new Map(routes.map(route => [route.providerCode, route.providerName]));
}

export function usageProviderName(record: UsageRecord, names: ReadonlyMap<string, string>): string {
  if (!record.llmProvider) return "-";
  return names.get(record.llmProvider.code) ?? (record.llmProvider.name.trim() || "-");
}

export function usageModelNames(routes: ClientLocalKeyRouteOption[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const route of routes) {
    for (const model of route.models) {
      const name = model.effortVariant?.baseDisplayName?.trim() || model.displayName.trim();
      if (!name) continue;
      names.set(JSON.stringify([route.providerCode, model.model]), name);
    }
  }
  return names;
}

export function usageModelOptionNames(routes: ClientLocalKeyRouteOption[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const route of routes) {
    for (const model of route.models) {
      const display = model.displayName.trim();
      const base = model.effortVariant?.baseDisplayName?.trim() || "";
      const name = (display && display !== model.model ? display : "") || (base && base !== model.model ? base : "");
      if (name && !names.has(model.model)) {
        names.set(model.model, name);
      }
      const baseModel = model.effortVariant?.baseModel?.trim();
      if (baseModel && base && base !== baseModel && !names.has(baseModel)) {
        names.set(baseModel, base);
      }
    }
  }
  return names;
}

export function usageModelName(record: UsageRecord, names: ReadonlyMap<string, string>): string {
  return record.model.effortVariant?.baseDisplayName?.trim()
    || names.get(JSON.stringify([record.llmProvider?.code, record.model.model]))
    || (record.model.displayName.trim() || record.model.model);
}
