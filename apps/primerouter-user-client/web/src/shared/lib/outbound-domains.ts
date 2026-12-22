import type { UpstreamDomainPolicy } from "../api/types";

export const OFFICIAL_PROVIDER_DOMAIN_PRESETS: ReadonlyArray<{
  providerCode: string;
  label: string;
  domains: readonly string[];
}> = [
  { providerCode: "anthropic", label: "Anthropic", domains: ["anthropic.com", "claude.ai", "claude.com"] },
  { providerCode: "openai", label: "OpenAI", domains: ["openai.com", "chatgpt.com"] },
  { providerCode: "antigravity", label: "Google / Antigravity", domains: ["googleapis.com", "google.com"] },
  { providerCode: "deepseek", label: "DeepSeek", domains: ["deepseek.com"] },
  { providerCode: "kiro", label: "Kiro", domains: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"] }
];

const PROVIDER_PRESET_MAP: Record<string, readonly string[]> = {
  anthropic: ["anthropic.com", "claude.ai", "claude.com"],
  claude: ["anthropic.com", "claude.ai", "claude.com"],
  openai: ["openai.com", "chatgpt.com"],
  chatgpt: ["openai.com", "chatgpt.com"],
  google: ["googleapis.com", "google.com"],
  antigravity: ["googleapis.com", "google.com"],
  deepseek: ["deepseek.com"],
  kiro: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"],
  kiro_cpa: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"]
};

export function normalizeDomainList(domains?: readonly string[] | null): string[] {
  if (!domains?.length) return [];
  const seen = new Set<string>();
  const result: string[] = [];
  for (const raw of domains) {
    const normalized = raw.trim().replace(/\.+$/, "").toLowerCase();
    if (!normalized || seen.has(normalized)) continue;
    seen.add(normalized);
    result.push(normalized);
  }
  return result;
}

export function presetDomainsForProvider(providerCode: string): string[] {
  const key = providerCode.trim().toLowerCase();
  return [...(PROVIDER_PRESET_MAP[key] ?? [])];
}

export function isDomainCoveredByList(domain: string, approved: readonly string[]): boolean {
  const candidate = domain.trim().replace(/\.+$/, "").toLowerCase();
  if (!candidate) return false;
  return approved.some((raw) => {
    const allowed = raw.trim().replace(/\.+$/, "").toLowerCase();
    return Boolean(allowed) && (candidate === allowed || candidate.endsWith(`.${allowed}`));
  });
}

export function normalizedUpstreamDomainPolicy(
  policy?: UpstreamDomainPolicy | null
): Required<UpstreamDomainPolicy> {
  const confirmedDomains = normalizeDomainList(policy?.confirmedDomains);
  const confirmedDomainsByProvider: Record<string, string[]> = {};
  for (const [provider, domains] of Object.entries(policy?.confirmedDomainsByProvider ?? {})) {
    const key = provider.trim().toLowerCase();
    if (!key) continue;
    const cleaned = normalizeDomainList(domains);
    if (cleaned.length > 0) {
      confirmedDomainsByProvider[key] = cleaned;
    }
  }
  const confirmedOrgIds: string[] = [];
  for (const raw of policy?.confirmedOrgIds ?? []) {
    const trimmed = raw.trim();
    if (trimmed && !confirmedOrgIds.includes(trimmed)) {
      confirmedOrgIds.push(trimmed);
    }
  }
  return {
    confirmedDomains,
    confirmedDomainsByProvider,
    confirmedOrgIds
  };
}

export function approvedDomainsForProvider(
  providerCode: string,
  userPolicy?: UpstreamDomainPolicy | null
): string[] {
  const key = providerCode.trim().toLowerCase();
  return normalizeDomainList([
    ...presetDomainsForProvider(key),
    ...(userPolicy?.confirmedDomains ?? []),
    ...(userPolicy?.confirmedDomainsByProvider?.[key] ?? [])
  ]);
}

export function unapprovedDomainsForProvider(
  providerCode: string,
  candidateDomains: readonly string[],
  userPolicy?: UpstreamDomainPolicy | null
): string[] {
  const candidates = normalizeDomainList(candidateDomains);
  if (!candidates.length) return [];
  const approved = approvedDomainsForProvider(providerCode, userPolicy);
  if (!approved.length) return candidates;
  return candidates.filter((domain) => !isDomainCoveredByList(domain, approved));
}

export function isOrgLocallyConfirmed(
  orgId: string | null | undefined,
  userPolicy?: UpstreamDomainPolicy | null
): boolean {
  const trimmed = orgId?.trim();
  if (!trimmed) return false;
  return Boolean(userPolicy?.confirmedOrgIds?.some((entry) => entry.trim() === trimmed));
}

export function appendProviderConfirmedDomains(
  policy: UpstreamDomainPolicy | null | undefined,
  providerCode: string,
  domains: readonly string[]
): UpstreamDomainPolicy {
  const current = normalizedUpstreamDomainPolicy(policy);
  const key = providerCode.trim().toLowerCase();
  const merged = normalizeDomainList([
    ...(current.confirmedDomainsByProvider[key] ?? []),
    ...domains
  ]);
  return {
    ...current,
    confirmedDomainsByProvider: key && merged.length
      ? { ...current.confirmedDomainsByProvider, [key]: merged }
      : current.confirmedDomainsByProvider
  };
}

export function appendConfirmedOrgId(
  policy: UpstreamDomainPolicy | null | undefined,
  orgId: string
): UpstreamDomainPolicy {
  const current = normalizedUpstreamDomainPolicy(policy);
  const trimmed = orgId.trim();
  if (!trimmed || current.confirmedOrgIds.includes(trimmed)) return current;
  return {
    ...current,
    confirmedOrgIds: [...current.confirmedOrgIds, trimmed]
  };
}
