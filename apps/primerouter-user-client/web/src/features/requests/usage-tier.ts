import type { UsageRecord } from "../../shared/api/types";

export const usageServiceTiers = ["standard", "fast", "ultrafast", "flex", "auto", "standard_only"] as const;

export function usageServiceTier(request: UsageRecord) {
  const value = (request.billedServiceTier?.trim() || request.chargeBreakdown?.serviceTier?.trim() ||
    request.actualServiceTier?.trim())?.toLowerCase();
  if (value === "default") return "standard";
  if (value === "priority") return "fast";
  return value;
}
