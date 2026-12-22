import type { ModelEffortVariant } from "../api";

export type EffortVariantModelItem = {
  model: string;
  displayName: string;
  effortVariant?: ModelEffortVariant | null;
};

export type EffortModelGroup<T extends EffortVariantModelItem> = {
  key: string;
  modelId: string;
  displayName: string;
  aggregated: boolean;
  variants: T[];
  defaultVariant: T;
};

const EFFORT_ORDER: Record<string, number> = {
  low: 0,
  medium: 1,
  high: 2,
  xhigh: 3
};

export function effortLevelRank(effort: string): number {
  const normalized = effort.trim().toLowerCase();
  return normalized in EFFORT_ORDER ? EFFORT_ORDER[normalized] : 99;
}

export function effortLevelLabel(effort: string): string {
  switch (effort.trim().toLowerCase()) {
    case "low":
      return "Low";
    case "medium":
      return "Medium";
    case "high":
      return "High";
    case "xhigh":
      return "Extra";
    default:
      return effort;
  }
}

export function groupModelsByEffortVariant<T extends EffortVariantModelItem>(
  items: readonly T[]
): EffortModelGroup<T>[] {
  const standaloneModelIds = new Set(
    items.filter((item) => !item.effortVariant).map((item) => item.model)
  );
  const groups: EffortModelGroup<T>[] = [];
  const groupsByBaseModel = new Map<string, EffortModelGroup<T>>();

  for (const item of items) {
    const variant = item.effortVariant;
    if (variant && !standaloneModelIds.has(variant.baseModel)) {
      const existing = groupsByBaseModel.get(variant.baseModel);
      if (existing) {
        existing.variants.push(item);
      } else {
        const group: EffortModelGroup<T> = {
          key: variant.baseModel,
          modelId: variant.baseModel,
          displayName: variant.baseDisplayName || item.displayName,
          aggregated: true,
          variants: [item],
          defaultVariant: item
        };
        groupsByBaseModel.set(variant.baseModel, group);
        groups.push(group);
      }
      continue;
    }

    groups.push({
      key: item.model,
      modelId: item.model,
      displayName: item.displayName,
      aggregated: false,
      variants: [item],
      defaultVariant: item
    });
  }

  for (const group of groups) {
    if (!group.aggregated) continue;
    group.variants.sort((left, right) => {
      const leftEffort = left.effortVariant?.effort ?? "";
      const rightEffort = right.effortVariant?.effort ?? "";
      return (
        effortLevelRank(leftEffort) - effortLevelRank(rightEffort) ||
        left.model.localeCompare(right.model)
      );
    });
    group.defaultVariant =
      group.variants.find((variant) => variant.effortVariant?.isDefault) ??
      group.variants[0];
  }

  return groups;
}
