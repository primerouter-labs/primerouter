import type {
  PartnerLlmAccountLifecycleView,
  OrgCustomChannelView,
  LlmProviderChannelTreeView
} from "../api";
import type { Translate } from "./llm-provider";
import {
  CATALOG_RECORD_STATUS,
  CHANNEL_TYPE_CODE,
  CREDENTIAL_AUTH_MODE,
  PROVIDER_CODE,
} from "../constants/domain";
import { extractHostsFromExecutionConfig, normalizeDomainList } from "./outbound-domains";

export const ENTERPRISE_CUSTOM_PROVIDER_GROUP = "custom";

export function accountProviderGroupCode(row: PartnerLlmAccountLifecycleView) {
  return row.remote?.customChannelId ? ENTERPRISE_CUSTOM_PROVIDER_GROUP : row.llmProviderCode;
}

export function organizationAccountCatalog(catalog: LlmProviderChannelTreeView[], customChannels: OrgCustomChannelView[], customSourceLabel: string): LlmProviderChannelTreeView[] {
  const providers = catalog.filter((provider) => provider.llmProviderCode !== ENTERPRISE_CUSTOM_PROVIDER_GROUP).map((provider) => ({
    ...provider,
    channels: provider.channels.filter((channel) => channel.channelTypeCode === CHANNEL_TYPE_CODE.API_KEY && channel.credentialAuthModes.includes(CREDENTIAL_AUTH_MODE.API_KEY))
      .map((channel) => ({ ...channel, plans: [], credentialAuthModes: [CREDENTIAL_AUTH_MODE.API_KEY] })),
  }));
  // This is a source group in the account UI. Each channel retains its real
  // provider identity for provisioning; protocol names never determine ownership.
  const custom: LlmProviderChannelTreeView = {
    llmProviderCode: ENTERPRISE_CUSTOM_PROVIDER_GROUP,
    displayName: customSourceLabel,
    sortOrder: 0,
    channels: customChannels.filter((channel) => channel.status === CATALOG_RECORD_STATUS.ACTIVE).map((channel) => {
      const allowedUpstreamDomains = normalizeDomainList(channel.allowedUpstreamDomains);
      return {
        channelId: channel.id, customChannelId: channel.id, llmProviderCode: channel.llmProviderCode,
        channelTypeId: "", channelTypeCode: CHANNEL_TYPE_CODE.API_KEY, channelTypeDisplayName: "API Key", channelCode: channel.code,
        displayName: channel.name, status: channel.status, sortOrder: 0, plans: [], credentialAuthModes: [CREDENTIAL_AUTH_MODE.API_KEY],
        allowedUpstreamDomains: allowedUpstreamDomains.length
          ? allowedUpstreamDomains
          : extractHostsFromExecutionConfig(channel.executionConfig),
      };
    }),
  };
  return [...providers, custom].filter((provider) => provider.channels.length > 0);
}

export function providerDisplayNameFromCatalog(
  llmProviderCode: string,
  catalog: LlmProviderChannelTreeView[],
  t?: Translate,
  fallbackName?: string | null
) {
  if (llmProviderCode === ENTERPRISE_CUSTOM_PROVIDER_GROUP && t) return t("byok:sourceCustom");
  return catalog.find((entry) => sameCode(entry.llmProviderCode, llmProviderCode))?.displayName
    || fallbackName?.trim()
    || (sameCode(llmProviderCode, PROVIDER_CODE.GOOGLE) ? "Google Gemini" : llmProviderCode);
}

export function channelDisplayNameFromCatalog(
  row: PartnerLlmAccountLifecycleView,
  catalog: LlmProviderChannelTreeView[]
) {
  const channel = findLifecycleChannel(row, catalog);
  if (channel) {
    return channel.displayName;
  }
  return row.remote?.channelName?.trim() || row.channelCode || row.local?.channelCode || "-";
}

export function channelTypeLabelFromCatalog(
  row: PartnerLlmAccountLifecycleView,
  catalog: LlmProviderChannelTreeView[],
  t: Translate
) {
  const channel = findLifecycleChannel(row, catalog);
  const channelTypeCode = (channel?.channelTypeCode || row.remote?.channelTypeCode || "").trim().toUpperCase();
  if (channelTypeCode === CHANNEL_TYPE_CODE.SUBSCRIPTION) {
    return t("accounts:channelTypeSubscription");
  }
  if (channelTypeCode === CHANNEL_TYPE_CODE.API_KEY) {
    return t("accounts:channelTypeApiKey");
  }
  return channel?.channelTypeDisplayName || row.remote?.channelTypeDisplayName || channel?.channelTypeCode || row.remote?.channelTypeCode || null;
}

function findLifecycleChannel(
  row: PartnerLlmAccountLifecycleView,
  catalog: LlmProviderChannelTreeView[]
) {
  const llmProviderCode = row.llmProviderCode;
  const channelId = row.channelId;
  const channelCode = row.channelCode || row.local?.channelCode;
  if (row.remote?.customChannelId) {
    return catalog.flatMap((entry) => entry.channels)
      .find((channel) => channel.customChannelId === row.remote?.customChannelId) ?? null;
  }
  return catalog
    .find((entry) => sameCode(entry.llmProviderCode, llmProviderCode))
    ?.channels
    .find((channel) =>
      (channelId && channel.channelId === channelId) ||
      (channelCode && sameCode(channel.channelCode, channelCode))
    ) ?? null;
}

function sameCode(left: string, right: string) {
  return left.trim().toLowerCase() === right.trim().toLowerCase();
}
