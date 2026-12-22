import { browserError } from '../api';
import type { Locale } from "../constants/locale";
import type { LlmProviderChannelTreeView, LlmProviderChannelView } from "../api";
import { ENTERPRISE_CUSTOM_PROVIDER_GROUP } from "./llm-provider-channel-catalog";

export type LlmProviderCode = string;
export type LlmProviderFilter = "all" | LlmProviderCode;
export type SourceType =
  | "apiKey"
  | "codexAuth"
  | "claudeAuth"
  | "antigravityAuth"
  | "kiroAuth";
export type AppLanguage = Locale;
export type Translate = (key: string, options?: Record<string, unknown>) => string;

export function providerOptionsFromCatalog(catalog: LlmProviderChannelTreeView[], t: Translate) {
  return catalog.map((provider) => ({ value: provider.llmProviderCode, label: llmProviderLabel(provider.llmProviderCode, t, catalog) }));
}

export function sourceTypesForChannel(channel: LlmProviderChannelView | undefined): SourceType[] {
  const modes = channel?.credentialAuthModes ?? [];
  const sources: SourceType[] = [];
  if (modes.includes("apiKey")) sources.push("apiKey");
  if (modes.includes("codex") || modes.includes("codexPat")) sources.push("codexAuth");
  if (modes.includes("claudeOAuth") || modes.includes("claudeSetupToken")) sources.push("claudeAuth");
  if (modes.includes("antigravity_oauth")) {
    sources.push("antigravityAuth");
  }
  if (modes.includes("kiroCpaOAuth") || channel?.channelCode === "kiro_cpa") {
    sources.push("kiroAuth");
  }
  return sources;
}

export const supportedLanguages: Array<{ code: AppLanguage; flag: string }> = [
  { code: "en", flag: "us" },
  { code: "zh", flag: "cn" },
  { code: "ru", flag: "ru" }
];

export function optional(value: string) {
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

export function sourceTypeLabel(sourceType: SourceType, t: Translate) {
  switch (sourceType) {
    case "apiKey":
      return t("upload:apiKey");
    case "codexAuth":
      return t("upload:codexAuth");
    case "claudeAuth":
      return t("upload:claudeAuth");
    case "antigravityAuth":
      return t("upload:antigravityAuth");
    case "kiroAuth":
      return t("upload:kiroAuth");
  }
}

export function llmProviderLabel(llmProviderCode: LlmProviderCode, t: Translate, catalog: LlmProviderChannelTreeView[] = []) {
  if (llmProviderCode === ENTERPRISE_CUSTOM_PROVIDER_GROUP) return t("byok:sourceCustom");
  return catalog.find((provider) => provider.llmProviderCode === llmProviderCode)?.displayName || llmProviderCode;
}

export function requireLlmProviderCode(value: unknown): LlmProviderCode {
  if (typeof value === "string" && value.trim()) {
    return value.trim();
  }
  throw browserError("PARTNER_WEB_LLM_PROVIDER_CODE_INVALID");
}

export function languageName(language: AppLanguage, t: Translate) {
  return t(`languages:${language}`);
}
