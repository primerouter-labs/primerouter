import { useEffect, useState } from "react";
import type { PartnerLlmAccountRemoteView } from "../../api";

export function isRoutingHeld(account: PartnerLlmAccountRemoteView | null | undefined) {
  return Boolean(account?.routingPolicyEnabled && (account.publicRouteEnabled || account.privateSpaceIds.length > 0) && account.routingDisableAllowedAt
    && Date.parse(account.routingDisableAllowedAt) > Date.now());
}

export function useRoutingHold(account: PartnerLlmAccountRemoteView | null | undefined) {
  const until = account?.routingPolicyEnabled && (account.publicRouteEnabled || account.privateSpaceIds.length > 0) && account.routingDisableAllowedAt
    ? Date.parse(account.routingDisableAllowedAt) : 0;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    setNow(Date.now());
    if (!until || until <= Date.now()) return;
    const timer = window.setTimeout(() => setNow(Date.now()), Math.max(0, until - Date.now()) + 50);
    return () => window.clearTimeout(timer);
  }, [until]);
  return Number.isFinite(until) && until > now;
}
