import type { PartnerProxyView } from "../api";
import { EFFECTIVE_PROXY_KIND, PARTNER_PROXY_FALLBACK_MODE } from "../constants/domain";

export type EffectiveProxy =
  | { kind: typeof EFFECTIVE_PROXY_KIND.PROXY; proxy: PartnerProxyView }
  | { kind: typeof EFFECTIVE_PROXY_KIND.DIRECT }
  | { kind: typeof EFFECTIVE_PROXY_KIND.UNAVAILABLE };

export function resolveEffectiveProxy(
  configuredProxyId: string | null | undefined,
  proxies: PartnerProxyView[],
  nowUnix = Date.now() / 1_000
): EffectiveProxy {
  if (!configuredProxyId) return { kind: EFFECTIVE_PROXY_KIND.DIRECT };
  const byId = new Map(proxies.map((proxy) => [proxy.proxyId, proxy]));
  const visited = new Set<string>();
  let proxyId: string | null = configuredProxyId;
  while (proxyId) {
    if (visited.has(proxyId)) return { kind: EFFECTIVE_PROXY_KIND.UNAVAILABLE };
    visited.add(proxyId);
    const proxy = byId.get(proxyId);
    if (!proxy || !proxy.enabled) return { kind: EFFECTIVE_PROXY_KIND.UNAVAILABLE };
    if (!proxy.expiresAtUnix || nowUnix < proxy.expiresAtUnix) return { kind: EFFECTIVE_PROXY_KIND.PROXY, proxy };
    if (proxy.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.DIRECT) return { kind: EFFECTIVE_PROXY_KIND.DIRECT };
    if (proxy.fallbackMode !== PARTNER_PROXY_FALLBACK_MODE.PROXY) return { kind: EFFECTIVE_PROXY_KIND.UNAVAILABLE };
    proxyId = proxy.fallbackProxyId;
  }
  return { kind: EFFECTIVE_PROXY_KIND.UNAVAILABLE };
}

export function isProxyExpiringSoon(proxy: PartnerProxyView, nowUnix = Date.now() / 1_000) {
  if (!proxy.expiresAtUnix || proxy.expiresAtUnix <= nowUnix || proxy.expiryWarnDays <= 0) return false;
  return proxy.expiresAtUnix - nowUnix <= proxy.expiryWarnDays * 86_400;
}

export function isFailClosedProxy(proxyId: string, proxies: PartnerProxyView[]) {
  const byId = new Map(proxies.map((proxy) => [proxy.proxyId, proxy]));
  const visited = new Set<string>();
  let currentId: string | null = proxyId;
  while (currentId) {
    if (visited.has(currentId)) return false;
    visited.add(currentId);
    const proxy = byId.get(currentId);
    if (!proxy?.enabled || proxy.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.DIRECT) return false;
    if (proxy.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.NONE) return true;
    if (!proxy.fallbackProxyId) return false;
    currentId = proxy.fallbackProxyId;
  }
  return false;
}

export function proxyExitSummary(proxy: PartnerProxyView) {
  return [proxy.observedExitIp ?? `${proxy.host}:${proxy.port}`, proxyExitLocation(proxy)]
    .filter(Boolean)
    .join(" · ");
}

export function proxyExitLocation(proxy: PartnerProxyView) {
  const parts = [proxy.countryCode, proxy.country, proxy.region, proxy.city]
    .filter((value): value is string => Boolean(value?.trim()));
  const seen = new Set<string>();
  return parts.filter((value) => {
    const normalized = value.trim().toLocaleLowerCase();
    if (seen.has(normalized)) return false;
    seen.add(normalized);
    return true;
  }).join(" · ");
}
