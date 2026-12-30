import { type ReactNode, useEffect, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  ArrowUpRight,
  Check,
  CheckCircle2,
  Copy,
  Cpu,
  Crown,
  Database,
  ExternalLink,
  KeyRound,
  Laptop,
  Loader2,
  Plug,
  Route,
  ShieldCheck,
  UploadCloud,
  X
} from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { Label } from "../../components/ui/label";
import { Switch } from "../../components/ui/switch";
import { Textarea } from "../../components/ui/textarea";
import {
  llmProviderLabel,
  providerOptionsFromCatalog,
  sourceTypesForChannel,
  sourceTypeLabel,
  type LlmProviderCode,
  type SourceType,
  type Translate
} from "../../domain/llm-provider";
import { cn } from "../../lib/utils";
import type {
  AntigravityOAuthSessionView,
  KiroDeviceAuthStartView,
  LlmProviderChannelTreeView,
  LlmProviderChannelView,
  LlmProviderOAuthAuthUrl
} from "../../api";
import {
  ACCOUNT_PURPOSE,
  CHANNEL_TYPE_CODE,
  CREDENTIAL_AUTH_MODE,
  CREDENTIAL_SETUP_METHOD,
  CREDENTIAL_SOURCE_TYPE,
  KIRO_AUTH_METHOD,
  OAUTH_LOGIN_SESSION_STATUS,
  PROVIDER_CODE,
  type AccountPurpose,
  type PartnerCredentialAuthMode,
} from "../../constants/domain";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { UploadWorkerSelect } from "./upload-worker-select";
import { AccountEgressFields, needsProxy, type EgressFields } from "./account-egress-fields";
import { OutboundDomainNotice } from "./outbound-domain-notice";
import { channelAllowedOutboundDomains } from "../../domain/outbound-domains";
import openaiMark from "../../assets/providers/openai.svg";
import claudeMark from "../../assets/providers/claude.svg";
import deepseekMark from "../../assets/providers/deepseek.svg";
import antigravityMark from "../../assets/providers/antigravity.svg";
import kiroMark from "../../assets/providers/kiro.svg";

export type ClaudeOAuthMode =
  | typeof CREDENTIAL_SETUP_METHOD.OAUTH
  | typeof CREDENTIAL_SETUP_METHOD.SETUP_TOKEN;
export type ClaudeCredentialMethod =
  | typeof CREDENTIAL_SETUP_METHOD.OAUTH
  | typeof CREDENTIAL_SETUP_METHOD.SETUP_TOKEN
  | typeof CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN;
export type AntigravityCredentialMethod =
  | typeof CREDENTIAL_SETUP_METHOD.OAUTH
  | typeof CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN;
export type CodexCredentialMethod =
  | typeof CREDENTIAL_SETUP_METHOD.OAUTH
  | typeof CREDENTIAL_SETUP_METHOD.TOKEN
  | typeof CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN;
export type KiroCredentialMethod =
  | typeof CREDENTIAL_SETUP_METHOD.DEVICE_AUTH
  | typeof CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN;
export type KiroImportAuthMethod =
  | typeof KIRO_AUTH_METHOD.IDC
  | typeof KIRO_AUTH_METHOD.SOCIAL;
export type { AccountPurpose };

export type CredentialPreviewState = {
  count: number;
  error: string | null;
  items: PartnerCredentialPreviewItem[];
};

export type PartnerCredentialPreviewItem = {
  key: string;
  llmProviderCode: LlmProviderCode;
  displayName: string;
  kind: string;
  accountId: string | null;
};

function providerMark(llmProviderCode: string): string | null {
  switch (llmProviderCode.toLowerCase()) {
    case PROVIDER_CODE.OPENAI:
      return openaiMark;
    case PROVIDER_CODE.ANTHROPIC:
    case "claude":
      return claudeMark;
    case PROVIDER_CODE.DEEPSEEK:
      return deepseekMark;
    case PROVIDER_CODE.ANTIGRAVITY:
      return antigravityMark;
    case PROVIDER_CODE.KIRO:
      return kiroMark;
    default:
      return null;
  }
}

function channelOptionLabel(channel: LlmProviderChannelView, t: Translate): string {
  const name = channel.displayName.trim();
  if (
    channel.channelTypeCode.trim().toUpperCase() === CHANNEL_TYPE_CODE.SUBSCRIPTION
    && !/(订阅|subscription|подписка)/i.test(name)
  ) {
    return t("upload:subscriptionChannelLabel", { name });
  }
  return name;
}

type AccountComposerDialogProps = EgressFields & {
  enterpriseByok: boolean;
  providerChannels: LlmProviderChannelTreeView[];
  channelId: string;
  onChannelIdChange: (value: string) => void;
  targetWorkerName: string | null;
  onTargetWorkerChange: (value: string | null) => void;
  t: Translate;
  busy: boolean;
  authenticated: boolean;
  llmProviderCode: LlmProviderCode;
  sourceType: SourceType;
  label: string;
  manualSecret: string;
  oauthAuth: LlmProviderOAuthAuthUrl | null;
  oauthCode: string;
  antigravitySession: AntigravityOAuthSessionView | null;
  claudeCredentialMethod: ClaudeCredentialMethod;
  claudeImportContent: string;
  antigravityCredentialMethod: AntigravityCredentialMethod;
  antigravityImportContent: string;
  codexCredentialMethod: CodexCredentialMethod;
  codexImportContent: string;
  kiroCredentialMethod: KiroCredentialMethod;
  kiroDeviceAuth: KiroDeviceAuthStartView | null;
  kiroAuthMethod: KiroImportAuthMethod;
  kiroRegion: string;
  kiroStartUrl: string;
  kiroClientId: string;
  kiroClientSecret: string;
  kiroImportContent: string;
  publicRouteEnabled: boolean;
  moderationAccountProvisioning: boolean;
  accountPurpose: AccountPurpose;
  replacementMode?: boolean;
  takeoverMode?: boolean;
  onClose: () => void;
  onLlmProviderCodeChange: (llmProviderCode: LlmProviderCode) => void;
  onSourceTypeChange: (sourceType: SourceType) => void;
  onLabelChange: (label: string) => void;
  onManualSecretChange: (value: string) => void;
  onOAuthCodeChange: (value: string) => void;
  onClaudeCredentialMethodChange: (method: ClaudeCredentialMethod) => void;
  onClaudeImportContentChange: (value: string) => void;
  onAntigravityCredentialMethodChange: (method: AntigravityCredentialMethod) => void;
  onAntigravityImportContentChange: (value: string) => void;
  onCodexCredentialMethodChange: (method: CodexCredentialMethod) => void;
  onCodexImportContentChange: (value: string) => void;
  onKiroCredentialMethodChange: (method: KiroCredentialMethod) => void;
  onKiroAuthMethodChange: (method: KiroImportAuthMethod) => void;
  onKiroRegionChange: (value: string) => void;
  onKiroStartUrlChange: (value: string) => void;
  onKiroClientIdChange: (value: string) => void;
  onKiroClientSecretChange: (value: string) => void;
  onKiroImportContentChange: (value: string) => void;
  onPublicRouteEnabledChange: (enabled: boolean) => void;
  onAccountPurposeChange: (purpose: AccountPurpose) => void;
  onGenerateOAuthUrl: () => void;
  onStartKiroDeviceAuth: () => void;
  onOpenLocalLogin?: () => void;
  onSaveLocal: () => void;
  onSaveAndUpload: () => void;
};

export function AccountComposerDialog({
  enterpriseByok,
  egress,
  onEgressChange,
  providerChannels,
  channelId,
  onChannelIdChange,
  targetWorkerName,
  onTargetWorkerChange,
  t,
  busy,
  authenticated,
  llmProviderCode,
  sourceType,
  label,
  manualSecret,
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
  moderationAccountProvisioning,
  accountPurpose,
  replacementMode = false,
  takeoverMode = false,
  onClose,
  onLlmProviderCodeChange,
  onSourceTypeChange,
  onLabelChange,
  onManualSecretChange,
  onOAuthCodeChange,
  onClaudeCredentialMethodChange,
  onClaudeImportContentChange,
  onAntigravityCredentialMethodChange,
  onAntigravityImportContentChange,
  onCodexCredentialMethodChange,
  onCodexImportContentChange,
  onKiroCredentialMethodChange,
  onKiroAuthMethodChange,
  onKiroRegionChange,
  onKiroStartUrlChange,
  onKiroClientIdChange,
  onKiroClientSecretChange,
  onKiroImportContentChange,
  onPublicRouteEnabledChange,
  onAccountPurposeChange,
  onGenerateOAuthUrl,
  onStartKiroDeviceAuth,
  onOpenLocalLogin,
  onSaveLocal,
  onSaveAndUpload
}: AccountComposerDialogProps) {
  const [step, setStep] = useState<1 | 2>(1);
  useEffect(() => {
    if (!replacementMode && !moderationAccountProvisioning && accountPurpose === ACCOUNT_PURPOSE.MODERATION) {
      onAccountPurposeChange(ACCOUNT_PURPOSE.STANDARD);
    }
  }, [accountPurpose, moderationAccountProvisioning, onAccountPurposeChange, replacementMode]);

  const isMultiStepSource = sourceType !== CREDENTIAL_SOURCE_TYPE.API_KEY;
  const channels = providerChannels.find((provider) => provider.llmProviderCode === llmProviderCode)?.channels ?? [];
  const selectedChannel = channels.find((channel) => channel.channelId === channelId);
  const selectedChannelDomains = channelAllowedOutboundDomains(selectedChannel, enterpriseByok);
  const openLocalLogin = selectedChannel?.channelTypeCode === CHANNEL_TYPE_CODE.SUBSCRIPTION
    ? onOpenLocalLogin
    : undefined;
  const sourceOptions = sourceTypesForChannel(selectedChannel);
  const authMode: PartnerCredentialAuthMode =
    sourceType === CREDENTIAL_SOURCE_TYPE.API_KEY
      ? CREDENTIAL_AUTH_MODE.API_KEY
      : sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH
        ? codexCredentialMethod === CREDENTIAL_SETUP_METHOD.TOKEN
          ? CREDENTIAL_AUTH_MODE.CODEX_PAT
          : CREDENTIAL_AUTH_MODE.CODEX
        : sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH
          ? claudeCredentialMethod === CREDENTIAL_SETUP_METHOD.SETUP_TOKEN
            ? CREDENTIAL_AUTH_MODE.CLAUDE_SETUP_TOKEN
            : CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH
          : sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH
            ? CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH
            : sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH
              ? CREDENTIAL_AUTH_MODE.KIRO_CPA_OAUTH
              : CREDENTIAL_AUTH_MODE.CODEX;
  const authModeSupported = selectedChannel?.credentialAuthModes.includes(authMode) ?? false;
  const hasAccountDisplayName = Boolean(label.trim());
  const canSaveCredential = sourceType === CREDENTIAL_SOURCE_TYPE.API_KEY
    ? Boolean(manualSecret.trim()) && hasAccountDisplayName
    : sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH && codexCredentialMethod !== CREDENTIAL_SETUP_METHOD.OAUTH
      ? Boolean(codexImportContent.trim())
      : sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH && claudeCredentialMethod === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN
        ? Boolean(claudeImportContent.trim())
        : sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH && antigravityCredentialMethod !== CREDENTIAL_SETUP_METHOD.OAUTH
          ? Boolean(antigravityImportContent.trim())
          : sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH && kiroCredentialMethod === CREDENTIAL_SETUP_METHOD.DEVICE_AUTH
            ? Boolean(kiroDeviceAuth?.sessionId)
            : sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH
              ? Boolean(kiroImportContent.trim())
              : Boolean(oauthAuth?.sessionId && oauthCode.trim());
  const canSave = canSaveCredential && sourceOptions.includes(sourceType) && authModeSupported;
  const accountDisplayNameDescription = sourceType === CREDENTIAL_SOURCE_TYPE.API_KEY
    ? t("upload:accountDisplayNameDescriptionApiKey")
    : t("upload:accountDisplayNameDescriptionOAuth");

  function selectProvider(nextProvider: LlmProviderCode) {
    setStep(1);
    onLlmProviderCodeChange(nextProvider);
  }

  function selectSourceType(nextSourceType: SourceType) {
    setStep(1);
    onSourceTypeChange(nextSourceType);
  }

  const providerOptions = providerOptionsFromCatalog(providerChannels, t);

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        className="flex h-[calc(100dvh-2rem)] w-[calc(100%-2rem)] max-w-3xl flex-col p-0 sm:h-auto"
        showCloseButton={false}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <div className="flex min-h-16 shrink-0 items-center justify-between gap-3 border-b border-border/70 px-5 py-4 sm:px-6">
          <div className="min-w-0">
            <DialogTitle className="truncate">
              {takeoverMode ? t("accounts:takeoverTitle") : replacementMode ? t("accounts:updateCredential") : t("accounts:addAccount")}
            </DialogTitle>
            <p className="mt-1 text-xs text-muted-foreground">
              {enterpriseByok ? t("byok:emptyDescription") : takeoverMode ? t("accounts:takeoverDescription") : replacementMode ? t("accounts:updateCredentialDescription") : t("accounts:addAccountDescription")}
            </p>
          </div>
          <Button size="sm" variant="ghost" onClick={onClose} disabled={busy}>
            <X className="size-4" />
            {t("common:close")}
          </Button>
        </div>

        {isMultiStepSource ? <AccountStepIndicator step={step} t={t} /> : null}

        <div className="min-h-0 flex-1 overflow-y-auto">
          {step === 1 ? (
            <div className="grid gap-5 p-5 sm:p-6">
              {!replacementMode && moderationAccountProvisioning ? (
                <div className="grid gap-2">
                  <Label>{t("upload:accountPurpose")}</Label>
                  <div className="grid grid-cols-2 gap-1 rounded-md bg-muted p-1">
                    <button
                      type="button"
                      className={cn(
                        "flex min-h-11 items-center justify-center gap-2 rounded-sm px-3 py-2 text-center text-sm font-medium transition-all",
                        accountPurpose === ACCOUNT_PURPOSE.STANDARD
                          ? "bg-background text-foreground shadow-sm ring-1 ring-border/70"
                          : "text-muted-foreground hover:text-foreground"
                      )}
                      onClick={() => onAccountPurposeChange(ACCOUNT_PURPOSE.STANDARD)}
                    >
                      <Route className="size-4" />
                      {t("upload:standardAccount")}
                    </button>
                    <button
                      type="button"
                      className={cn(
                        "flex min-h-11 items-center justify-center gap-2 rounded-sm px-3 py-2 text-center text-sm font-medium transition-all",
                        accountPurpose === ACCOUNT_PURPOSE.MODERATION
                          ? "bg-background text-foreground shadow-sm ring-1 ring-border/70"
                          : "text-muted-foreground hover:text-foreground"
                      )}
                      onClick={() => onAccountPurposeChange(ACCOUNT_PURPOSE.MODERATION)}
                    >
                      <ShieldCheck className="size-4" />
                      {t("upload:moderationAccount")}
                    </button>
                  </div>
                </div>
              ) : null}

              <div className="grid gap-2">
                <Label>{t(enterpriseByok ? "byok:channelSourceLabel" : "upload:provider")}</Label>
                <div className="flex flex-wrap gap-2" role="radiogroup" aria-label={t(enterpriseByok ? "byok:channelSourceLabel" : "upload:provider")}>
                  {providerOptions.map((option) => {
                    const entry = providerChannels.find((provider) => provider.llmProviderCode === option.value);
                    const channelCount = entry?.channels.length ?? 0;
                    const supported = Boolean(entry?.channels.some((channel) => sourceTypesForChannel(channel).length > 0));
                    const selected = llmProviderCode === option.value;
                    const logo = providerMark(option.value);
                    return (
                      <button
                        key={option.value}
                        type="button"
                        role="radio"
                        aria-checked={selected}
                        disabled={busy || replacementMode || !supported}
                        onClick={() => selectProvider(option.value)}
                        className={cn(
                          "inline-flex items-center gap-2 rounded-md border px-3 py-2 text-left transition-colors",
                          selected
                            ? "border-primary bg-primary/[0.06] text-foreground ring-1 ring-primary/25 shadow-xs"
                            : "border-border/80 bg-card text-foreground/85 hover:border-foreground/30 hover:bg-muted/35",
                          (!supported || replacementMode) && !selected && "cursor-not-allowed opacity-50"
                        )}
                      >
                        {logo ? (
                          <img src={logo} alt="" className="size-4 shrink-0 dark:invert" />
                        ) : (
                          <Cpu className="size-4 shrink-0 text-muted-foreground" />
                        )}
                        <span className="text-sm font-medium">{option.label}</span>
                        {channelCount > 1 ? (
                          <span className="text-xs text-muted-foreground">
                            {t("upload:channelCount", { count: channelCount })}
                          </span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="grid gap-2">
                <Label>{t("upload:channel")}</Label>
                <div className={cn("grid grid-cols-1 gap-2", channels.length > 1 && "sm:grid-cols-2")} role="radiogroup" aria-label={t("upload:channel")}>
                  {channels.map((channel) => {
                    const supported = sourceTypesForChannel(channel).length > 0;
                    const selected = channelId === channel.channelId;
                    const isSubscription = channel.channelTypeCode.trim().toUpperCase() === CHANNEL_TYPE_CODE.SUBSCRIPTION;
                    return (
                      <button
                        key={channel.channelId}
                        type="button"
                        role="radio"
                        aria-checked={selected}
                        disabled={busy || replacementMode || !supported}
                        onClick={() => {
                          setStep(1);
                          onChannelIdChange(channel.channelId);
                        }}
                        className={cn(
                          "group flex h-12 min-w-0 w-full items-center gap-3 rounded-md border px-3 py-1 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/40",
                          selected
                            ? "border-primary bg-primary/[0.06] text-foreground ring-1 ring-primary/25 shadow-xs"
                            : "border-border/80 bg-card text-foreground/85 hover:border-foreground/30 hover:bg-muted/35",
                          (!supported || replacementMode) && !selected && "cursor-not-allowed opacity-50"
                        )}
                      >
                        <span
                          className={cn(
                            "flex size-5 shrink-0 items-center justify-center rounded-sm transition-colors",
                            selected
                              ? "bg-primary/12 text-primary"
                              : "bg-muted/70 text-muted-foreground group-hover:text-foreground"
                          )}
                          aria-hidden="true"
                        >
                          {isSubscription ? (
                            <Crown className="size-3.5" />
                          ) : (
                            <KeyRound className="size-3.5" />
                          )}
                        </span>
                        <span className="line-clamp-2 min-w-0 flex-1 break-words text-sm font-medium leading-5" title={channelOptionLabel(channel, t)}>{channelOptionLabel(channel, t)}</span>
                        <span className="flex size-4 shrink-0 items-center justify-center" aria-hidden="true">
                          {selected ? <Check className="size-4 text-primary" /> : null}
                        </span>
                      </button>
                    );
                  })}
                </div>
                {!sourceOptions.length || !authModeSupported ? <p className="text-xs text-muted-foreground">{t("upload:channelUnsupported")}</p> : null}
                <OutboundDomainNotice domains={selectedChannelDomains} t={t} />
              </div>

              {!enterpriseByok && !replacementMode && selectedChannel?.channelTypeCode === CHANNEL_TYPE_CODE.SUBSCRIPTION && !openLocalLogin && (
                <p className="text-xs leading-5 text-muted-foreground">{t("accounts:webLoginHint")}</p>
              )}
              {!replacementMode && (sourceOptions.length > 1 || Boolean(openLocalLogin)) ? (
                <div className="grid gap-2">
                  <Label>{t("upload:accountType")}</Label>
                  <div className="flex flex-wrap gap-1 rounded-md bg-muted p-1">
                    {sourceOptions.map((option) => (
                      <button
                        key={option}
                        type="button"
                        className={cn(
                          "flex h-10 min-w-[120px] flex-1 items-center justify-center gap-2 rounded-sm px-3 text-sm font-medium transition-all",
                          sourceType === option
                            ? "bg-background text-foreground shadow-sm ring-1 ring-border/70"
                            : "text-muted-foreground hover:text-foreground"
                        )}
                        onClick={() => selectSourceType(option)}
                      >
                        {option === CREDENTIAL_SOURCE_TYPE.API_KEY ? (
                          <KeyRound className="size-4 shrink-0" />
                        ) : (
                          <Plug className="size-4 shrink-0" />
                        )}
                        <span className="truncate">
                          {option === CREDENTIAL_SOURCE_TYPE.API_KEY ? t("upload:apiKey") : t("upload:oauthAuthorization")}
                        </span>
                      </button>
                    ))}
                    {openLocalLogin ? (
                      <button
                        type="button"
                        disabled={busy}
                        className="flex h-10 min-w-[120px] flex-1 items-center justify-center gap-1.5 rounded-sm px-3 text-sm font-medium text-muted-foreground transition-all hover:bg-background/60 hover:text-foreground"
                        onClick={() => {
                          onClose();
                          openLocalLogin();
                        }}
                      >
                        <Laptop className="size-4 shrink-0" />
                        <span className="truncate">{t("accounts:localLogin.recommendedEntry")}</span>
                        <ArrowUpRight className="size-3.5 shrink-0 opacity-60" />
                      </button>
                    ) : null}
                  </div>
                </div>
              ) : null}

              <Field label={t("upload:accountDisplayName")} description={accountDisplayNameDescription}>
                <Input
                  value={label}
                  placeholder={t("upload:accountDisplayNamePlaceholder")}
                  aria-invalid={sourceType === CREDENTIAL_SOURCE_TYPE.API_KEY && !hasAccountDisplayName}
                  onChange={(event) => onLabelChange(event.target.value)}
                />
              </Field>

              {replacementMode && !takeoverMode ? (
                <p className="text-xs text-muted-foreground">{t("accounts:keepExit")}</p>
              ) : (
                <AccountEgressFields egress={egress} onEgressChange={onEgressChange} busy={busy} oauth={isMultiStepSource} t={t}/>
              )}
              {!replacementMode && accountPurpose === ACCOUNT_PURPOSE.STANDARD ? (
                <div className="flex items-start justify-between gap-5 rounded-md border border-border bg-background px-4 py-3">
                  <div className="min-w-0">
                    <div className="text-sm font-medium text-foreground">
                      {t("upload:joinOfficialMarket")}
                    </div>
                    <p className="mt-1 text-xs leading-5 text-muted-foreground">
                      {t("upload:joinOfficialMarketDescription")}
                    </p>
                  </div>
                  <Switch
                    checked={publicRouteEnabled}
                    aria-label={t("upload:joinOfficialMarket")}
                    onCheckedChange={onPublicRouteEnabledChange}
                  />
                </div>
              ) : null}

              {sourceType === CREDENTIAL_SOURCE_TYPE.API_KEY ? (
                <Field label={t("upload:apiKey")}>
                  <Input
                    type="password"
                    autoComplete="off"
                    spellCheck={false}
                    className="font-mono"
                    placeholder={t("upload:apiKeyPlaceholder")}
                    value={manualSecret}
                    onChange={(event) => onManualSecretChange(event.target.value)}
                  />
                </Field>
              ) : null}
            </div>
          ) : (
            <div className="grid gap-5 p-5 sm:p-6">
              <div className="grid gap-2 border-b border-border/70 pb-4">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone="neutral">{llmProviderLabel(llmProviderCode, t, providerChannels)}</Badge>
                  <Badge tone="neutral">{sourceTypeLabel(sourceType, t)}</Badge>
                  {label.trim() ? <span className="text-sm text-muted-foreground">{label.trim()}</span> : null}
                </div>
                <OutboundDomainNotice domains={selectedChannelDomains} t={t} compact />
              </div>
              <OAuthComposerBody
                t={t}
                busy={busy}
                sourceType={sourceType}
                oauthAuth={oauthAuth}
                oauthCode={oauthCode}
                antigravitySession={antigravitySession}
                claudeCredentialMethod={claudeCredentialMethod}
                claudeImportContent={claudeImportContent}
                antigravityCredentialMethod={antigravityCredentialMethod}
                antigravityImportContent={antigravityImportContent}
                codexCredentialMethod={codexCredentialMethod}
                codexImportContent={codexImportContent}
                kiroCredentialMethod={kiroCredentialMethod}
                kiroDeviceAuth={kiroDeviceAuth}
                kiroAuthMethod={kiroAuthMethod}
                kiroRegion={kiroRegion}
                kiroStartUrl={kiroStartUrl}
                kiroClientId={kiroClientId}
                kiroClientSecret={kiroClientSecret}
                kiroImportContent={kiroImportContent}
                onClaudeCredentialMethodChange={onClaudeCredentialMethodChange}
                onClaudeImportContentChange={onClaudeImportContentChange}
                onAntigravityCredentialMethodChange={onAntigravityCredentialMethodChange}
                onAntigravityImportContentChange={onAntigravityImportContentChange}
                onCodexCredentialMethodChange={onCodexCredentialMethodChange}
                onCodexImportContentChange={onCodexImportContentChange}
                onKiroCredentialMethodChange={onKiroCredentialMethodChange}
                onKiroAuthMethodChange={onKiroAuthMethodChange}
                onKiroRegionChange={onKiroRegionChange}
                onKiroStartUrlChange={onKiroStartUrlChange}
                onKiroClientIdChange={onKiroClientIdChange}
                onKiroClientSecretChange={onKiroClientSecretChange}
                onKiroImportContentChange={onKiroImportContentChange}
                onGenerateOAuthUrl={onGenerateOAuthUrl}
                onStartKiroDeviceAuth={onStartKiroDeviceAuth}
                onOAuthCodeChange={onOAuthCodeChange}
              />
            </div>
          )}
        </div>

        {authenticated && moderationAccountProvisioning && accountPurpose === ACCOUNT_PURPOSE.MODERATION ? <div className="px-5 pb-4 sm:px-6"><UploadWorkerSelect value={targetWorkerName} onChange={onTargetWorkerChange} disabled={busy} t={t} /></div> : null}
        <div className="flex shrink-0 flex-col-reverse gap-2 border-t border-border/70 bg-muted/20 px-5 py-4 sm:flex-row sm:justify-end sm:px-6">
          {step === 2 ? (
            <Button variant="outline" className="sm:mr-auto" onClick={() => setStep(1)} disabled={busy}>
              <ArrowLeft className="size-4" />
              {t("upload:previousStep")}
            </Button>
          ) : (
            <Button variant="outline" onClick={onClose} disabled={busy}>
              {t("common:cancel")}
            </Button>
          )}
          {isMultiStepSource && step === 1 ? (
            <Button onClick={() => setStep(2)} disabled={busy || needsProxy(egress) || !sourceOptions.includes(sourceType) || !authModeSupported}>
              {t("upload:nextStep")}
              <ArrowRight className="size-4" />
            </Button>
          ) : (
            <>
              {!replacementMode && !enterpriseByok ? (
                <Button variant="outline" onClick={onSaveLocal} disabled={busy || !canSave || needsProxy(egress)}>
                  <Database className="size-4" />
                  {t("upload:saveLocal")}
                </Button>
              ) : null}
              <Button onClick={onSaveAndUpload} disabled={busy || !canSave || !authenticated || (accountPurpose === ACCOUNT_PURPOSE.MODERATION && !targetWorkerName) || needsProxy(egress)}>
                {busy ? <Loader2 className="size-4 animate-spin" /> : <UploadCloud className="size-4" />}
                {t("upload:saveAndUpload")}
              </Button>
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function AccountStepIndicator({ step, t }: { step: 1 | 2; t: Translate }) {
  return (
    <div className="shrink-0 border-b border-border/70 px-5 py-4 sm:px-6">
      <div className="mx-auto grid max-w-md grid-cols-2 items-center gap-3 sm:flex sm:justify-center sm:gap-0">
        <StepMarker number={1} label={t("upload:basicInformation")} active completed={step > 1} />
        <div className={cn("mx-3 hidden h-px min-w-8 flex-1 sm:block", step > 1 ? "bg-primary" : "bg-border")} />
        <StepMarker number={2} label={t("upload:authorization")} active={step >= 2} completed={false} />
      </div>
    </div>
  );
}

function StepMarker({
  number,
  label,
  active,
  completed
}: {
  number: number;
  label: string;
  active: boolean;
  completed: boolean;
}) {
  return (
    <div className="flex min-w-0 items-center justify-center gap-2 sm:shrink-0">
      <span
        className={cn(
          "flex size-7 items-center justify-center rounded-full text-xs font-semibold",
          active ? "bg-primary text-primary-foreground" : "bg-muted text-muted-foreground"
        )}
      >
        {completed ? <Check className="size-3.5" /> : number}
      </span>
      <span className={cn("min-w-0 text-xs font-medium leading-tight sm:text-sm", active ? "text-foreground" : "text-muted-foreground")}>
        {label}
      </span>
    </div>
  );
}

const codexCredentialMethodLabels: Record<CodexCredentialMethod, string> = {
  [CREDENTIAL_SETUP_METHOD.OAUTH]: "upload:codexCredentialMethodOAuth",
  [CREDENTIAL_SETUP_METHOD.TOKEN]: "upload:codexCredentialMethodToken",
  [CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN]: "upload:codexCredentialMethodRefreshToken"
};

const claudeCredentialMethodLabels: Record<ClaudeCredentialMethod, string> = {
  [CREDENTIAL_SETUP_METHOD.OAUTH]: "upload:claudeCredentialMethodOAuth",
  [CREDENTIAL_SETUP_METHOD.SETUP_TOKEN]: "upload:claudeOAuthSetupToken",
  [CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN]: "upload:claudeCredentialMethodRefreshToken"
};

const antigravityCredentialMethodLabels: Record<AntigravityCredentialMethod, string> = {
  [CREDENTIAL_SETUP_METHOD.OAUTH]: "upload:antigravityCredentialMethodOAuth",
  [CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN]: "upload:antigravityCredentialMethodRefreshToken"
};

const kiroCredentialMethodLabels: Record<KiroCredentialMethod, string> = {
  [CREDENTIAL_SETUP_METHOD.DEVICE_AUTH]: "upload:kiroCredentialMethodDeviceAuth",
  [CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN]: "upload:kiroCredentialMethodRefreshToken"
};

function OAuthComposerBody({
  t,
  busy,
  sourceType,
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
  onClaudeCredentialMethodChange,
  onClaudeImportContentChange,
  onAntigravityCredentialMethodChange,
  onAntigravityImportContentChange,
  onCodexCredentialMethodChange,
  onCodexImportContentChange,
  onKiroCredentialMethodChange,
  onKiroAuthMethodChange,
  onKiroRegionChange,
  onKiroStartUrlChange,
  onKiroClientIdChange,
  onKiroClientSecretChange,
  onKiroImportContentChange,
  onGenerateOAuthUrl,
  onStartKiroDeviceAuth,
  onOAuthCodeChange
}: {
  t: Translate;
  busy: boolean;
  sourceType: SourceType;
  oauthAuth: LlmProviderOAuthAuthUrl | null;
  oauthCode: string;
  antigravitySession: AntigravityOAuthSessionView | null;
  claudeCredentialMethod: ClaudeCredentialMethod;
  claudeImportContent: string;
  antigravityCredentialMethod: AntigravityCredentialMethod;
  antigravityImportContent: string;
  codexCredentialMethod: CodexCredentialMethod;
  codexImportContent: string;
  kiroCredentialMethod: KiroCredentialMethod;
  kiroDeviceAuth: KiroDeviceAuthStartView | null;
  kiroAuthMethod: KiroImportAuthMethod;
  kiroRegion: string;
  kiroStartUrl: string;
  kiroClientId: string;
  kiroClientSecret: string;
  kiroImportContent: string;
  onClaudeCredentialMethodChange: (method: ClaudeCredentialMethod) => void;
  onClaudeImportContentChange: (value: string) => void;
  onAntigravityCredentialMethodChange: (method: AntigravityCredentialMethod) => void;
  onAntigravityImportContentChange: (value: string) => void;
  onCodexCredentialMethodChange: (method: CodexCredentialMethod) => void;
  onCodexImportContentChange: (value: string) => void;
  onKiroCredentialMethodChange: (method: KiroCredentialMethod) => void;
  onKiroAuthMethodChange: (method: KiroImportAuthMethod) => void;
  onKiroRegionChange: (value: string) => void;
  onKiroStartUrlChange: (value: string) => void;
  onKiroClientIdChange: (value: string) => void;
  onKiroClientSecretChange: (value: string) => void;
  onKiroImportContentChange: (value: string) => void;
  onGenerateOAuthUrl: () => void;
  onStartKiroDeviceAuth: () => void;
  onOAuthCodeChange: (value: string) => void;
}) {
  return (
    <div className="grid gap-4">
      {sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH ? (
        <div className="grid gap-2">
          <Label>{t("upload:codexCredentialMethod")}</Label>
          <div className="grid grid-cols-3 gap-1 rounded-md border bg-muted/40 p-1">
            {([
              CREDENTIAL_SETUP_METHOD.OAUTH,
              CREDENTIAL_SETUP_METHOD.TOKEN,
              CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN
            ] as const).map((method) => (
              <Button
                key={method}
                size="sm"
                variant={codexCredentialMethod === method ? "default" : "ghost"}
                className="h-auto min-h-9 min-w-0 whitespace-normal px-2 py-2 text-center text-xs sm:text-sm"
                onClick={() => onCodexCredentialMethodChange(method)}
              >
                {t(codexCredentialMethodLabels[method])}
              </Button>
            ))}
          </div>
        </div>
      ) : null}
      {sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH ? (
        <div className="grid gap-2">
          <Label>{t("upload:claudeCredentialMethod")}</Label>
          <div className="grid grid-cols-3 gap-1 rounded-md border bg-muted/40 p-1">
            {([
              CREDENTIAL_SETUP_METHOD.OAUTH,
              CREDENTIAL_SETUP_METHOD.SETUP_TOKEN,
              CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN
            ] as const).map((method) => (
              <Button
                key={method}
                size="sm"
                variant={claudeCredentialMethod === method ? "default" : "ghost"}
                className="h-auto min-h-9 min-w-0 whitespace-normal px-2 py-2 text-center text-xs sm:text-sm"
                onClick={() => onClaudeCredentialMethodChange(method)}
              >
                {t(claudeCredentialMethodLabels[method])}
              </Button>
            ))}
          </div>
        </div>
      ) : null}
      {sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH ? (
        <div className="grid gap-2">
          <Label>{t("upload:antigravityCredentialMethod")}</Label>
          <div className="grid grid-cols-2 gap-1 rounded-md border bg-muted/40 p-1">
            {([
              CREDENTIAL_SETUP_METHOD.OAUTH,
              CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN
            ] as const).map((method) => (
              <Button
                key={method}
                size="sm"
                variant={antigravityCredentialMethod === method ? "default" : "ghost"}
                className="h-auto min-h-9 min-w-0 whitespace-normal px-2 py-2 text-center text-xs sm:text-sm"
                onClick={() => onAntigravityCredentialMethodChange(method)}
              >
                {t(antigravityCredentialMethodLabels[method])}
              </Button>
            ))}
          </div>
        </div>
      ) : null}
      {sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH ? (
        <div className="grid gap-2">
          <Label>{t("upload:kiroCredentialMethod")}</Label>
          <div className="grid grid-cols-2 gap-1 rounded-md border bg-muted/40 p-1">
            {([
              CREDENTIAL_SETUP_METHOD.DEVICE_AUTH,
              CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN
            ] as const).map((method) => (
              <Button
                key={method}
                size="sm"
                variant={kiroCredentialMethod === method ? "default" : "ghost"}
                className="h-auto min-h-9 min-w-0 whitespace-normal px-2 py-2 text-center text-xs sm:text-sm"
                onClick={() => onKiroCredentialMethodChange(method)}
              >
                {t(kiroCredentialMethodLabels[method])}
              </Button>
            ))}
          </div>
        </div>
      ) : null}

      {sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH && codexCredentialMethod !== CREDENTIAL_SETUP_METHOD.OAUTH ? (
        <CodexImportBody
          t={t}
          method={codexCredentialMethod}
          content={codexImportContent}
          onContentChange={onCodexImportContentChange}
        />
      ) : sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH && claudeCredentialMethod === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN ? (
        <RefreshTokenImportBody
          content={claudeImportContent}
          label={t("upload:claudeRefreshToken")}
          description={t("upload:claudeRefreshTokenDescription")}
          placeholder={t("upload:claudeRefreshTokenPlaceholder")}
          onContentChange={onClaudeImportContentChange}
        />
      ) : sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH && antigravityCredentialMethod === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN ? (
        <RefreshTokenImportBody
          content={antigravityImportContent}
          label={t("upload:antigravityRefreshToken")}
          description={t("upload:antigravityRefreshTokenDescription")}
          placeholder={t("upload:antigravityRefreshTokenPlaceholder")}
          onContentChange={onAntigravityImportContentChange}
        />
      ) : sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH && kiroCredentialMethod === CREDENTIAL_SETUP_METHOD.DEVICE_AUTH ? (
        <KiroDeviceAuthBody
          t={t}
          busy={busy}
          kiroDeviceAuth={kiroDeviceAuth}
          region={kiroRegion}
          startUrl={kiroStartUrl}
          onRegionChange={onKiroRegionChange}
          onStartUrlChange={onKiroStartUrlChange}
          onStartDeviceAuth={onStartKiroDeviceAuth}
        />
      ) : sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH && kiroCredentialMethod === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN ? (
        <KiroRefreshTokenBody
          t={t}
          authMethod={kiroAuthMethod}
          region={kiroRegion}
          startUrl={kiroStartUrl}
          clientId={kiroClientId}
          clientSecret={kiroClientSecret}
          content={kiroImportContent}
          onAuthMethodChange={onKiroAuthMethodChange}
          onRegionChange={onKiroRegionChange}
          onStartUrlChange={onKiroStartUrlChange}
          onClientIdChange={onKiroClientIdChange}
          onClientSecretChange={onKiroClientSecretChange}
          onContentChange={onKiroImportContentChange}
        />
      ) : (
        <OAuthAuthorizationBody
          t={t}
          busy={busy}
          isAntigravity={sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH}
          antigravitySession={antigravitySession}
          oauthAuth={oauthAuth}
          oauthCode={oauthCode}
          onGenerateOAuthUrl={onGenerateOAuthUrl}
          onOAuthCodeChange={onOAuthCodeChange}
        />
      )}
    </div>
  );
}

function OAuthAuthorizationBody({
  t,
  busy,
  isAntigravity,
  antigravitySession,
  oauthAuth,
  oauthCode,
  onGenerateOAuthUrl,
  onOAuthCodeChange
}: {
  t: Translate;
  busy: boolean;
  isAntigravity: boolean;
  antigravitySession: AntigravityOAuthSessionView | null;
  oauthAuth: LlmProviderOAuthAuthUrl | null;
  oauthCode: string;
  onGenerateOAuthUrl: () => void;
  onOAuthCodeChange: (value: string) => void;
}) {
  return (
    <div className="grid gap-4">
      <div className="grid gap-3 rounded-md border bg-card p-4 shadow-sm">
        <div className="flex min-w-0 flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div className="flex min-w-0 gap-3">
            <div className="flex size-7 shrink-0 items-center justify-center rounded-md bg-foreground text-xs font-semibold text-background">
              1
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold text-foreground">{t("upload:oauthStepAuthorize")}</div>
              <div className="mt-1 text-xs leading-5 text-muted-foreground">
                {isAntigravity ? t("upload:antigravityStepAuthorizeDescription") : t("upload:oauthStepAuthorizeDescription")}
              </div>
            </div>
          </div>
          <Button className="h-9 sm:shrink-0" onClick={onGenerateOAuthUrl} disabled={busy}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <Plug className="size-4" />}
            {t("upload:generateOAuthUrl")}
          </Button>
        </div>
        {oauthAuth ? (
          <div className="grid gap-2">
            <Label>{t("upload:oauthUrl")}</Label>
            <div className="grid gap-2 sm:grid-cols-[minmax(0,1fr)_auto]">
              <Input className="font-mono text-xs" value={oauthAuth.authUrl} readOnly />
              <Button asChild variant="outline">
                <a href={oauthAuth.authUrl} target="_blank" rel="noreferrer">
                  {t("upload:openOAuthUrl")}
                </a>
              </Button>
            </div>
            <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              <Badge tone="neutral">{oauthAuth.flow}</Badge>
              <span>{t("upload:oauthSessionExpiresAt", { time: formatUnixTime(oauthAuth.expiresAtUnix) })}</span>
            </div>
            {isAntigravity && antigravitySession ? (
              <div className={cn(
                "mt-1 flex items-center gap-2 rounded-md border px-3 py-2 text-xs",
                antigravitySession.status === OAUTH_LOGIN_SESSION_STATUS.CALLBACK_RECEIVED
                  ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400"
                  : antigravitySession.status === OAUTH_LOGIN_SESSION_STATUS.FAILED
                    ? "border-destructive/30 bg-destructive/10 text-destructive"
                    : "border-border bg-muted/40 text-muted-foreground"
              )}>
                {antigravitySession.status === OAUTH_LOGIN_SESSION_STATUS.CALLBACK_RECEIVED ? (
                  <CheckCircle2 className="size-4 shrink-0" />
                ) : antigravitySession.status === OAUTH_LOGIN_SESSION_STATUS.PENDING ? (
                  <Loader2 className="size-4 shrink-0 animate-spin" />
                ) : null}
                <span>
                  {antigravitySession.status === OAUTH_LOGIN_SESSION_STATUS.CALLBACK_RECEIVED
                    ? t("upload:antigravityCallbackReceived")
                    : antigravitySession.status === OAUTH_LOGIN_SESSION_STATUS.FAILED
                      ? antigravitySession.error || t("upload:antigravityCallbackFailed")
                      : t("upload:antigravityCallbackWaiting")}
                </span>
              </div>
            ) : null}
          </div>
        ) : null}
      </div>

      <div className="grid gap-3 rounded-md border bg-card p-4 shadow-sm">
        <div className="flex min-w-0 gap-3">
          <div className="flex size-7 shrink-0 items-center justify-center rounded-md bg-foreground text-xs font-semibold text-background">
            2
          </div>
          <div className="min-w-0">
            <div className="text-sm font-semibold text-foreground">{t("upload:oauthStepExchange")}</div>
            <div className="mt-1 text-xs leading-5 text-muted-foreground">
              {isAntigravity ? t("upload:antigravityStepExchangeDescription") : t("upload:oauthStepExchangeDescription")}
            </div>
          </div>
        </div>
        <Field label={t("upload:oauthCode")}>
          <Textarea
            className="min-h-24 resize-y font-mono text-xs"
            placeholder={isAntigravity ? t("upload:antigravityOAuthCodePlaceholder") : t("upload:oauthCodePlaceholder")}
            value={oauthCode}
            onChange={(event) => onOAuthCodeChange(event.target.value)}
          />
        </Field>
      </div>
    </div>
  );
}

// Commercial IAM Identity Center regions supported by Kiro.
const kiroRegionPresets: readonly string[] = [
  "us-east-1", "us-east-2", "us-west-1", "us-west-2",
  "ap-south-1", "ap-northeast-3", "ap-northeast-2", "ap-southeast-1",
  "ap-southeast-2", "ap-northeast-1", "ca-central-1",
  "eu-central-1", "eu-west-1", "eu-west-2", "eu-west-3", "eu-north-1",
  "sa-east-1"
];

function KiroRegionField({ t, region, onRegionChange, disabled }: {
  t: Translate;
  region: string;
  onRegionChange: (value: string) => void;
  disabled?: boolean;
}) {
  const [manual, setManual] = useState(false);
  const custom = manual || !kiroRegionPresets.includes(region);
  return <Field label={t("upload:kiroRegion")}>
    <Select value={custom ? "custom" : region} disabled={disabled} onValueChange={value => {
      setManual(value === "custom");
      if (value !== "custom") onRegionChange(value);
    }}>
      <SelectTrigger className="w-full" aria-label={t("upload:kiroRegion")}><SelectValue /></SelectTrigger>
      <SelectContent>
        {kiroRegionPresets.map(value => <SelectItem key={value} value={value}>{value}</SelectItem>)}
        <SelectItem value="custom">{t("upload:kiroRegionCustom")}</SelectItem>
      </SelectContent>
    </Select>
    {custom ? <Input aria-label={t("upload:kiroRegionCustom")} value={region} onChange={event => onRegionChange(event.target.value)} disabled={disabled} /> : null}
  </Field>;
}

function KiroDeviceAuthBody({
  t,
  busy,
  kiroDeviceAuth,
  region,
  startUrl,
  onRegionChange,
  onStartUrlChange,
  onStartDeviceAuth
}: {
  t: Translate;
  busy: boolean;
  kiroDeviceAuth: KiroDeviceAuthStartView | null;
  region: string;
  startUrl: string;
  onRegionChange: (value: string) => void;
  onStartUrlChange: (value: string) => void;
  onStartDeviceAuth: () => void;
}) {
  const [copiedCode, setCopiedCode] = useState(false);

  async function copyUserCode() {
    if (!kiroDeviceAuth?.userCode) return;
    await navigator.clipboard.writeText(kiroDeviceAuth.userCode);
    setCopiedCode(true);
    window.setTimeout(() => setCopiedCode(false), 1800);
  }

  return (
    <div className="grid gap-4">
      <div className="grid gap-3 sm:grid-cols-2">
        <KiroRegionField t={t} region={region} onRegionChange={onRegionChange} disabled={busy} />
        <Field label={t("upload:kiroStartUrl")} description={t("upload:kiroStartUrlDescription")}>
          <Input
            value={startUrl}
            placeholder="https://view.awsapps.com/start"
            onChange={(event) => onStartUrlChange(event.target.value)}
            disabled={busy}
          />
        </Field>
      </div>

      <div className="grid gap-3 rounded-md border bg-card p-4 shadow-sm">
        <div className="flex min-w-0 flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div className="min-w-0">
            <div className="text-sm font-semibold text-foreground">{t("upload:kiroDeviceStepTitle")}</div>
            <div className="mt-1 text-xs leading-5 text-muted-foreground">{t("upload:kiroDeviceStepDescription")}</div>
          </div>
          <Button className="h-9 sm:shrink-0" onClick={onStartDeviceAuth} disabled={busy}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <Plug className="size-4" />}
            {t("upload:kiroStartDeviceAuth")}
          </Button>
        </div>

        {kiroDeviceAuth ? (
          <div className="grid gap-3 rounded-md border border-border/70 bg-muted/25 p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <div className="text-xs text-muted-foreground">{t("upload:kiroUserCode")}</div>
                <div className="mt-0.5 font-mono text-lg font-semibold tracking-wider text-foreground">
                  {kiroDeviceAuth.userCode}
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button type="button" size="sm" variant="outline" onClick={() => void copyUserCode()}>
                  {copiedCode ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                  {t(copiedCode ? "upload:kiroUserCodeCopied" : "upload:kiroCopyUserCode")}
                </Button>
                <Button asChild size="sm">
                  <a href={kiroDeviceAuth.verificationUriComplete || kiroDeviceAuth.verificationUri} target="_blank" rel="noreferrer">
                    {t("upload:openOAuthUrl")}
                    <ExternalLink className="size-3.5" />
                  </a>
                </Button>
              </div>
            </div>
            <div className="flex items-center gap-2 text-xs text-muted-foreground">
              <Loader2 className="size-3.5 shrink-0 animate-spin" />
              <span>{t("upload:kiroDeviceConfirmHint")}</span>
            </div>
          </div>
        ) : null}
      </div>
    </div>
  );
}

function KiroRefreshTokenBody({
  t,
  authMethod,
  region,
  startUrl,
  clientId,
  clientSecret,
  content,
  onAuthMethodChange,
  onRegionChange,
  onStartUrlChange,
  onClientIdChange,
  onClientSecretChange,
  onContentChange
}: {
  t: Translate;
  authMethod: KiroImportAuthMethod;
  region: string;
  startUrl: string;
  clientId: string;
  clientSecret: string;
  content: string;
  onAuthMethodChange: (method: KiroImportAuthMethod) => void;
  onRegionChange: (value: string) => void;
  onStartUrlChange: (value: string) => void;
  onClientIdChange: (value: string) => void;
  onClientSecretChange: (value: string) => void;
  onContentChange: (value: string) => void;
}) {
  return (
    <div className="grid gap-3">
      <div className="grid gap-2">
        <Label>{t("upload:kiroAuthMethod")}</Label>
        <div className="grid grid-cols-2 gap-1 rounded-md border bg-background p-1">
          <Button size="sm" variant={authMethod === KIRO_AUTH_METHOD.IDC ? "default" : "ghost"} className="h-9" onClick={() => onAuthMethodChange(KIRO_AUTH_METHOD.IDC)}>
            Builder ID / IDC
          </Button>
          <Button size="sm" variant={authMethod === KIRO_AUTH_METHOD.SOCIAL ? "default" : "ghost"} className="h-9" onClick={() => onAuthMethodChange(KIRO_AUTH_METHOD.SOCIAL)}>
            Social
          </Button>
        </div>
      </div>
      <Field label={t("upload:kiroRefreshToken")} description={t("upload:kiroRefreshTokenDescription")}>
        <Textarea
          className="min-h-24 resize-y font-mono text-xs"
          autoComplete="off"
          spellCheck={false}
          placeholder={t("upload:kiroRefreshTokenPlaceholder")}
          value={content}
          onChange={(event) => onContentChange(event.target.value)}
        />
      </Field>
      {authMethod === KIRO_AUTH_METHOD.IDC ? (
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Client ID">
            <Input value={clientId} onChange={(event) => onClientIdChange(event.target.value)} className="font-mono text-xs" />
          </Field>
          <Field label="Client Secret">
            <Input type="password" value={clientSecret} onChange={(event) => onClientSecretChange(event.target.value)} className="font-mono text-xs" />
          </Field>
          <KiroRegionField t={t} region={region} onRegionChange={onRegionChange} />
          <Field label={t("upload:kiroStartUrl")}>
            <Input value={startUrl} placeholder="https://view.awsapps.com/start" onChange={(event) => onStartUrlChange(event.target.value)} />
          </Field>
        </div>
      ) : (
        <KiroRegionField t={t} region={region} onRegionChange={onRegionChange} />
      )}
    </div>
  );
}

function RefreshTokenImportBody({
  content,
  label,
  description,
  placeholder,
  onContentChange
}: {
  content: string;
  label: string;
  description: string;
  placeholder: string;
  onContentChange: (value: string) => void;
}) {
  return (
    <div className="grid gap-3">
      <Field label={label} description={description}>
        <Textarea
          className="min-h-32 resize-y font-mono text-xs"
          autoComplete="off"
          spellCheck={false}
          placeholder={placeholder}
          value={content}
          onChange={(event) => onContentChange(event.target.value)}
        />
      </Field>
    </div>
  );
}

function CodexImportBody({
  t,
  method,
  content,
  onContentChange
}: {
  t: Translate;
  method: Exclude<CodexCredentialMethod, typeof CREDENTIAL_SETUP_METHOD.OAUTH>;
  content: string;
  onContentChange: (value: string) => void;
}) {
  return (
    <div className="grid gap-3">
      <Field
        label={method === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN ? t("upload:codexRefreshToken") : t("upload:codexAccessToken")}
        description={method === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN ? t("upload:codexRefreshTokenDescription") : t("upload:codexAccessTokenDescription")}
      >
        <Textarea
          className="min-h-32 resize-y font-mono text-xs"
          autoComplete="off"
          spellCheck={false}
          placeholder={method === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN ? t("upload:codexRefreshTokenPlaceholder") : t("upload:codexAccessTokenPlaceholder")}
          value={content}
          onChange={(event) => onContentChange(event.target.value)}
        />
      </Field>
    </div>
  );
}

function Field({
  label,
  description,
  children
}: {
  label: string;
  description?: string;
  children: ReactNode;
}) {
  return (
    <div className="grid content-start gap-1.5">
      <Label>{label}</Label>
      {children}
      {description ? <p className="text-xs leading-5 text-muted-foreground">{description}</p> : null}
    </div>
  );
}

function formatUnixTime(value: number) {
  if (!Number.isFinite(value) || value <= 0) {
    return "-";
  }
  return new Date(value * 1000).toLocaleString();
}
