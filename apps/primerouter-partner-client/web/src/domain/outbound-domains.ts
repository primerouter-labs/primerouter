import {
  PartnerWebApiError,
  type LlmProviderChannelTreeView,
  type LlmProviderChannelView,
  type LocalLoginProvider
} from "../api";
import {
  CHANNEL_TYPE_CODE,
  LOCAL_LOGIN_PROVIDER,
  PROVIDER_CODE,
  SUBSCRIPTION_CHANNEL_CODE,
} from "../constants/domain";
import { ApiErrorCode } from "../constants/error-codes";
import { BizCodes } from "../i18n/generated/biz-codes";

const PROVIDER_PRESET_DOMAINS: Record<string, readonly string[]> = {
  [PROVIDER_CODE.ANTHROPIC]: ["anthropic.com", "claude.ai", "claude.com"],
  claude: ["anthropic.com", "claude.ai", "claude.com"],
  [PROVIDER_CODE.OPENAI]: ["openai.com", "chatgpt.com"],
  chatgpt: ["openai.com", "chatgpt.com"],
  [PROVIDER_CODE.GOOGLE]: ["googleapis.com", "google.com"],
  [PROVIDER_CODE.ANTIGRAVITY]: ["googleapis.com", "google.com"],
  [PROVIDER_CODE.DEEPSEEK]: ["deepseek.com"],
  [PROVIDER_CODE.KIRO]: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"],
  [SUBSCRIPTION_CHANNEL_CODE.KIRO_CPA]: ["kiro.dev", "amazonaws.com", "awsapps.com", "aws.dev"]
};

const OFFICIAL_API_KEY_EXACT_HOSTS: Record<string, readonly string[]> = {
  [PROVIDER_CODE.ANTHROPIC]: ["api.anthropic.com"],
  claude: ["api.anthropic.com"],
  [PROVIDER_CODE.OPENAI]: ["api.openai.com"],
  chatgpt: ["api.openai.com"],
  [PROVIDER_CODE.GOOGLE]: ["generativelanguage.googleapis.com", "aiplatform.googleapis.com"],
  [PROVIDER_CODE.ANTIGRAVITY]: ["generativelanguage.googleapis.com", "aiplatform.googleapis.com"],
  [PROVIDER_CODE.DEEPSEEK]: ["api.deepseek.com"]
};

const DOMAIN_TOKEN_PATTERN = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$/;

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
  return [...(PROVIDER_PRESET_DOMAINS[key] ?? [])];
}

export function officialApiKeyExactHosts(providerCode: string): string[] {
  const key = providerCode.trim().toLowerCase();
  return [...(OFFICIAL_API_KEY_EXACT_HOSTS[key] ?? [])];
}

export function extractHostsFromExecutionConfig(
  executionConfig?: Record<string, unknown> | null
): string[] {
  if (!executionConfig || typeof executionConfig !== "object") return [];
  const urls: string[] = [];
  const endpoints = executionConfig.endpoints;
  if (Array.isArray(endpoints)) {
    for (const endpoint of endpoints) {
      if (endpoint && typeof endpoint === "object") {
        const url = (endpoint as Record<string, unknown>).url;
        if (typeof url === "string" && url.trim()) urls.push(url.trim());
      }
    }
  }
  const modelsUrl = executionConfig.modelsUrl;
  if (typeof modelsUrl === "string" && modelsUrl.trim()) {
    urls.push(modelsUrl.trim());
  }
  const hosts: string[] = [];
  for (const rawUrl of urls) {
    try {
      const hostname = new URL(rawUrl).hostname.trim().replace(/\.+$/, "").toLowerCase();
      if (hostname && !hosts.includes(hostname)) hosts.push(hostname);
    } catch {
      // Ignore unparseable URL entries in display metadata.
    }
  }
  return hosts;
}

export function channelAllowedOutboundDomains(
  channel?: LlmProviderChannelView | null,
  enterpriseByok = false
): string[] {
  if (!channel) return [];
  if (enterpriseByok) {
    if (!channel.customChannelId) {
      const officialHosts = officialApiKeyExactHosts(channel.llmProviderCode);
      if (officialHosts.length) return officialHosts;
    }
    return normalizeDomainList(channel.allowedUpstreamDomains);
  }
  const configured = normalizeDomainList(channel.allowedUpstreamDomains);
  if (configured.length) return configured;
  return presetDomainsForProvider(channel.llmProviderCode);
}

export function localLoginChannelForProvider(
  provider: LocalLoginProvider,
  catalog: LlmProviderChannelTreeView[]
): { providerCode: string; channelCode: string; channel: LlmProviderChannelView | null } {
  const target = localLoginProviderTarget(provider);
  const entry = catalog.find(
    (item) => item.llmProviderCode.trim().toLowerCase() === target.providerCode
  );
  const channel = entry?.channels.find(
    (item) => item.channelCode.trim().toLowerCase() === target.channelCode
  ) ?? entry?.channels.find((item) => item.channelTypeCode === CHANNEL_TYPE_CODE.SUBSCRIPTION) ?? null;
  return { ...target, channel };
}

export function localLoginChannelAllowedDomains(
  provider: LocalLoginProvider,
  catalog: LlmProviderChannelTreeView[]
): string[] {
  const { providerCode, channel } = localLoginChannelForProvider(provider, catalog);
  const configured = normalizeDomainList(channel?.allowedUpstreamDomains);
  if (configured.length) return configured;
  return presetDomainsForProvider(providerCode);
}

function localLoginProviderTarget(provider: LocalLoginProvider): {
  providerCode: string;
  channelCode: string;
} {
  switch (provider) {
    case LOCAL_LOGIN_PROVIDER.CODEX:
      return { providerCode: PROVIDER_CODE.OPENAI, channelCode: SUBSCRIPTION_CHANNEL_CODE.CODEX };
    case LOCAL_LOGIN_PROVIDER.CLAUDE:
    case LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP:
      return { providerCode: PROVIDER_CODE.ANTHROPIC, channelCode: SUBSCRIPTION_CHANNEL_CODE.CLAUDE_OAUTH };
    case LOCAL_LOGIN_PROVIDER.ANTIGRAVITY:
      return { providerCode: PROVIDER_CODE.ANTIGRAVITY, channelCode: SUBSCRIPTION_CHANNEL_CODE.ANTIGRAVITY_OAUTH };
    case LOCAL_LOGIN_PROVIDER.KIRO:
      return { providerCode: PROVIDER_CODE.KIRO, channelCode: SUBSCRIPTION_CHANNEL_CODE.KIRO_CPA };
  }
}

export function isDomainCoveredByList(domain: string, approved: readonly string[]): boolean {
  const candidate = domain.trim().replace(/\.+$/, "").toLowerCase();
  if (!candidate) return false;
  return approved.some((raw) => {
    const allowed = raw.trim().replace(/\.+$/, "").toLowerCase();
    return Boolean(allowed) && (candidate === allowed || candidate.endsWith(`.${allowed}`));
  });
}

export function hasNonPresetDomains(providerCode: string, domains: readonly string[]): boolean {
  const cleaned = normalizeDomainList(domains);
  if (!cleaned.length) return false;
  const presets = presetDomainsForProvider(providerCode);
  if (!presets.length) return true;
  return cleaned.some((domain) => !isDomainCoveredByList(domain, presets));
}

export function isOutboundDomainPolicyError(error: unknown): boolean {
  return (
    error instanceof PartnerWebApiError &&
    (error.errorCode === ApiErrorCode.PARTNER_CLIENT_TEE_TRUST_POLICY_DENIED ||
      error.bizCode === BizCodes.PARTNER_CLIENT_TEE_TRUST_POLICY_DENIED)
  );
}

export function extractCandidateDomainsFromError(error: unknown): string[] {
  const messages: string[] = [];
  if (error instanceof PartnerWebApiError) {
    if (error.message) messages.push(error.message);
    if (error.failure.identity.message) messages.push(error.failure.identity.message);
    error.failure.causes?.forEach((cause) => {
      if (cause.identity.message) messages.push(cause.identity.message);
    });
    if (error.failure.params) {
      for (const value of Object.values(error.failure.params)) {
        if (typeof value === "string") messages.push(value);
      }
    }
  } else if (error instanceof Error && error.message) {
    messages.push(error.message);
  }

  for (const text of messages) {
    const bracketMatches = text.matchAll(/\[([^\]]+)\]/g);
    for (const match of bracketMatches) {
      const tokens = match[1]
        .split(",")
        .map((item) => item.trim().replace(/\.+$/, "").toLowerCase())
        .filter((item) => DOMAIN_TOKEN_PATTERN.test(item));
      if (tokens.length > 0) {
        return normalizeDomainList(tokens);
      }
    }
  }
  return [];
}

export function resolveCandidateDomainsForError(
  error: unknown,
  fallbackDomains: readonly string[]
): string[] {
  const fromError = extractCandidateDomainsFromError(error);
  if (fromError.length > 0) return fromError;
  return normalizeDomainList(fallbackDomains);
}
