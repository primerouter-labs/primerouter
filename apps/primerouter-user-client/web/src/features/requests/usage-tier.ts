import type { UsageRecord } from "../../shared/api/types";
import { SERVICE_TIER } from "../../shared/constants/domain";

export const usageServiceTiers = [
  SERVICE_TIER.STANDARD,
  SERVICE_TIER.FAST,
  SERVICE_TIER.ULTRAFAST,
  SERVICE_TIER.FLEX,
  SERVICE_TIER.AUTO,
  SERVICE_TIER.STANDARD_ONLY,
] as const;

export function usageServiceTier(request: UsageRecord) {
  const value = (request.billedServiceTier?.trim() || request.chargeBreakdown?.serviceTier?.trim() ||
    request.actualServiceTier?.trim())?.toLowerCase();
  if (value === SERVICE_TIER.DEFAULT) return SERVICE_TIER.STANDARD;
  if (value === SERVICE_TIER.PRIORITY) return SERVICE_TIER.FAST;
  return value;
}
