import {
  ACCOUNT_EGRESS_SOURCE,
  API_KEY_ENDPOINT_AUTH,
  CREDENTIAL_AUTH_MODE,
  CREDENTIAL_AUTH_MODE_ALIAS,
  CREDENTIAL_IMPORT_ACCOUNT_TYPE,
  CREDENTIAL_SETUP_METHOD,
  CREDENTIAL_SOURCE_TYPE,
  PARTNER_ACCOUNT_DATA_FORMAT,
  PROVIDER_CODE,
  PROVIDER_CODE_ALIAS,
  SUBSCRIPTION_CHANNEL_CODE,
  type PartnerCredentialAuthMode,
} from "../constants/domain";
import { PartnerWebErrorCode } from "../constants/error-codes";
import { browserError } from "../api";
import type { LlmProviderChannelTreeView, PartnerCredentialRequest } from "../api";
import {
  sourceTypeLabel,
  type LlmProviderCode,
  type Translate
} from "./llm-provider";

type JsonRecord = Record<string, unknown>;

export function resolveCredentialChannels(
  requests: PartnerCredentialRequest[],
  catalog: LlmProviderChannelTreeView[],
  t: Translate
): PartnerCredentialRequest[] {
  return requests.map((request, index) => {
    const channels = catalog.find((provider) => provider.llmProviderCode === request.llmProviderCode)?.channels ?? [];
    const matching = channels.filter((channel) => {
      return (!request.channelId || channel.channelId === request.channelId)
        && (!request.channelCode || channel.channelCode === request.channelCode)
        && Boolean(request.authMode)
        && channel.credentialAuthModes.includes(request.authMode!);
    });
    if (matching.length !== 1) {
      throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_CHANNEL_UNAVAILABLE, { index: index + 1 });
    }
    return { ...request, channelId: matching[0].channelId, channelCode: matching[0].channelCode };
  });
}

export function parseCredentialImport(
  text: string,
  t: Translate
): PartnerCredentialRequest[] {
  const parsed = parseJson(text);
  return parseCredentialImportValue(parsed, t);
}

function parseCredentialImportValue(parsed: unknown, t: Translate): PartnerCredentialRequest[] {
  if (Array.isArray(parsed) && parsed.some((value) => isRecord(value) && value.format === PARTNER_ACCOUNT_DATA_FORMAT)) {
    return parsed.flatMap((value) => parseCredentialImportValue(value, t));
  }
  if (isRecord(parsed) && parsed.format === PARTNER_ACCOUNT_DATA_FORMAT) {
    if (parsed.version !== 1 || !Array.isArray(parsed.accounts)) {
      throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_JSON_INVALID);
    }
    return parsed.accounts as PartnerCredentialRequest[];
  }
  const records = collectCredentialRecords(parsed);
  if (!records.length) {
    throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_MISSING);
  }
  return records.map((record, index) => {
    const tokenRecord = tokenContainer(record);
    const llmProviderCode = inferLlmProviderCode(record, tokenRecord);
    if (!llmProviderCode) {
      throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_PROVIDER_UNRECOGNIZED, { index: index + 1 });
    }
    const request = requestFromRecord(record, llmProviderCode, index, t);
    if (!request) {
      throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_RECORD_UNSUPPORTED, { index: index + 1 });
    }
    return request;
  });
}

function importedCredentialLabel(authMode: string | undefined, t: Translate) {
  switch (authMode) {
    case CREDENTIAL_AUTH_MODE.API_KEY:
      return t("upload:apiKey");
    case CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH:
      return sourceTypeLabel(CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH, t);
    case CREDENTIAL_AUTH_MODE.CLAUDE_SETUP_TOKEN:
      return t("upload:claudeOAuthSetupToken");
    case CREDENTIAL_AUTH_MODE.CODEX_PAT:
      return t("upload:codexCredentialMethodToken");
    case CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH:
      return sourceTypeLabel(CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH, t);
    case CREDENTIAL_AUTH_MODE.KIRO_CPA_OAUTH:
      return sourceTypeLabel(CREDENTIAL_SOURCE_TYPE.KIRO_AUTH, t);
    default:
      return sourceTypeLabel(CREDENTIAL_SOURCE_TYPE.CODEX_AUTH, t);
  }
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_JSON_INVALID);
  }
}

function collectCredentialRecords(value: unknown): JsonRecord[] {
  const records: JsonRecord[] = [];
  const visited = new Set<object>();
  const visit = (current: unknown) => {
    if (Array.isArray(current)) {
      if (visited.has(current)) {
        return;
      }
      visited.add(current);
      current.forEach(visit);
      return;
    }
    if (!isRecord(current)) {
      return;
    }
    if (visited.has(current)) {
      return;
    }
    visited.add(current);
    if (isSub2ApiDataAccount(current)) {
      records.push(current);
      return;
    }
    if (hasCredentialMaterial(current)) {
      records.push(current);
      return;
    }
    for (const key of ["accounts", "credentials", "data", "items", "tokens", "oauth", "claudeAiOauth"]) {
      if (key in current) {
        visit(current[key]);
      }
    }
  };
  visit(value);
  return records;
}

function requestFromRecord(
  record: JsonRecord,
  fallbackLlmProviderCode: LlmProviderCode,
  index: number,
  t: Translate
): PartnerCredentialRequest | null {
  const tokenRecord = tokenContainer(record);
  const extraRecord = getRecord(record, "extra");
  const userinfoRecord = getRecord(record, "userinfo");
  const sub2ApiAccount = isSub2ApiDataAccount(record);
  const accountType = normalizedAccountType(record, tokenRecord);
  const recordLlmProviderCode = llmProviderCodeFromRecord(record, tokenRecord);
  if (sub2ApiAccount && !recordLlmProviderCode) {
    return null;
  }
  const llmProviderCode = recordLlmProviderCode ?? fallbackLlmProviderCode;
  if (accountType && !isSupportedImportAccountType(accountType)) {
    return null;
  }
  if (accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN && llmProviderCode !== PROVIDER_CODE.ANTHROPIC) {
    return null;
  }
  const apiKey = !isOAuthAccountType(accountType)
    ? getString(tokenRecord, apiKeyFields) || (!sub2ApiAccount ? getString(record, apiKeyFields) : undefined)
    : undefined;
  if (apiKey) {
    const email = getEmail(record, tokenRecord, extraRecord, userinfoRecord);
    return {
      egressSource: ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT,
      llmProviderCode,
      label: credentialDisplayName(record, CREDENTIAL_AUTH_MODE.API_KEY, email, undefined, index, t),
      email,
      accessToken: apiKey,
      channelId: getString(record, ["channelId", "channel_id"]),
      channelCode: getString(record, ["channelCode", "channel_code"]),
      authMode: CREDENTIAL_AUTH_MODE.API_KEY
    };
  }
  const oauthProviders: readonly string[] = [
    PROVIDER_CODE.OPENAI,
    PROVIDER_CODE.ANTHROPIC,
    PROVIDER_CODE.ANTIGRAVITY,
    PROVIDER_CODE.KIRO,
  ];
  if ((accountType && !isOAuthAccountType(accountType)) || !oauthProviders.includes(llmProviderCode)) {
    return null;
  }
  if (llmProviderCode === PROVIDER_CODE.KIRO) {
    const accessToken =
      getString(tokenRecord, accessTokenFields(accountType)) ??
      (!sub2ApiAccount ? getString(record, accessTokenFields(accountType)) : undefined) ??
      "";
    const refreshToken =
      getString(tokenRecord, ["refreshToken", "refresh_token"]) ??
      (!sub2ApiAccount ? getString(record, ["refreshToken", "refresh_token"]) : undefined);
    if (!accessToken && !refreshToken) {
      return null;
    }
    const email = getEmail(record, tokenRecord, extraRecord, userinfoRecord);
    const profileArn =
      getString(tokenRecord, ["profileArn", "profile_arn"]) ||
      getString(record, ["profileArn", "profile_arn"]) ||
      getString(extraRecord, ["profileArn", "profile_arn"]);
    const accountId =
      getString(record, accountIdKeys) ||
      getString(tokenRecord, accountIdKeys) ||
      getString(extraRecord, accountIdKeys) ||
      profileArn ||
      email;
    const cpaRecord: JsonRecord = sub2ApiAccount
      ? {
          ...(extraRecord ?? {}),
          ...tokenRecord,
          type: PROVIDER_CODE.KIRO
        }
      : {
          ...(extraRecord ?? {}),
          ...record,
          ...(tokenRecord !== record ? tokenRecord : {}),
          type: PROVIDER_CODE.KIRO
        };
    delete cpaRecord.credentials;
    delete cpaRecord.extra;
    if (email && !getString(cpaRecord, ["email"])) {
      cpaRecord.email = email;
    }
    return {
      egressSource: ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT,
      llmProviderCode,
      label: credentialDisplayName(record, CREDENTIAL_AUTH_MODE.KIRO_CPA_OAUTH, email, accountId, index, t),
      email,
      upstreamAccountId: accountId,
      accessToken,
      refreshToken,
      accountId,
      channelCode: SUBSCRIPTION_CHANNEL_CODE.KIRO_CPA,
      authMode: CREDENTIAL_AUTH_MODE.KIRO_CPA_OAUTH,
      cpaProvider: PROVIDER_CODE.KIRO,
      cpaAuthJson: JSON.stringify(cpaRecord),
      accessTokenExpiresAtUnix: getExpiryAtUnix(record, tokenRecord),
      accessTokenExpiresInSeconds:
        getNumber(tokenRecord, ["expiresIn", "expires_in"]) ??
        (sub2ApiAccount ? undefined : getNumber(record, ["expires_in", "expiresIn"]))
    };
  }
  const accessToken =
    getString(tokenRecord, accessTokenFields(accountType)) ??
    (!sub2ApiAccount ? getString(record, accessTokenFields(accountType)) : undefined);
  const refreshToken =
    getString(tokenRecord, ["refreshToken", "refresh_token"]) ??
    (!sub2ApiAccount ? getString(record, ["refreshToken", "refresh_token"]) : undefined);
  if (!accessToken && !refreshToken) {
    return null;
  }
  if (accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN && !accessToken) {
    return null;
  }
  const idToken =
    getString(tokenRecord, ["idToken", "id_token"]) ??
    (!sub2ApiAccount ? getString(record, ["idToken", "id_token"]) : undefined);
  const email = getEmail(record, tokenRecord, extraRecord, userinfoRecord);
  const rawAccountId =
    (llmProviderCode === PROVIDER_CODE.ANTIGRAVITY ? getString(userinfoRecord, ["id"]) : undefined) ||
    getString(record, accountIdKeys) ||
    getString(tokenRecord, accountIdKeys) ||
    getString(extraRecord, accountIdKeys);
  const accountId =
    llmProviderCode === PROVIDER_CODE.ANTIGRAVITY && rawAccountId?.includes("@")
      ? undefined
      : rawAccountId;
  const authMode: PartnerCredentialAuthMode = accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN
    ? CREDENTIAL_AUTH_MODE.CLAUDE_SETUP_TOKEN
    : llmProviderCode === PROVIDER_CODE.ANTHROPIC
      ? CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH
      : llmProviderCode === PROVIDER_CODE.ANTIGRAVITY
        ? CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH
        : isCodexPat(record, tokenRecord, extraRecord, accessToken, refreshToken)
          ? CREDENTIAL_AUTH_MODE.CODEX_PAT
          : CREDENTIAL_AUTH_MODE.CODEX;
  const channelCode =
    authMode === CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH || authMode === CREDENTIAL_AUTH_MODE.CLAUDE_SETUP_TOKEN
      ? SUBSCRIPTION_CHANNEL_CODE.CLAUDE_OAUTH
      : authMode === CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH
        ? SUBSCRIPTION_CHANNEL_CODE.ANTIGRAVITY_OAUTH
        : SUBSCRIPTION_CHANNEL_CODE.CODEX;
  return {
    egressSource: ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT,
    llmProviderCode,
    label: credentialDisplayName(record, authMode, email, accountId, index, t),
    email,
    accessToken: accessToken ?? "",
    refreshToken,
    idToken,
    accountId,
    channelCode,
    authMode,
    accessTokenExpiresAtUnix: getExpiryAtUnix(record, tokenRecord),
    accessTokenExpiresInSeconds:
      getNumber(tokenRecord, ["expiresIn", "expires_in"]) ??
      (sub2ApiAccount ? undefined : getNumber(record, ["expiresIn", "expires_in"]))
  };
}

function isCodexPat(
  record: JsonRecord,
  tokenRecord: JsonRecord,
  extraRecord: JsonRecord | undefined,
  accessToken: string | undefined,
  refreshToken: string | undefined
) {
  const modes = [
    getString(tokenRecord, ["auth_mode", "authMode", "openai_auth_mode", "openaiAuthMode"]),
    getString(record, ["auth_mode", "authMode", "openai_auth_mode", "openaiAuthMode"]),
    getString(extraRecord, ["auth_mode", "authMode", "openai_auth_mode", "openaiAuthMode"])
  ]
    .filter((value): value is string => Boolean(value))
    .map((value) => value.toLowerCase());
  if (modes.some((mode) => mode === CREDENTIAL_AUTH_MODE_ALIAS.PERSONAL_ACCESS_TOKEN || mode === CREDENTIAL_AUTH_MODE.CODEX_PAT.toLowerCase())) {
    return true;
  }
  return !refreshToken && Boolean(accessToken?.startsWith("at-"));
}

function credentialDisplayName(
  record: JsonRecord,
  authMode: string | undefined,
  email: string | undefined,
  accountId: string | undefined,
  index: number,
  t: Translate
) {
  return (
    getLabel(record) ||
    email ||
    accountId ||
    `${importedCredentialLabel(authMode, t)} #${index + 1}`
  );
}

const accountIdKeys = [
  "accountId",
  "account_id",
  "accountUuid",
  "account_uuid",
  "chatgptAccountId",
  "chatgpt_account_id",
  "chatgptUserId",
  "chatgpt_user_id",
  "claudeUserId",
  "claude_user_id",
  "userId",
  "user_id",
  "subject",
  "sub"
];

const apiKeyFields = [
  "apiKey",
  "api_key",
  "openaiApiKey",
  "OPENAI_API_KEY",
  "anthropicApiKey",
  "ANTHROPIC_API_KEY",
  "googleApiKey",
  "GOOGLE_API_KEY",
  "geminiApiKey",
  "GEMINI_API_KEY",
  "deepseekApiKey",
  "DEEPSEEK_API_KEY",
  "key"
];

const emailKeys = [
  "email",
  "email_address",
  "emailAddress",
  "userEmail",
  "user_email",
  "loginEmail",
  "login_email",
  "preferredUsername",
  "preferred_username",
  "id_token_email",
  "idTokenEmail"
];

function accessTokenFields(accountType: string | undefined) {
  const fields = ["accessToken", "access_token", "access", "token"];
  if (accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN) {
    return [...fields, "setupToken", "setup_token"];
  }
  return fields;
}

function getEmail(
  record: JsonRecord,
  tokenRecord: JsonRecord,
  extraRecord: JsonRecord | undefined,
  userinfoRecord: JsonRecord | undefined
) {
  return (
    getString(record, emailKeys) ||
    getString(tokenRecord, emailKeys) ||
    getString(extraRecord, emailKeys) ||
    getString(userinfoRecord, emailKeys)
  );
}

function tokenContainer(record: JsonRecord): JsonRecord {
  const credentials = getRecord(record, "credentials");
  if (credentials) {
    return credentials;
  }
  const claudeAiOauth = getRecord(record, "claudeAiOauth");
  if (claudeAiOauth) {
    return claudeAiOauth;
  }
  const token = getRecord(record, "token");
  if (token && getString(token, ["accessToken", "access_token", "refreshToken", "refresh_token"])) {
    return token;
  }
  return getRecord(record, "tokens") ?? getRecord(record, "oauth") ?? getRecord(record, "account") ?? record;
}

function hasCredentialMaterial(record: JsonRecord) {
  const token = getRecord(record, "token");
  return Boolean(
    getString(record, [
      "apiKey",
      "api_key",
      "OPENAI_API_KEY",
      "ANTHROPIC_API_KEY",
      "GOOGLE_API_KEY",
      "GEMINI_API_KEY",
      "googleApiKey",
      "geminiApiKey",
      "DEEPSEEK_API_KEY",
      "deepseekApiKey",
      "deepseek_api_key",
      "accessToken",
      "access_token",
      "refreshToken",
      "refresh_token",
      "setupToken",
      "setup_token"
    ]) ||
      getRecord(record, "tokens") ||
      getRecord(record, "oauth") ||
      getRecord(record, "claudeAiOauth") ||
      Boolean(token && getString(token, ["accessToken", "access_token", "refreshToken", "refresh_token"]))
  );
}

function isSub2ApiDataAccount(record: JsonRecord) {
  return Boolean(
    getRecord(record, "credentials") &&
      getString(record, ["platform"]) &&
      getString(record, ["type"])
  );
}

function normalizeProviderName(value: string): LlmProviderCode | undefined {
  const normalized = value.trim().toLowerCase();
  if (!normalized) {
    return undefined;
  }
  if (normalized === PROVIDER_CODE.ANTHROPIC || normalized === PROVIDER_CODE_ALIAS.CLAUDE) {
    return PROVIDER_CODE.ANTHROPIC;
  }
  if (normalized === PROVIDER_CODE.OPENAI || normalized === PROVIDER_CODE_ALIAS.CHATGPT || normalized === SUBSCRIPTION_CHANNEL_CODE.CODEX) {
    return PROVIDER_CODE.OPENAI;
  }
  if (normalized === PROVIDER_CODE.ANTIGRAVITY) {
    return PROVIDER_CODE.ANTIGRAVITY;
  }
  if (normalized === PROVIDER_CODE.GOOGLE || normalized === PROVIDER_CODE_ALIAS.GEMINI) {
    return PROVIDER_CODE.GOOGLE;
  }
  if (normalized === PROVIDER_CODE.KIRO) {
    return PROVIDER_CODE.KIRO;
  }
  if (normalized === PROVIDER_CODE.DEEPSEEK) {
    return PROVIDER_CODE.DEEPSEEK;
  }
  return normalized;
}

function llmProviderCodeFromRecord(record: JsonRecord, tokenRecord: JsonRecord): LlmProviderCode | undefined {
  const platform =
    getString(record, ["platform", "llmProviderCode", "llm_provider_code"]) ||
    getString(tokenRecord, ["platform", "llmProviderCode", "llm_provider_code"]);
  if (platform) {
    return normalizeProviderName(platform);
  }
  const accountType = normalizedAccountType(record, tokenRecord);
  if (accountType === SUBSCRIPTION_CHANNEL_CODE.CODEX) {
    return PROVIDER_CODE.OPENAI;
  }
  if (accountType === PROVIDER_CODE_ALIAS.CLAUDE) {
    return PROVIDER_CODE.ANTHROPIC;
  }
  if (accountType === PROVIDER_CODE.ANTIGRAVITY) {
    return PROVIDER_CODE.ANTIGRAVITY;
  }
  if (accountType === PROVIDER_CODE.KIRO) {
    return PROVIDER_CODE.KIRO;
  }
  const provider = getString(record, ["provider"]) || getString(tokenRecord, ["provider"]);
  return provider ? normalizeProviderName(provider) : undefined;
}

function inferLlmProviderCode(record: JsonRecord, tokenRecord: JsonRecord): LlmProviderCode | undefined {
  const explicit = llmProviderCodeFromRecord(record, tokenRecord);
  if (explicit) {
    return explicit;
  }

  const accountType = normalizedAccountType(record, tokenRecord);
  const authMode = (
    getString(record, ["authMode", "auth_mode", "openai_auth_mode", "openaiAuthMode"]) ||
    getString(tokenRecord, ["authMode", "auth_mode", "openai_auth_mode", "openaiAuthMode"]) ||
    ""
  ).toLowerCase();
  const apiKey = getString(tokenRecord, apiKeyFields) || getString(record, apiKeyFields);
  const accessToken =
    getString(tokenRecord, ["accessToken", "access_token"]) ||
    getString(record, ["accessToken", "access_token"]);
  const refreshToken =
    getString(tokenRecord, ["refreshToken", "refresh_token"]) ||
    getString(record, ["refreshToken", "refresh_token"]);

  if (
    accountType === PROVIDER_CODE.KIRO ||
    authMode.includes(PROVIDER_CODE.KIRO) ||
    "kiroProvider" in record ||
    "kiroProvider" in tokenRecord ||
    "profileArn" in record ||
    "profile_arn" in record ||
    "profileArn" in tokenRecord ||
    "profile_arn" in tokenRecord ||
    "authMethod" in record ||
    "clientSecret" in record
  ) {
    return PROVIDER_CODE.KIRO;
  }

  if (
    accountType === PROVIDER_CODE.ANTIGRAVITY ||
    authMode.includes(PROVIDER_CODE.ANTIGRAVITY) ||
    ("project_id" in record && Boolean(getString(record, ["refresh_token", "refreshToken", "access_token", "accessToken"]))) ||
    ("project_id" in tokenRecord && Boolean(getString(tokenRecord, ["refresh_token", "refreshToken", "access_token", "accessToken"]))) ||
    Boolean(getRecord(record, "token") && (getRecord(record, "userinfo") || "id_token_email" in record))
  ) {
    return PROVIDER_CODE.ANTIGRAVITY;
  }

  if (
    "DEEPSEEK_API_KEY" in record ||
    "deepseekApiKey" in record ||
    "DEEPSEEK_API_KEY" in tokenRecord ||
    "deepseekApiKey" in tokenRecord
  ) {
    return PROVIDER_CODE.DEEPSEEK;
  }

  if (
    accountType === PROVIDER_CODE_ALIAS.CLAUDE ||
    getRecord(record, "claudeAiOauth") ||
    accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN ||
    "account_uuid" in record ||
    "organization_uuid" in record ||
    "ANTHROPIC_API_KEY" in record ||
    "anthropicApiKey" in record ||
    "ANTHROPIC_API_KEY" in tokenRecord ||
    "anthropicApiKey" in tokenRecord ||
    authMode.includes(PROVIDER_CODE_ALIAS.CLAUDE) ||
    apiKey?.toLowerCase().startsWith("sk-ant-") ||
    accessToken?.toLowerCase().startsWith("sk-ant-") ||
    refreshToken?.toLowerCase().startsWith("sk-ant-")
  ) {
    return PROVIDER_CODE.ANTHROPIC;
  }

  if (
    accountType === SUBSCRIPTION_CHANNEL_CODE.CODEX ||
    getRecord(record, "tokens") ||
    "OPENAI_API_KEY" in record ||
    "openaiApiKey" in record ||
    "OPENAI_API_KEY" in tokenRecord ||
    "openaiApiKey" in tokenRecord ||
    getString(record, [
      "chatgptAccountId",
      "chatgpt_account_id",
      "chatgptUserId",
      "chatgpt_user_id"
    ]) ||
    getString(tokenRecord, [
      "chatgptAccountId",
      "chatgpt_account_id",
      "chatgptUserId",
      "chatgpt_user_id"
    ]) ||
    authMode.includes(PROVIDER_CODE_ALIAS.CHATGPT) ||
    authMode.includes(SUBSCRIPTION_CHANNEL_CODE.CODEX) ||
    authMode === CREDENTIAL_AUTH_MODE_ALIAS.PERSONAL_ACCESS_TOKEN ||
    accessToken?.startsWith("at-") ||
    apiKey?.toLowerCase().startsWith("sk-proj-") ||
    (apiKey?.toLowerCase().startsWith("sk-") && !apiKey.toLowerCase().startsWith("sk-ant-"))
  ) {
    return PROVIDER_CODE.OPENAI;
  }

  return undefined;
}

function normalizedAccountType(record: JsonRecord, tokenRecord: JsonRecord) {
  const raw = getString(record, ["type", "accountType", "account_type"]) ||
    getString(tokenRecord, ["type", "accountType", "account_type"]);
  if (
    !raw &&
    (getString(record, ["setupToken", "setup_token"]) ||
      getString(tokenRecord, ["setupToken", "setup_token"]))
  ) {
    return CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN;
  }
  return raw?.trim().toLowerCase().replace(/_/g, "-");
}

function isSupportedImportAccountType(accountType: string) {
  return accountType === CREDENTIAL_SETUP_METHOD.OAUTH
    || accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN
    || accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.APIKEY
    || accountType === API_KEY_ENDPOINT_AUTH.API_KEY
    || accountType === SUBSCRIPTION_CHANNEL_CODE.CODEX
    || accountType === PROVIDER_CODE_ALIAS.CLAUDE
    || accountType === PROVIDER_CODE.ANTIGRAVITY
    || accountType === PROVIDER_CODE.KIRO;
}

function isOAuthAccountType(accountType: string | undefined) {
  return accountType === CREDENTIAL_SETUP_METHOD.OAUTH
    || accountType === CREDENTIAL_IMPORT_ACCOUNT_TYPE.SETUP_TOKEN
    || accountType === SUBSCRIPTION_CHANNEL_CODE.CODEX
    || accountType === PROVIDER_CODE_ALIAS.CLAUDE
    || accountType === PROVIDER_CODE.ANTIGRAVITY
    || accountType === PROVIDER_CODE.KIRO;
}

function getLabel(record: JsonRecord) {
  return getString(record, ["label", "name", "email", "email_address", "emailAddress", "accountName", "account_name"]);
}

function getExpiryAtUnix(record: JsonRecord, tokenRecord: JsonRecord) {
  const fromToken = extractExpiryAtUnix(tokenRecord);
  if (fromToken !== undefined) {
    return fromToken;
  }
  if (isSub2ApiDataAccount(record) || tokenRecord === record) {
    return undefined;
  }
  return extractExpiryAtUnix(record);
}

function extractExpiryAtUnix(source: JsonRecord) {
  const raw =
    getNumber(source, ["expiresAtUnix", "expires_at_unix", "expiresAt", "expires_at", "expiry", "expired"]) ??
    getDateStringUnix(source, ["expiresAt", "expires_at", "expires", "expired", "expiry"]);
  if (raw && raw > 0) {
    return raw > 10_000_000_000 ? Math.floor(raw / 1000) : Math.floor(raw);
  }
  const timestamp = getNumber(source, ["timestamp"]);
  const expiresIn = getNumber(source, ["expiresIn", "expires_in"]);
  if (timestamp && timestamp > 0 && expiresIn && expiresIn > 0) {
    const timestampUnix = timestamp > 10_000_000_000 ? Math.floor(timestamp / 1000) : Math.floor(timestamp);
    return timestampUnix + Math.floor(expiresIn);
  }
  return undefined;
}

function getString(record: JsonRecord | undefined, keys: string[]) {
  if (!record) {
    return undefined;
  }
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string" && value.trim()) {
      return value.trim();
    }
    if (typeof value === "number") {
      return String(value);
    }
  }
  return undefined;
}

function getNumber(record: JsonRecord, keys: string[]) {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "number" && Number.isFinite(value)) {
      return value;
    }
    if (typeof value === "string" && value.trim()) {
      const parsed = Number(value);
      if (Number.isFinite(parsed)) {
        return parsed;
      }
    }
  }
  return undefined;
}

function getDateStringUnix(record: JsonRecord, keys: string[]) {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string") {
      const trimmed = value.trim();
      if (!trimmed || /^\d+$/.test(trimmed)) {
        continue;
      }
      const parsed = Date.parse(trimmed);
      if (Number.isFinite(parsed)) {
        return Math.floor(parsed / 1000);
      }
    }
  }
  return undefined;
}

function getRecord(record: JsonRecord, key: string): JsonRecord | undefined {
  const value = record[key];
  return isRecord(value) ? value : undefined;
}

function isRecord(value: unknown): value is JsonRecord {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}
