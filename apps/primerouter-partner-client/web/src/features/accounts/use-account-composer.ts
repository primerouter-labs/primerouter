import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { useEffect, useMemo, useState } from "react";
import type {
  AntigravityOAuthSessionView,
  KiroDeviceAuthStartView,
  LlmProviderChannelTreeView,
  LlmProviderOAuthAuthUrl,
  PartnerLlmAccountLifecycleView
} from "../../api";
import { parseCredentialImport } from "../../domain/credential-parser";
import {
  requireLlmProviderCode,
  sourceTypesForChannel,
  type LlmProviderCode,
  type SourceType,
  type Translate
} from "../../domain/llm-provider";
import {
  ACCOUNT_PURPOSE,
  CREDENTIAL_AUTH_MODE,
  KIRO_AUTH_METHOD,
  PARTNER_ACCOUNT_KEY_TYPE,
} from "../../constants/domain";
import type {
  AccountPurpose,
  AntigravityCredentialMethod,
  ClaudeCredentialMethod,
  CodexCredentialMethod,
  CredentialPreviewState,
  KiroCredentialMethod
} from "./account-composer";

export function useAccountComposer(t: Translate, providerChannels: LlmProviderChannelTreeView[]) {
  const [llmProviderCode, setLlmProviderCode] = useState<LlmProviderCode>("");
  const [channelId, setChannelId] = useState("");
  const [sourceType, setSourceType] = useState<SourceType>("apiKey");
  const [label, setLabel] = useState("");
  const [manualSecret, setManualSecret] = useState("");
  const [jsonText, setJsonText] = useState("");
  const [fileName, setFileName] = useState("");
  const [oauthAuth, setOauthAuth] = useState<LlmProviderOAuthAuthUrl | null>(null);
  const [oauthCode, setOauthCode] = useState("");
  const [antigravitySession, setAntigravitySession] = useState<AntigravityOAuthSessionView | null>(null);
  const [claudeCredentialMethod, setClaudeCredentialMethod] = useState<ClaudeCredentialMethod>("oauth");
  const [claudeImportContent, setClaudeImportContent] = useState("");
  const [antigravityCredentialMethod, setAntigravityCredentialMethod] = useState<AntigravityCredentialMethod>("oauth");
  const [antigravityImportContent, setAntigravityImportContent] = useState("");
  const [codexCredentialMethod, setCodexCredentialMethod] = useState<CodexCredentialMethod>("oauth");
  const [codexImportContent, setCodexImportContent] = useState("");
  const [kiroCredentialMethod, setKiroCredentialMethod] = useState<KiroCredentialMethod>("deviceAuth");
  const [kiroDeviceAuth, setKiroDeviceAuth] = useState<KiroDeviceAuthStartView | null>(null);
  const [kiroAuthMethod, setKiroAuthMethod] = useState<"idc" | "social">(KIRO_AUTH_METHOD.IDC);
  const [kiroRegion, setKiroRegion] = useState("us-east-1");
  const [kiroStartUrl, setKiroStartUrl] = useState("https://view.awsapps.com/start");
  const [kiroClientId, setKiroClientId] = useState("");
  const [kiroClientSecret, setKiroClientSecret] = useState("");
  const [kiroImportContent, setKiroImportContent] = useState("");
  const [publicRouteEnabled, setPublicRouteEnabled] = useState(false);
  const [accountPurpose, setAccountPurpose] = useState<AccountPurpose>(ACCOUNT_PURPOSE.STANDARD);

  const channels = providerChannels.find((provider) => provider.llmProviderCode === llmProviderCode)?.channels ?? [];
  const selectedChannel = channels.find((channel) => channel.channelId === channelId);
  const sourceTypeOptions = useMemo(() => sourceTypesForChannel(selectedChannel), [selectedChannel]);
  useEffect(() => {
    if (!llmProviderCode && providerChannels.length) {
      const provider = providerChannels.find((entry) => entry.channels.some((channel) => sourceTypesForChannel(channel).length)) ?? providerChannels[0];
      setLlmProviderCode(provider.llmProviderCode);
    }
  }, [llmProviderCode, providerChannels]);
  useEffect(() => {
    if (!channelId && channels.length) {
      setChannelId((channels.find((channel) => sourceTypesForChannel(channel).includes(sourceType))
        ?? channels.find((channel) => sourceTypesForChannel(channel).length) ?? channels[0]).channelId);
    }
  }, [channelId, channels, sourceType]);
  const credentialPreview = useMemo(
    () => credentialPreviewForImport(jsonText, t),
    [jsonText, t]
  );

  useEffect(() => {
    if (sourceTypeOptions.length && !sourceTypeOptions.includes(sourceType)) {
      setSourceType(sourceTypeOptions[0]);
    }
  }, [sourceType, sourceTypeOptions]);

  useEffect(() => {
    const modes = selectedChannel?.credentialAuthModes ?? [];
    if (sourceType === "codexAuth" && sourceTypeOptions.includes(sourceType)) {
      if (codexCredentialMethod === "token" && !modes.includes(CREDENTIAL_AUTH_MODE.CODEX_PAT)) setCodexCredentialMethod("oauth");
      if (codexCredentialMethod !== "token" && !modes.includes(CREDENTIAL_AUTH_MODE.CODEX)) setCodexCredentialMethod("token");
    }
    if (sourceType === "claudeAuth" && sourceTypeOptions.includes(sourceType)) {
      if (claudeCredentialMethod !== "setupToken" && !modes.includes(CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH)) setClaudeCredentialMethod("setupToken");
      if (claudeCredentialMethod === "setupToken" && !modes.includes(CREDENTIAL_AUTH_MODE.CLAUDE_SETUP_TOKEN)) setClaudeCredentialMethod("oauth");
    }
  }, [selectedChannel, sourceTypeOptions, sourceType, codexCredentialMethod, claudeCredentialMethod]);

  useEffect(() => {
    setOauthAuth(null);
    setOauthCode("");
    setAntigravitySession(null);
    setKiroDeviceAuth(null);
  }, [llmProviderCode, sourceType, claudeCredentialMethod, antigravityCredentialMethod, codexCredentialMethod, kiroCredentialMethod]);

  function selectSourceType(value: SourceType) {
    if (!sourceTypeOptions.includes(value)) {
      return;
    }
    setSourceType(value);
  }

  function selectClaudeCredentialMethod(value: ClaudeCredentialMethod) {
    setClaudeCredentialMethod(value);
    setClaudeImportContent("");
  }

  function selectAntigravityCredentialMethod(value: AntigravityCredentialMethod) {
    setAntigravityCredentialMethod(value);
    setAntigravityImportContent("");
  }

  function selectCodexCredentialMethod(value: CodexCredentialMethod) {
    setCodexCredentialMethod(value);
    setCodexImportContent("");
  }

  function selectKiroCredentialMethod(value: KiroCredentialMethod) {
    setKiroCredentialMethod(value);
    setKiroDeviceAuth(null);
    setKiroImportContent("");
  }

  function selectAccountPurpose(value: AccountPurpose) {
    setAccountPurpose(value);
    if (value === ACCOUNT_PURPOSE.MODERATION) {
      setPublicRouteEnabled(false);
    }
  }

  function selectLlmProviderCode(value: LlmProviderCode, initialSource?: SourceType) {
    setLlmProviderCode(value);
    setChannelId("");
    setManualSecret("");
    if (initialSource) setSourceType(initialSource);
  }

  function resetAccountPurpose() {
    setAccountPurpose(ACCOUNT_PURPOSE.STANDARD);
  }

  function resetManualCredential() {
    setManualSecret("");
    setLabel("");
    setPublicRouteEnabled(false);
    resetAccountPurpose();
  }

  function resetImportedCredentials() {
    setJsonText("");
    setFileName("");
    setLabel("");
  }

  function resetOAuthCredential() {
    setOauthAuth(null);
    setOauthCode("");
    setAntigravitySession(null);
    setClaudeCredentialMethod("oauth");
    setClaudeImportContent("");
    setAntigravityCredentialMethod("oauth");
    setAntigravityImportContent("");
    setKiroDeviceAuth(null);
    setKiroCredentialMethod("deviceAuth");
    setKiroAuthMethod(KIRO_AUTH_METHOD.IDC);
    setKiroRegion("us-east-1");
    setKiroStartUrl("https://view.awsapps.com/start");
    setKiroClientId("");
    setKiroClientSecret("");
    setKiroImportContent("");
    setLabel("");
    setJsonText("");
    setFileName("");
    setPublicRouteEnabled(false);
    setCodexCredentialMethod("oauth");
    setCodexImportContent("");
    resetAccountPurpose();
  }

  function prepareForAccount(row: PartnerLlmAccountLifecycleView) {
    const provider = requireLlmProviderCode(row.llmProviderCode);
    const authMode =
      row.local?.authMode?.toLowerCase() ??
      row.remote?.credentialAuthMode?.toLowerCase() ??
      "";
    const credentialKind =
      row.local?.credentialKind?.toLowerCase() ??
      (row.remote?.partnerLlmAccountKeyType === PARTNER_ACCOUNT_KEY_TYPE.API_KEY_SHA256 ? "apikey" : "oauthtokens");
    const nextSourceType: SourceType =
      credentialKind === "apikey" || authMode.includes("apikey")
        ? "apiKey"
        : authMode.includes("antigravity") || provider === "antigravity"
          ? "antigravityAuth"
          : authMode.includes("kiro") || provider === "kiro"
            ? "kiroAuth"
            : authMode.includes("claude")
              ? "claudeAuth"
              : authMode === "codex" || authMode === "codexpat"
                ? "codexAuth"
                : "apiKey";
    setLlmProviderCode(provider);
    setChannelId(row.channelId || providerChannels.find((entry) => entry.llmProviderCode === provider)?.channels
      .find((channel) => channel.channelCode === row.local?.channelCode)?.channelId || "");
    setSourceType(nextSourceType);
    setLabel(row.displayName);
    setManualSecret("");
    setJsonText("");
    setFileName("");
    setOauthAuth(null);
    setOauthCode("");
    setAntigravitySession(null);
    setKiroDeviceAuth(null);
    setKiroCredentialMethod("deviceAuth");
    setKiroImportContent("");
    setClaudeCredentialMethod(authMode.includes("setup") ? "setupToken" : "oauth");
    setClaudeImportContent("");
    setAntigravityCredentialMethod("oauth");
    setAntigravityImportContent("");
    setCodexCredentialMethod(authMode.includes("pat") ? "token" : "oauth");
    setCodexImportContent("");
    setPublicRouteEnabled(Boolean(row.remote?.publicRouteEnabled));
    const purpose = row.local?.accountPurpose === ACCOUNT_PURPOSE.MODERATION || row.remote?.accountPurpose === ACCOUNT_PURPOSE.MODERATION
      ? ACCOUNT_PURPOSE.MODERATION
      : ACCOUNT_PURPOSE.STANDARD;
    setAccountPurpose(purpose);
  }

  return {
    llmProviderCode,
    channelId,
    selectedChannel,
    sourceType,
    label,
    manualSecret,
    jsonText,
    fileName,
    oauthAuth,
    oauthCode,
    antigravitySession,
    claudeCredentialMethod,
    claudeImportContent,
    antigravityCredentialMethod,
    antigravityImportContent,
    codexCredentialMethod,
    codexImportContent,
    kiroCredentialMethod,
    kiroDeviceAuth,
    kiroAuthMethod,
    kiroRegion,
    kiroStartUrl,
    kiroClientId,
    kiroClientSecret,
    kiroImportContent,
    publicRouteEnabled,
    accountPurpose,
    credentialPreview,
    setLlmProviderCode: selectLlmProviderCode,
    setChannelId,
    selectSourceType,
    setLabel,
    setManualSecret,
    setJsonText,
    setFileName,
    setOauthAuth,
    setOauthCode,
    setAntigravitySession,
    setClaudeCredentialMethod: selectClaudeCredentialMethod,
    setClaudeImportContent,
    setAntigravityCredentialMethod: selectAntigravityCredentialMethod,
    setAntigravityImportContent,
    setCodexCredentialMethod: selectCodexCredentialMethod,
    setCodexImportContent,
    setKiroCredentialMethod: selectKiroCredentialMethod,
    setKiroDeviceAuth,
    setKiroAuthMethod,
    setKiroRegion,
    setKiroStartUrl,
    setKiroClientId,
    setKiroClientSecret,
    setKiroImportContent,
    setPublicRouteEnabled,
    setAccountPurpose: selectAccountPurpose,
    resetManualCredential,
    resetImportedCredentials,
    resetOAuthCredential,
    prepareForAccount
  };
}

function credentialPreviewForImport(jsonText: string, t: Translate): CredentialPreviewState {
  if (!jsonText.trim()) {
    return { count: 0, error: null, items: [] };
  }

  try {
    const requests = parseCredentialImport(jsonText, t);
    return {
      count: requests.length,
      error: null,
      items: requests.slice(0, 6).map((request, index) => ({
        key: `${request.llmProviderCode ?? "account"}-${request.accountId ?? request.email ?? "item"}-${index}`,
        llmProviderCode: requireLlmProviderCode(request.llmProviderCode),
        displayName: request.label || request.email || request.accountId || `${importedCredentialKind(request.authMode, t)} #${index + 1}`,
        kind: importedCredentialKind(request.authMode, t),
        accountId: request.accountId ?? null
      }))
    };
  } catch (error) {
    return {
      count: 0,
      error: displayApiErrorMessage(error),
      items: []
    };
  }
}

function importedCredentialKind(authMode: string | undefined, t: Translate) {
  switch (authMode) {
    case CREDENTIAL_AUTH_MODE.API_KEY:
      return t("upload:apiKey");
    case CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH:
      return t("upload:claudeAuth");
    case CREDENTIAL_AUTH_MODE.CLAUDE_SETUP_TOKEN:
      return t("upload:claudeOAuthSetupToken");
    case CREDENTIAL_AUTH_MODE.CODEX_PAT:
      return t("upload:codexCredentialMethodToken");
    case CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH:
      return t("upload:antigravityAuth");
    case CREDENTIAL_AUTH_MODE.KIRO_CPA_OAUTH:
      return t("upload:kiroAuth");
    default:
      return t("upload:codexAuth");
  }
}
