import type { UpstreamDomainPolicy } from "../api/types";
import { PROVIDER_CODE, PROVIDER_CODE_ALIAS } from "../constants/domain";

export const OFFICIAL_PROVIDER_DOMAIN_PRESETS: ReadonlyArray<{
  providerCode: string;
  label: string;
  domains: readonly string[];
}> = [
  { providerCode: PROVIDER_CODE.ANTHROPIC, label: "Anthropic", domains: ["anthropic.com", "claude.ai", "claude.com"] },
  { providerCode: PROVIDER_CODE.OPENAI, label: "OpenAI", domains: ["openai.com", "chatgpt.com"] },
  { providerCode: PROVIDER_CODE.ANTIGRAVITY, label: "Google / Antigravity", domains: ["googleapis.com", "google.com"] },
  { providerCode: PROVIDER_CODE.DEEPSEEK, label: "DeepSeek", domains: ["deepseek.com"] },
  { providerCode: PROVIDER_CODE.KIRO, label: "Kiro", domains: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"] }
];

const PROVIDER_PRESET_MAP: Record<string, readonly string[]> = {
  [PROVIDER_CODE.ANTHROPIC]: ["anthropic.com", "claude.ai", "claude.com"],
  [PROVIDER_CODE_ALIAS.CLAUDE]: ["anthropic.com", "claude.ai", "claude.com"],
  [PROVIDER_CODE.OPENAI]: ["openai.com", "chatgpt.com"],
  [PROVIDER_CODE_ALIAS.CHATGPT]: ["openai.com", "chatgpt.com"],
  [PROVIDER_CODE.GOOGLE]: ["googleapis.com", "google.com"],
  [PROVIDER_CODE.ANTIGRAVITY]: ["googleapis.com", "google.com"],
  [PROVIDER_CODE.DEEPSEEK]: ["deepseek.com"],
  [PROVIDER_CODE.KIRO]: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"],
  [PROVIDER_CODE_ALIAS.KIRO_CPA]: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"]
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
