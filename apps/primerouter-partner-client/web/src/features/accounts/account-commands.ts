import { browserError } from "../../api";
import {
  exchangeAntigravityCode,
  exchangeClaudeCode,
  exchangeOpenAICodexCode,
  generateAntigravityAuthUrl,
  generateClaudeCodeAuthUrl,
  generateClaudeSetupTokenAuthUrl,
  generateOpenAICodexAuthUrl,
  importKiroCredential,
  importOpenAICodexCredential,
  pollKiroDeviceAuth,
  provisionSavedPartnerLlmAccount,
  savePartnerLlmAccount,
  startKiroDeviceAuth,
  type AccountEgress,
  type AccountCommandView,
  type KiroDeviceAuthPollView,
  type LlmProviderOAuthAuthUrl,
  type OAuthAccountView,
  type PartnerCredentialRequest
} from "../../api";
import {
  ACCOUNT_PURPOSE,
  CREDENTIAL_AUTH_MODE,
  CREDENTIAL_IMPORT_FORMAT,
  CREDENTIAL_SETUP_METHOD,
  CREDENTIAL_SOURCE_TYPE,
  KIRO_AUTH_METHOD,
  LOCAL_ACCOUNT_INTENT,
} from "../../constants/domain";
import { PartnerWebErrorCode } from "../../constants/error-codes";
import { optional, type LlmProviderCode, type SourceType, type Translate } from "../../domain/llm-provider";
import type { AccountPurpose, ClaudeOAuthMode, CodexCredentialMethod } from "./account-composer";

export class CredentialSaveStageError extends Error {
  constructor(
    readonly causeError: unknown,
    readonly request: PartnerCredentialRequest,
    readonly index: number
  ) {
    super(causeError instanceof Error ? causeError.message : String(causeError), { cause: causeError });
    this.name = "CredentialSaveStageError";
  }
}

export function buildManualApiKeyRequests({
  manualSecret,
  llmProviderCode,
  channelId,
  channelCode,
  label,
  publicRouteEnabled,
  accountPurpose,
  t,
  egress,
  replacement,
  confirmedAllowedUpstreamDomains
}: {
  manualSecret: string;
  llmProviderCode: LlmProviderCode;
  channelId: string;
  channelCode: string;
  label: string;
  publicRouteEnabled: boolean;
  accountPurpose: AccountPurpose;
  t: Translate;
  egress: AccountEgress;
  replacement?: CredentialReplacement;
  confirmedAllowedUpstreamDomains?: string[];
}): PartnerCredentialRequest[] {
  const accessToken = manualSecret.trim();
  if (!accessToken) {
    throw browserError(PartnerWebErrorCode.PARTNER_WEB_API_KEY_REQUIRED);
  }
  if (/[\r\n,;]/.test(accessToken)) {
    throw browserError(PartnerWebErrorCode.PARTNER_WEB_SINGLE_API_KEY_REQUIRED);
  }
  if (!label.trim()) {
    throw browserError(PartnerWebErrorCode.PARTNER_WEB_ACCOUNT_DISPLAY_NAME_REQUIRED);
  }
  return [{
    llmProviderCode,
    channelId,
    channelCode,
    label: label.trim(),
    accessToken,
    authMode: CREDENTIAL_AUTH_MODE.API_KEY,
    moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
    initialPublicRouteEnabled: replacement
      ? undefined
      : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
    ...(confirmedAllowedUpstreamDomains?.length ? { confirmedAllowedUpstreamDomains } : {}),
    ...egress,
    ...replacement
  }];
}

export async function saveCredentialRequests(
  requests: PartnerCredentialRequest[],
  upload: boolean,
  targetWorkerName: string | null = null,
  onAccountSaved?: (saved: OAuthAccountView) => void
) {
  const savedAccounts: OAuthAccountView[] = [];
  const operations: AccountCommandView[] = [];
  for (let index = 0; index < requests.length; index += 1) {
    const request = requests[index];
    let saved: OAuthAccountView;
    try {
      saved = await savePartnerLlmAccount(request);
    } catch (error) {
      throw new CredentialSaveStageError(error, request, index);
    }
    savedAccounts.push(saved);
    onAccountSaved?.(saved);
    const operation = await queueNewlySavedCredential(saved, upload, targetWorkerName);
    if (operation) operations.push(operation);
  }
  return { savedAccounts, operations };
}

export function queueNewlySavedCredential(
  saved: OAuthAccountView,
  upload: boolean,
  targetWorkerName: string | null = null
): Promise<AccountCommandView | null> {
  // Active-account saves already queue synchronization on the server.
  return upload && saved.desiredIntent === LOCAL_ACCOUNT_INTENT.LOCAL_ONLY
    ? provisionSavedPartnerLlmAccount(saved.accountKey, targetWorkerName)
    : Promise.resolve(null);
}

export function generateLlmProviderOAuthUrl(
  sourceType: SourceType,
  claudeOAuthMode: ClaudeOAuthMode,
  _t: Translate
) {
  if (sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH) {
    return generateOpenAICodexAuthUrl();
  }
  if (sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH && claudeOAuthMode === CREDENTIAL_SETUP_METHOD.SETUP_TOKEN) {
    return generateClaudeSetupTokenAuthUrl();
  }
  if (sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH) {
    return generateClaudeCodeAuthUrl();
  }
  if (sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH) {
    return generateAntigravityAuthUrl();
  }
  throw browserError(PartnerWebErrorCode.PARTNER_WEB_OAUTH_SOURCE_UNSUPPORTED);
}

export function exchangeLlmProviderOAuthCredential(
  sourceType: SourceType,
  oauthAuth: LlmProviderOAuthAuthUrl,
  oauthCode: string,
  label: string,
  publicRouteEnabled: boolean,
  accountPurpose: AccountPurpose,
  egress: AccountEgress,
  replacement?: CredentialReplacement,
  confirmedAllowedUpstreamDomains?: string[]
) {
  const request = {
    sessionId: oauthAuth.sessionId,
    code: oauthCode,
    state: oauthAuth.state,
    redirectUri: oauthAuth.redirectUri,
    label: optional(label),
    initialPublicRouteEnabled: replacement
      ? undefined
      : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
    moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
    ...(confirmedAllowedUpstreamDomains?.length ? { confirmedAllowedUpstreamDomains } : {}),
    ...egress,
    ...replacement
  };
  if (sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH) {
    return exchangeOpenAICodexCode(request);
  }
  if (sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH) {
    return exchangeAntigravityCode(request);
  }
  return exchangeClaudeCode(request);
}

export function startKiroOAuthDeviceFlow(egress: AccountEgress, region?: string, startUrl?: string) {
  return startKiroDeviceAuth({
    ...egress,
    region: optional(region ?? ""),
    startUrl: optional(startUrl ?? "")
  });
}

export function pollKiroOAuthDeviceFlow(
  sessionId: string,
  label: string,
  publicRouteEnabled: boolean,
  accountPurpose: AccountPurpose,
  egress: AccountEgress,
  replacement?: CredentialReplacement,
  confirmedAllowedUpstreamDomains?: string[]
): Promise<KiroDeviceAuthPollView> {
  return pollKiroDeviceAuth({
    sessionId,
    label: optional(label),
    initialPublicRouteEnabled: replacement
      ? undefined
      : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
    moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
    ...(confirmedAllowedUpstreamDomains?.length ? { confirmedAllowedUpstreamDomains } : {}),
    ...egress,
    ...replacement
  });
}

export function importKiroOAuthCredential({
  format,
  content,
  region,
  startUrl,
  clientId,
  clientSecret,
  authMethod,
  label,
  publicRouteEnabled,
  accountPurpose,
  egress,
  replacement,
  confirmedAllowedUpstreamDomains
}: {
  format: typeof CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN;
  content: string;
  region?: string;
  startUrl?: string;
  clientId?: string;
  clientSecret?: string;
  authMethod?: typeof KIRO_AUTH_METHOD.IDC | typeof KIRO_AUTH_METHOD.SOCIAL;
  label: string;
  publicRouteEnabled: boolean;
  accountPurpose: AccountPurpose;
  egress: AccountEgress;
  replacement?: CredentialReplacement;
  confirmedAllowedUpstreamDomains?: string[];
}) {
  return importKiroCredential({
    format,
    content: content.trim(),
    region: optional(region ?? ""),
    startUrl: optional(startUrl ?? ""),
    clientId: optional(clientId ?? ""),
    clientSecret: optional(clientSecret ?? ""),
    authMethod,
    label: optional(label),
    initialPublicRouteEnabled: replacement
      ? undefined
      : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
    moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
    ...(confirmedAllowedUpstreamDomains?.length ? { confirmedAllowedUpstreamDomains } : {}),
    ...egress,
    ...replacement
  });
}

export function importCodexCredential(
  method: CodexCredentialMethod,
  content: string,
  label: string,
  publicRouteEnabled: boolean,
  accountPurpose: AccountPurpose,
  egress: AccountEgress,
  replacement?: CredentialReplacement,
  confirmedAllowedUpstreamDomains?: string[]
) {
  if (method === CREDENTIAL_SETUP_METHOD.OAUTH) {
    throw browserError(PartnerWebErrorCode.PARTNER_WEB_CODEX_IMPORT_METHOD_INVALID);
  }
  return importOpenAICodexCredential({
    format: method,
    content: content.trim(),
    label: optional(label),
    initialPublicRouteEnabled: replacement
      ? undefined
      : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
    moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
    ...(confirmedAllowedUpstreamDomains?.length ? { confirmedAllowedUpstreamDomains } : {}),
    ...egress,
    ...replacement
  });
}

export type CredentialReplacement = {
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
};
