import { webErrorStatus, type FailureRecord, type RemoteErrorIdentity } from "./i18n/generated/resolve-error";
import browserStatuses from "./browser-statuses.json";
import type { ErrorParameters } from "./i18n/generated/resolve-error";
import {
  ACCOUNT_COMMAND_PHASE,
  ACCOUNT_PURPOSE,
  CONNECTION_TEST_SSE_EVENT,
  CREDENTIAL_IMPORT_FORMAT,
  OAUTH_LOGIN_SESSION_STATUS,
  PARTNER_ACCOUNT_DATA_FORMAT,
  PARTNER_SSE_EVENT,
  TRUST_RELEASE_HISTORY_KIND,
  TRUST_RELEASE_STATUS,
  type AccountBenefitsResetOutcome,
  type AccountCommandPhase,
  type AccountCommandType,
  type AccountConnectionTestMode,
  type AccountConnectionTestStatus,
  type AccountEgressSource,
  type AccountErrorOperationType,
  type AccountMaintenanceProbeStatus,
  type AccountProblemImpact,
  type AccountProblemKind,
  type AccountProblemRecovery,
  type AccountProblemScopeType,
  type AccountPurpose,
  type AccountRecovery,
  type AuthorizationState,
  type AvailabilityState,
  type ChannelTypeCode,
  type ClientCleanupStatus,
  type ClientProduct,
  type ClientUpdatePhase,
  type ConcurrencyState,
  type ConnectionTestStreamStage,
  type CredentialImportFormat,
  type CredentialKind,
  type CredentialState,
  type DeploymentState,
  type DistributionKind,
  type EffortVariantLevel,
  type KiroAuthMethod,
  type LifecycleRowIntent,
  type LifecycleSummaryPhase,
  type LocalAccountIntent,
  type LocalLoginBindingStatus,
  type LocalLoginProvider,
  type LocalLoginRenewalStatus,
  type LocalLoginStatus,
  type MaintenanceOwner,
  type ModelCapabilityStatus,
  type NetworkRouteCircuitState,
  type NetworkRouteSubjectType,
  type NetworkRouteTransport,
  type PartnerAccountCircuitState,
  type PartnerAccountEventStatus,
  type PartnerAccountEventType,
  type PartnerAccountKeyType,
  type PartnerCredentialAuthMode,
  type PartnerCredentialRefreshOwner,
  type PartnerInstanceAccess,
  type PartnerProxyFallbackMode,
  type PartnerProxyProbeStatus,
  type PartnerProxyProtocol,
  type PartnerProxyQualityStatus,
  type ProxyImportItemStatus,
  type ProxyListSortBy,
  type ProxyListSortOrder,
  type ProxyListStatus,
  type ProxyQualityCheckStatus,
  type QuotaState,
  type QuotaWindowObservationStatus,
  type QuotaWindowScopeType,
  type RateLimitState,
  type RegistrationState,
  type ServingReasonDimension,
  type ServingReasonEffect,
  type ServingReasonSource,
  type ServingState,
  type TeeRegistryErrorCode,
  type TeeTrustMode,
  type TeeTrustProfileState,
  type TrustReleaseHistoryKind,
  type TrustReleaseStatus,
  type WorkerCredentialStatus,
  type WorkerRuntimeState,
  type WorkerRuntimeStatus,
} from "./constants/domain";
import { PartnerWebErrorCode } from "./constants/error-codes";

export type {
  AccountBenefitsResetOutcome,
  AccountCommandPhase,
  AccountCommandType,
  AccountConnectionTestMode,
  AccountConnectionTestStatus,
  AccountEgressSource,
  AccountErrorOperationType,
  AccountMaintenanceProbeStatus,
  AccountProblemImpact,
  AccountProblemKind,
  AccountProblemRecovery,
  AccountProblemScopeType,
  AccountPurpose,
  AccountRecovery,
  ChannelTypeCode,
  ClientCleanupStatus,
  ClientProduct,
  ClientUpdatePhase,
  ConnectionTestStreamStage,
  CredentialImportFormat,
  CredentialKind,
  DistributionKind,
  KiroAuthMethod,
  LifecycleRowIntent,
  LifecycleSummaryPhase,
  LocalAccountIntent,
  LocalLoginBindingStatus,
  LocalLoginProvider,
  LocalLoginRenewalStatus,
  LocalLoginStatus,
  ModelCapabilityStatus,
  NetworkRouteCircuitState,
  NetworkRouteSubjectType,
  NetworkRouteTransport,
  PartnerAccountCircuitState,
  PartnerAccountEventStatus,
  PartnerAccountEventType,
  PartnerAccountKeyType,
  PartnerCredentialAuthMode,
  PartnerCredentialRefreshOwner,
  PartnerInstanceAccess,
  PartnerProxyFallbackMode,
  PartnerProxyProbeStatus,
  PartnerProxyProtocol,
  PartnerProxyQualityStatus,
  ProxyImportItemStatus,
  ProxyListSortBy,
  ProxyListSortOrder,
  ProxyListStatus,
  ProxyQualityCheckStatus,
  QuotaWindowObservationStatus,
  QuotaWindowScopeType,
  ServingReasonDimension,
  ServingReasonEffect,
  ServingReasonSource,
  ServingState,
  TeeRegistryErrorCode,
  TeeTrustMode,
  TeeTrustProfileState,
  TrustReleaseHistoryKind,
  TrustReleaseStatus,
  WorkerCredentialStatus,
  WorkerRuntimeStatus,
};

type ApiSuccessResponse<T> = { bizCode: number; success: true; message: string; data: T };
type ApiFailureResponse = { success: false; failure: FailureRecord; remoteError?: RemoteErrorIdentity };
type ApiResponse<T> = ApiSuccessResponse<T> | ApiFailureResponse;

export class PartnerWebApiError extends Error {
  constructor(readonly failure: FailureRecord, readonly status: number, readonly remoteError?: RemoteErrorIdentity, options?: ErrorOptions) {
    super(failure.identity.message, options);
    this.name = "PartnerWebApiError";
  }
  get bizCode() { return this.failure.identity.bizCode; }
  get errorCode() { return this.failure.identity.errorCode; }
}

export function browserError(errorCode: PartnerWebErrorCode, params: ErrorParameters = {}, options?: ErrorOptions) {
  const status = browserStatuses.find(value => value.errorCode === errorCode);
  if (!status) throw new Error("Unregistered browser error: " + errorCode);
  return new PartnerWebApiError({
    identity: { bizCode: status.bizCode, errorCode, httpCode: status.httpCode, message: status.message },
    params,
  }, status.httpCode, undefined, options);
}

export type PartnerWebStatus = {
  clientVersion: string;
  relayServiceUrl: string;
  userId: string;
  authenticated: boolean;
  storageDriver: string;
  debugMode: boolean;
  networkConfigLocked: boolean;
};

export type ClientUpdateSnapshot = {
  autoUpdateEnabled: boolean;
  build: {
    product: ClientProduct;
    distributionKind: DistributionKind;
    version: string;
    targetOs: string;
    targetArch: string;
    instanceId: string;
    installSupported: boolean;
  };
  phase: ClientUpdatePhase;
  resolution: {
    latestVersion?: string | null;
    updateAvailable: boolean;
    required: boolean;
    minimumVersion?: string | null;
    releaseNotes?: string | null;
    publishedTime?: number | null;
  } | null;
  downloadedBytes: number;
  totalBytes?: number | null;
  activeSource?: string | null;
  operationHistory: import("./api/operation-history").OperationHistory;
  checkedAt?: number | null;
  operationId?: string | null;
};

export type PartnerSessionView = {
  valid: boolean;
  userId: string;
  username: string | null;
  orgId?: string | null;
  orgSlug?: string | null;
  orgName?: string | null;
  isOrgPartnerKey?: boolean;
  capabilities?: {
    available: boolean;
    moderationAccountProvisioning: boolean;
  };
};

export type TeeTrustPolicy = {
  mode: TeeTrustMode;
  trustedProfileIds: string[];
  blockedProfileIds: string[];
};

export type CpaTrustPolicy = {
  mode: TeeTrustMode;
  trustedCpaSha256s: string[];
  blockedCpaSha256s: string[];
};

export type TeeTrustProfile = {
  id: string;
  teeProfile: string;
  teeProfileLabel: string;
  evidenceFormat: string;
  evidenceFormatLabel: string;
  attestedWorkerVersion: string;
  gitCommit?: string | null;
  claimCount: number;
  claims: TeeTrustClaim[];
  state: TeeTrustProfileState;
};

export type TeeTrustClaim = {
  name: string;
  value: string;
};

export type CpaRuntimeStatus = {
  available: boolean;
  activeVersion: string | null;
  activeGitCommit: string | null;
  activeBinarySha256: string | null;
  activatedAtUnixMillis: number | null;
  observedVersion: string | null;
  observedGitCommit: string | null;
  observedBinarySha256: string | null;
  previousObservedBinarySha256: string | null;
  hotSwapDetected: boolean;
  lastObservedAtUnix: number | null;
  state: TeeTrustProfileState | null;
};

export type TeeReleaseHistoryEntry = {
  releaseId: string;
  releaseVersion: string;
  releaseSequence: number;
  gitCommit: string;
  bundleSha256: string;
  registrySha256: string;
  status: TrustReleaseStatus;
  issuedAtUnixMillis: number;
  publishedAtUnixMillis: number | null;
};

export type CpaReleaseHistoryEntry = {
  releaseId: string;
  version: string;
  gitCommit: string;
  binarySha256: string;
  status: TrustReleaseStatus;
  activatedAtUnixMillis: number | null;
  createdAtUnixMillis: number;
  state: TeeTrustProfileState | null;
};

export type TrustReleaseHistoryStatusFilter =
  | ""
  | typeof TRUST_RELEASE_STATUS.ACTIVE
  | typeof TRUST_RELEASE_STATUS.RETIRED;

export type TrustReleaseHistoryPageItem = {
  kind: TrustReleaseHistoryKind;
  releaseId: string;
  version: string;
  releaseSequence: number | null;
  gitCommit: string | null;
  digest: string;
  registrySha256: string | null;
  status: TrustReleaseStatus;
  timestampUnixMillis: number;
  issuedAtUnixMillis: number | null;
  publishedAtUnixMillis: number | null;
};

export type TrustReleaseHistoryPage = {
  items: TrustReleaseHistoryPageItem[];
  total: number;
  pageNo: number;
  pageSize: number;
  totalPages: number;
};

export type TrustReleaseHistoryQuery = {
  kind?: TrustReleaseHistoryKind;
  status?: TrustReleaseHistoryStatusFilter;
  pageNo?: number;
  pageSize?: number;
};

export type TeeTrustStatus = {
  policy: TeeTrustPolicy;
  cpaPolicy: CpaTrustPolicy;
  registry: {
    available: boolean;
    verified: boolean;
    version: string | null;
    publishedAt: string | null;
    profileCount: number;
    errorCode: TeeRegistryErrorCode | null;
  };
  profiles: TeeTrustProfile[];
  cpaRuntime: CpaRuntimeStatus;
  teeReleases: TeeReleaseHistoryEntry[];
  cpaReleases: CpaReleaseHistoryEntry[];
  attestationMaxAgeSeconds: number;
};

export type TeeTrustPolicyUpdateRequest = {
  policy?: TeeTrustPolicy;
  cpaPolicy?: CpaTrustPolicy;
};

export type AccountEgress = { egressSource: AccountEgressSource; proxyId?: string };

export type PartnerCredentialRequest = AccountEgress & {
  moderation?: boolean;
  llmProviderCode?: string;
  channelId?: string;
  channelCode?: string;
  upstreamAccountId?: string;
  label: string;
  email?: string;
  accessToken: string;
  refreshToken?: string;
  idToken?: string;
  accountId?: string;
  authMode?: PartnerCredentialAuthMode;
  cpaProvider?: string;
  cpaAuthJson?: string;
  accessTokenExpiresAtUnix?: number;
  accessTokenExpiresInSeconds?: number;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export type PartnerAccountDataFile = {
  format: typeof PARTNER_ACCOUNT_DATA_FORMAT;
  version: 1;
  accounts: PartnerCredentialRequest[];
};

export function exportPartnerAccountData(accountKeys: string[]) {
  return apiPost<PartnerAccountDataFile>("/partner-llm-accounts/data/export", { accountKeys });
}

export type LlmProviderOAuthAuthUrl = {
  authUrl: string;
  sessionId: string;
  state: string;
  llmProviderCode: string;
  channelCode: string;
  flow: string;
  redirectUri: string;
  scope: string;
  expiresAtUnix: number;
};

export type LlmProviderOAuthExchangeCodeRequest = AccountEgress & {
  sessionId: string;
  code: string;
  state?: string;
  redirectUri?: string;
  label?: string;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  moderation?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export type OpenAiCodexCredentialImportRequest = AccountEgress & {
  format: CredentialImportFormat;
  content: string;
  label?: string;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  moderation?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export type LlmProviderChannelPlanView = {
  planId: string;
  channelId: string;
  llmProviderCode: string;
  channelCode: string;
  planCode: string;
  displayName: string;
  sortOrder: number;
};

export type LlmProviderChannelView = {
  customChannelId?: string;
  channelId: string;
  llmProviderCode: string;
  channelTypeId: string;
  channelTypeCode: ChannelTypeCode;
  channelTypeDisplayName: string;
  channelCode: string;
  displayName: string;
  status: string;
  sortOrder: number;
  plans: LlmProviderChannelPlanView[];
  credentialAuthModes: PartnerCredentialAuthMode[];
  allowedUpstreamDomains?: string[];
};

export type LlmProviderChannelTreeView = {
  llmProviderCode: string;
  displayName: string;
  sortOrder: number;
  channels: LlmProviderChannelView[];
};

export type OAuthAccountView = {
  egressSource: AccountEgressSource | null;
  localLogin: { provider: LocalLoginProvider; enabled: boolean; status: LocalLoginBindingStatus | (string & {}) } | null;
  takeoverPending: boolean;
  refreshOwner: PartnerCredentialRefreshOwner;
  localAccountId: string;
  accountKey: string;
  desiredIntent: LocalAccountIntent;
  llmProviderCode: string;
  accountPurpose: AccountPurpose;
  orgId?: string | null;
  customChannelId?: string | null;
  moderationModel: string | null;
  targetWorkerName: string | null;
  channelCode: string | null;
  upstreamAccountId: string;
  label: string;
  email: string | null;
  accountId: string | null;
  credentialKind: CredentialKind;
  credentialHint: string | null;
  authMode: PartnerCredentialAuthMode | null;
  refreshTokenPresent: boolean;
  idTokenPresent: boolean;
  accessTokenPresent: boolean;
  accessTokenExpiresAtUnix: number;
  createdAtUnix: number;
  updatedAtUnix: number;
  lastRefreshUnix: number | null;
  credentialRegistrationId: string | null;
  runtimeConfigRevision: number;
  runtimeConfigRevisionId: string;
  tokenRevision: number;
  credentialIdentity: string;
  credentialIdentityType: PartnerAccountKeyType;
  proxy: PartnerProxyConfig | null;
  allowedUpstreamDomains?: string[];
  allowedUpstreamDomainsExact?: boolean;
};

export type PartnerProxyConfig = {
  proxyId: string;
  displayName: string;
  protocol: PartnerProxyProtocol;
  host: string;
  port: number;
  username: string | null;
  password?: string | null;
  expiresAtUnix: number | null;
  fallbackMode: PartnerProxyFallbackMode;
  fallbackProxy?: PartnerProxyConfig | null;
};

export type PartnerProxyView = PartnerProxyConfig & {
  nodeConnectSample?: { nodeId: string; nodeRevision: string; connectMillis: number; measuredAtUnixMillis: number } | null;
  passwordConfigured: boolean;
  accountCount: number;
  enabled: boolean;
  probeStatus: PartnerProxyProbeStatus;
  observedExitIp: string | null;
  country: string | null;
  countryCode: string | null;
  region: string | null;
  city: string | null;
  latencyMs: number | null;
  lastProbeMessage: string | null;
  lastProbedAtUnix: number | null;
  expiryWarnDays: number;
  fallbackProxyId: string | null;
  fallbackProxyName: string | null;
  qualityStatus: PartnerProxyQualityStatus | null;
  qualitySummary: string | null;
  qualityCheckedAtUnix: number | null;
  qualityItems: PartnerProxyQualityItem[];
  createdAtUnix: number;
  updatedAtUnix: number;
};

export type PartnerProxyProbeResult = {
  success: boolean;
  message: string;
  observedExitIp: string | null;
  country: string | null;
  countryCode: string | null;
  region: string | null;
  city: string | null;
  latencyMs: number | null;
  probedAtUnix: number;
};

export type PartnerProxyQualityTargetStatus = ProxyQualityCheckStatus;

export type PartnerProxyQualityItem = {
  target: string;
  status: PartnerProxyQualityTargetStatus;
  httpStatus: number | null;
  latencyMs: number | null;
  message: string;
};

export type PartnerProxyQualityReport = {
  proxyId: string;
  status: PartnerProxyQualityStatus;
  summary: string;
  observedExitIp: string | null;
  country: string | null;
  countryCode: string | null;
  checkedAtUnix: number;
  items: PartnerProxyQualityItem[];
};

export type PartnerProxyAccountView = {
  accountKey: string;
  displayName: string;
  email: string | null;
  llmProviderCode: string;
  channelCode: string | null;
};

export type SavePartnerProxyRequest = Omit<PartnerProxyConfig, "proxyId" | "fallbackProxy"> & {
  proxyId?: string;
  password?: string | null;
  fallbackProxyId: string | null;
  expiryWarnDays: number;
};

export type PartnerProxyDataItem = {
  proxyId: string;
  displayName: string;
  protocol: PartnerProxyProtocol;
  host: string;
  port: number;
  username: string | null;
  password: string | null;
  enabled: boolean;
  expiresAtUnix: number | null;
  expiryWarnDays: number;
  fallbackMode: PartnerProxyFallbackMode;
  fallbackProxyId: string | null;
};

export type PartnerProxyDataFile = {
  version: number;
  exportedAtUnix: number;
  proxies: PartnerProxyDataItem[];
};

export type PartnerProxyImportResult = { imported: number; updated: number };

export type PartnerProxyPage = {
  items: PartnerProxyView[];
  total: number;
  page: number;
  pageSize: number;
  pages: number;
};

export type PartnerProxyListQuery = {
  page: number;
  pageSize: number;
  search?: string;
  protocol?: PartnerProxyProtocol;
  status?: ProxyListStatus;
  sortBy: ProxyListSortBy;
  sortOrder: ProxyListSortOrder;
};

export type PartnerProxyBatchImportStatus = ProxyImportItemStatus;
export type PartnerProxyBatchImportResult = {
  added: number; updated: number; duplicate: number; invalid: number; failed: number;
  items: Array<{ line: number; display: string; status: PartnerProxyBatchImportStatus; proxyId: string | null; reason: string | null }>;
};

export type PartnerProxyBatchUpdateRequest = {
  proxyIds: string[];
  enabled?: boolean;
  setExpiresAt?: boolean;
  expiresAtUnix?: number | null;
  expiryWarnDays?: number;
  fallbackMode?: PartnerProxyFallbackMode;
  fallbackProxyId?: string | null;
};

export type PartnerProxyBatchUpdateResult = { updated: number; skipped: number; items: Array<{ proxyId: string; success: boolean; reason: string | null }> };
export type PartnerProxyBatchProbeResult = { checked: number; succeeded: number; failed: number };

export type PartnerProxyUrlView = {
  canonical: string;
  hostPort: string;
  hostPortAuth: string;
};

export type PartnerLlmAccountCircuitView = {
  state: PartnerAccountCircuitState;
  available: boolean;
  errorCode: string | null;
  failureCount: number;
  openedUntil: string | null;
  lastReason: string | null;
  updatedAt: string | null;
};

export type PartnerLlmAccountServingView = {
  state: ServingState;
  routingEffective: boolean;
  primaryReason: PartnerLlmAccountServingReason | null;
  blockers: PartnerLlmAccountServingReason[];
  warnings: PartnerLlmAccountServingReason[];
  evaluatedAt: string;
};

export type PartnerLlmAccountServingReason = {
  code: string;
  dimension: ServingReasonDimension;
  source: ServingReasonSource;
  effect: ServingReasonEffect;
  evidence: PartnerLlmAccountProblem | null;
};

export type PartnerLlmAccountStatusSnapshotView = {
  currentProblems: PartnerLlmAccountProblem[];
  authStatus: string;
  quotaStatus: string;
  rateLimitStatus: string;
  concurrencyStatus: string;
  quotaWindows: PartnerLlmAccountSubscriptionQuotaWindowStatusView[];
  currentConcurrency: number;
  maxConcurrency: number | null;
  configuredMaxConcurrency: number | null;
  effectiveMaxConcurrency: number | null;
  requestSuccessCount: number;
  requestFailureCount: number;
  lastSuccessAt: string | null;
  lastFailureAt: string | null;
  lastObservedAt: string | null;
};

export type PartnerLlmAccountProblem = {
  scopeType: AccountProblemScopeType;
  scopeKey: string | null;
  impact: AccountProblemImpact;
  recovery: AccountProblemRecovery;
  eventId: string;
  operationType: string;
  kind: AccountProblemKind;
  model: string | null;
  errorCode: string;
  bizCode: number | null;
  httpCode: number | null;
  message: string | null;
  upstreamStatusCode: number | null;
  upstreamErrorCode: string | null;
  upstreamBody: string | null;
  requestId: string | null;
  occurredAt: string;
};

export type PartnerLlmAccountQuotaWindowCreditBucket = {
  display_name?: string;
  used: number;
  limit: number;
  expires_at?: number;
};

export type PartnerLlmAccountQuotaWindowDetail = {
  unit?: string;
  used?: number;
  limit?: number;
  remaining?: number;
  base?: PartnerLlmAccountQuotaWindowCreditBucket;
  free_trial?: PartnerLlmAccountQuotaWindowCreditBucket;
  bonuses?: PartnerLlmAccountQuotaWindowCreditBucket[];
};

export type PartnerLlmAccountSubscriptionQuotaWindowStatusView = {
  windowId: string;
  windowCode: string;
  displayName: string;
  durationMinutes: number | null;
  upstreamWindowMinutes: number | null;
  usedPercent: string | number | null;
  remainingPercent: string | number | null;
  resetAt: string | null;
  status: QuotaWindowObservationStatus | null;
  thresholdExceeded: boolean | null;
  reservePercent: string | number | null;
  scopeType: QuotaWindowScopeType;
  scopeModelId: string | null;
  scopeModelName: string | null;
  scopeSurface: string | null;
  upstreamLimitGroup: string | null;
  quotaDetail?: PartnerLlmAccountQuotaWindowDetail | null;
  lastObservedAt: string | null;
  usage: PartnerLlmAccountUsageMetricView | null;
};

export type PartnerLlmAccountUsageMetricView = {
  requestCount: number;
  inputTokens: number;
  outputTokens: number;
  totalTokens: number;
  userChargeUsd: string | number;
  officialConsumptionUsd: string | number | null;
  partnerGrossRevenueUsd: string | number | null;
  partnerNetRevenueUsd: string | number | null;
};

export type ModelEffortLevel = EffortVariantLevel;

export type ModelEffortVariant = {
  baseModel: string;
  baseDisplayName: string;
  effort: ModelEffortLevel | string;
  isDefault: boolean;
};

export type PartnerLlmAccountModelCapabilityView = {
  model: string;
  displayName: string;
  status: ModelCapabilityStatus;
  errorCode: string | null;
  reason: string | null;
  lastVerifiedAt: string | null;
  updatedAt: string | null;
  openedUntil: string | null;
  effortVariant?: ModelEffortVariant | null;
};

export type PartnerLlmAccountCapabilityView = {
  models: PartnerLlmAccountModelCapabilityView[];
  endpoints: string[];
  features: Record<string, boolean>;
  source: string;
  observedAt: string;
  expiresAt: string;
};

export type PartnerLlmAccountRemoteView = {
  connectionMetrics: PartnerAccountConnectionMetrics | null;
  credentialRegistrationId: string;
  ownerUserId: string;
  partnerInstanceId: string;
  partnerClientOnline: boolean;
  llmProviderCode: string;
  llmProviderName?: string | null;
  channelId: string;
  channelCode: string;
  channelName?: string | null;
  channelTypeCode?: ChannelTypeCode | null;
  channelTypeDisplayName?: string | null;
  upstreamAccountId: string;
  partnerLlmAccountKey: string;
  partnerLlmAccountKeyType: PartnerAccountKeyType;
  credentialAuthMode: PartnerCredentialAuthMode;
  refreshOwner: PartnerCredentialRefreshOwner;
  estimatedOAuthRefreshAt: string | null;
  accountPurpose: AccountPurpose;
  orgId?: string | null;
  customChannelId?: string | null;
  moderationModel: string | null;
  accountTier: string | null;
  planName: string | null;
  accountTierObservedAt: string | null;
  subscriptionExpiresAtUnix: number | null;
  subscriptionActive: boolean | null;
  subscriptionWillRenew: boolean | null;
  subscriptionRenewalAtUnix: number | null;
  subscriptionObservedAt: string | null;
  accountDisplayName: string;
  credentialHint: string | null;
  accountEmail: string | null;
  proxyDisplayName: string | null;
  egressSource: AccountEgressSource | null;
  configuredEgressSource: AccountEgressSource | null;
  observedExitIp: string | null;
  observedExitCountry: string | null;
  observedExitRegion: string | null;
  observedExitTimezone: string | null;
  egressVerifiedAt: string | null;
  routingPolicyEnabled: boolean;
  routingMinimumOnlineSeconds: number;
  routingDisableAllowedAt: string | null;
  routingEffective: boolean;
  publicRouteEnabled: boolean;
  privateSpaceIds: string[];
  accountScoreRule: string;
  networkRoutes: NetworkRouteView[];
  circuit: PartnerLlmAccountCircuitView;
  serving: PartnerLlmAccountServingView;
  maintenance: PartnerLlmAccountMaintenanceView | null;
  lastCallAt: string | null;
  statusSnapshot: PartnerLlmAccountStatusSnapshotView;
  capability: PartnerLlmAccountCapabilityView | null;
  todayUsage: PartnerLlmAccountUsageMetricView;
  activeBindingId: string | null;
  workerName: string | null;
  boundWorkerRetired: boolean;
  workerDeploymentEnabled: boolean;
  runtimeConfigRevision: number;
  runtimeConfigRevisionId: string;
  pendingRuntimeConfigRevision: number | null;
  pendingRuntimeConfigRevisionId: string | null;
  tokenRevision: number;
  registrationStatus: string;
  bindingStatus: string | null;
  workerCredentialStatus: WorkerCredentialStatus;
  attestedWorkerGeneration: number | null;
  workerRuntimeStatus: WorkerRuntimeStatus | null;
  workerRuntimeGeneration: number | null;
  plaintextVisible: boolean;
  createdAt: string;
  updatedAt: string;
  deletion: PartnerLlmAccountDeletionView | null;
};

export type PartnerLlmAccountDeletionView = {
  clientCleanupStatus: ClientCleanupStatus;
  workerCleanupPending: boolean;
  attemptCount: number;
  operationId: string;
  currentFailureAttemptId: string | null;
  operationHistory: import("./api/operation-history").OperationHistory;
  workerCleanupOperations: import("./api/operation-history").OperationHistory[];
  updatedAt: string;
};

export type PartnerLlmAccountMaintenanceView = {
  probeStatus: AccountMaintenanceProbeStatus;
  errorCode: string | null;
  bizCode: number | null;
  httpCode: number | null;
  upstreamErrorCode: string | null;
  message: string | null;
  nextProbeAt: string;
  lastProbeAt: string | null;
  updatedAt: string;
};

export type PartnerPrivateSpaceView = {
  id: string;
  code: string;
  name: string;
  description: string | null;
  status: string;
};

export type PartnerLlmAccountLifecycleView = {
  lifecycleKey: string;
  displayName: string;
  llmProviderCode: string;
  channelId: string | null;
  channelCode: string | null;
  upstreamAccountId: string | null;
  remoteFactsCurrent: boolean;
  maintenanceOwner: MaintenanceOwner;
  intent: LifecycleRowIntent;
  credential: {
    state: CredentialState;
    kind: CredentialKind | null;
    runtimeConfigRevision: number | null;
    runtimeConfigRevisionId: string | null;
    tokenRevision: number | null;
  };
  registration: {
    state: RegistrationState;
    credentialRegistrationId: string | null;
    runtimeConfigRevision: number | null;
  };
  deployment: {
    state: DeploymentState;
    bindingId: string | null;
    attestedWorkerGeneration: number | null;
    reasons: PartnerLlmAccountServingReason[];
  };
  authorization: {
    state: AuthorizationState;
    observedAt: string | null;
    reasonCode: string | null;
    reasons: PartnerLlmAccountServingReason[];
  };
  quota: {
    state: QuotaState;
    observedAt: string | null;
    reasons: PartnerLlmAccountServingReason[];
  };
  rateLimit: {
    state: RateLimitState;
    observedAt: string | null;
    reasons: PartnerLlmAccountServingReason[];
  };
  concurrency: {
    state: ConcurrencyState;
    observedAt: string | null;
    reasons: PartnerLlmAccountServingReason[];
  };
  workerRuntime: {
    state: WorkerRuntimeState;
    generation: number | null;
    reasons: PartnerLlmAccountServingReason[];
  };
  availability: {
    state: AvailabilityState;
    effective: boolean;
    evaluatedAt: string | null;
  };
  summary: {
    phase: LifecycleSummaryPhase;
    code: string;
    message: string | null;
    recovery: AccountRecovery;
    userActionRequired: boolean;
  };
  actions: {
    upload: boolean;
    unload: boolean;
    replaceCredential: boolean;
    edit: boolean;
    updateRouting: boolean;
    configurePrivateSpaces: boolean;
    configureEgress: boolean;
    testConnection: boolean;
    recheck: boolean;
    refreshUsage: boolean;
    refreshToken: boolean;
    viewModelCapabilities: boolean;
    viewErrors: boolean;
    delete: boolean;
  };
  local: OAuthAccountView | null;
  remote: PartnerLlmAccountRemoteView | null;
  accountCommand: AccountCommandView | null;
};

export type PartnerLlmAccountBatchItemResult = {
  accountId: string;
  success: boolean;
  errorCode: string | null;
  reason: string | null;
};

export type PartnerLlmAccountBatchResult = {
  total: number;
  succeeded: number;
  failed: number;
  items: PartnerLlmAccountBatchItemResult[];
};

export type PartnerLlmAccountBatchUpdateRequest = {
  items: PartnerLlmAccountBatchTarget[];
  routingEnabled?: boolean;
  publicRouteEnabled?: boolean;
  updatePrivateSpaces?: boolean;
  privateSpaceIds?: string[];
  updateEgress?: boolean;
  egressSource?: AccountEgressSource;
  proxyId?: string | null;
};

export type PartnerLlmAccountBatchTarget = {
  lifecycleKey: string;
  accountKey?: string;
  credentialRegistrationId?: string;
};

export type PartnerLlmAccountBatchDeleteItem = {
  lifecycleKey: string;
  accountKey?: string;
  credentialRegistrationId?: string;
};

export type PartnerLlmAccountConnectionTestModel = {
  model: string;
  displayName: string;
  effortVariant?: ModelEffortVariant | null;
};

export type PartnerLlmAccountConnectionTestOptions = {
  providerCode: string;
  models: PartnerLlmAccountConnectionTestModel[];
  modes: AccountConnectionTestMode[];
  defaultModel: string;
  defaultMode: AccountConnectionTestMode;
};

export type PartnerLlmAccountConnectionTestResult = {
  successful: boolean;
  status: AccountConnectionTestStatus;
  model: string;
  apiMode: AccountConnectionTestMode;
  latencyMillis: number;
  firstContentLatencyMillis: number;
  pingLatencyMillis: number | null;
  errorCode: string | null;
  bizCode: number | null;
  httpCode: number | null;
  message: string | null;
  responseExcerpt: string | null;
  upstreamStatusCode: number | null;
  upstreamErrorCode: string | null;
  upstreamBody: string | null;
};

export type PartnerLlmAccountErrorOperation = AccountErrorOperationType;

export type PartnerLlmAccountErrorEvent = {
  scopeType: PartnerLlmAccountProblem["scopeType"];
  scopeKey: string | null;
  id: string;
  accountId: string;
  ownerUserId: string;
  accountDisplayName: string | null;
  accountEmail: string | null;
  operationType: PartnerLlmAccountErrorOperation;
  requestId: string | null;
  routeAttemptId: string | null;
  attemptNo: number | null;
  model: string | null;
  problemKind: AccountProblemKind;
  impact: AccountProblemImpact;
  recovery: AccountProblemRecovery;
  errorCode: string;
  bizCode: number | null;
  httpCode: number | null;
  upstreamErrorCode: string | null;
  upstreamStatusCode: number | null;
  failureReason: string | null;
  upstreamBody: string | null;
  egressSource: string | null;
  partnerInstanceId: string | null;
  workerName: string | null;
  runtimeConfigRevision: number | null;
  downstreamCommitted: boolean;
  recovered: boolean;
  recoveredAt: string | null;
  occurredAt: string;
  firstOccurredAt: string;
  occurrenceCount: number;
};

export type PartnerLlmAccountErrorEventPage = {
  items: PartnerLlmAccountErrorEvent[];
  total: number;
  pageNo: number;
  pageSize: number;
};

export type PartnerLlmAccountErrorEventQuery = {
  pageNo?: number;
  pageSize?: number;
  accountId?: string;
  operationType?: PartnerLlmAccountErrorOperation;
  errorCode?: string;
  recovered?: boolean;
};

export type AccountRoutingResult = Pick<PartnerLlmAccountRemoteView,
  "routingPolicyEnabled" | "publicRouteEnabled" | "routingMinimumOnlineSeconds" | "routingDisableAllowedAt" | "routingEffective">;

export type AccountCommandView = {
  commandId: string;
  routingResult: AccountRoutingResult | null;
  targetWorkerName?: string | null;
  commandType: AccountCommandType;
  accountKey: string | null;
  credentialRegistrationId: string | null;
  runtimeConfigRevision: number | null;
  runtimeConfigRevisionId: string | null;
  tokenRevision: number | null;
  phase: AccountCommandPhase;
  recovery: AccountRecovery;
  attemptCount: number;
  nextAttemptAt: number | null;
  operationHistory: import("./api/operation-history").OperationHistory;
  createdAt: number;
  updatedAt: number;
};

export type CompletedAccountRoutingCommand = AccountCommandView & { routingResult: AccountRoutingResult };
export type PartnerLlmAccountLifecycleSnapshot = {
  projectionVersion: string;
  excludedKeys: string[];
  rows: PartnerLlmAccountLifecycleView[];
};

export type PartnerLlmAccountLifecycleUpdate = {
  projectionVersion: string;
  registrationDeleted?: boolean;
  credentialRegistrationId: string | null;
  localAccountId: string | null;
  row: PartnerLlmAccountLifecycleView | null;
};

export type PartnerLlmAccountEventView = {
  lifecycleUpdate?: PartnerLlmAccountLifecycleUpdate;
  eventId: string;
  eventType: PartnerAccountEventType | (string & {});
  requestId: string | null;
  accountId: string;
  llmProviderId: string;
  partnerLlmAccountKey: string;
  accountTier: string | null;
  accountEmail: string | null;
  status: PartnerAccountEventStatus | (string & {});
  errorCode: string | null;
  failureReason: string | null;
  observedAt: string;
};

export function getPartnerWebStatus() {
  return apiGet<PartnerWebStatus>("/status");
}

export async function recheckPartnerInstanceAccess() {
  await apiPost<null>("/instance-access/recheck", {});
}

export type ClientNetworkHealth = {
  egress: { ip: string; countryCode: string; region: string; timezone: string; verifiedAtUnixMillis: number } | null;
  egressError: string | null;
  targets: PartnerProxyQualityItem[];
  targetsError: string | null;
  controlStreamStatus?: PartnerInstanceAccess;
  controlStreamError?: string | null;
  checkedAtUnixMillis: number;
};
export function getClientNetworkHealth(force = false) {
  return force ? apiPost<ClientNetworkHealth | null>("/network-health", {}) : apiGet<ClientNetworkHealth | null>("/network-health");
}

export function checkPartnerSession() {
  return apiGet<PartnerSessionView>("/session");
}

export function loginPartnerSession(partnerApiKey: string) {
  return apiPost<PartnerSessionView>("/session", { partnerApiKey });
}

export function logoutPartnerSession() {
  return apiDelete<{ loggedOut: boolean }>("/session");
}

export function clearLocalPartnerData() {
  return apiDelete<{ cleared: boolean }>("/local-data");
}

export function clientUpdateStatus() {
  return apiGet<ClientUpdateSnapshot>("/update");
}

export function checkClientUpdate() {
  return apiPost<ClientUpdateSnapshot>("/update/check", {});
}

export function checkClientRoutingPolicy() {
  return apiPost<boolean>("/update/routing-policy", {}, 65_000);
}

export function saveClientUpdatePreferences(autoUpdateEnabled: boolean) {
  return apiPost<ClientUpdateSnapshot>("/update/preferences", { autoUpdateEnabled });
}

export function installClientUpdate() {
  return apiPost<ClientUpdateSnapshot>("/update/install", {});
}

export function partnerProxies() {
  return apiGet<PartnerProxyView[]>("/proxies");
}

export function partnerProxyPage(query: PartnerProxyListQuery) {
  const params = new URLSearchParams({ page: String(query.page), pageSize: String(query.pageSize), sortBy: query.sortBy, sortOrder: query.sortOrder });
  if (query.search) params.set("search", query.search);
  if (query.protocol) params.set("protocol", query.protocol);
  if (query.status) params.set("status", query.status);
  return apiGet<PartnerProxyPage>(`/proxies/page?${params.toString()}`);
}

export function batchImportPartnerProxies(lines: string[], autoProbe: boolean) {
  return apiPost<PartnerProxyBatchImportResult>("/proxies/batch/import", { lines, autoProbe });
}

export function batchUpdatePartnerProxies(request: PartnerProxyBatchUpdateRequest) {
  return apiPost<PartnerProxyBatchUpdateResult>("/proxies/batch/update", request);
}

export function batchProbePartnerProxies(proxyIds: string[], quality: boolean) {
  return apiPost<PartnerProxyBatchProbeResult>("/proxies/batch/probe", { proxyIds, quality });
}

export function savePartnerProxy(request: SavePartnerProxyRequest) {
  return apiPost<PartnerProxyView>("/proxies", request);
}

export function exportPartnerProxyData() {
  return apiGet<PartnerProxyDataFile>("/proxies/data/export");
}

export function importPartnerProxyData(data: PartnerProxyDataFile) {
  return apiPost<PartnerProxyImportResult>("/proxies/data/import", data);
}

export function partnerProxyUrls(proxyId: string) {
  return apiGet<PartnerProxyUrlView>(`/proxies/${encodeURIComponent(proxyId)}/urls`);
}

export function deletePartnerProxy(proxyId: string) {
  return apiDelete<void>(`/proxies/${encodeURIComponent(proxyId)}`);
}

export function setPartnerProxyEnabled(proxyId: string, enabled: boolean) {
  return apiPost<PartnerProxyView>(`/proxies/${encodeURIComponent(proxyId)}/status`, { enabled });
}

export function probePartnerProxy(proxyId: string) {
  return apiPost<PartnerProxyProbeResult>(`/proxies/${encodeURIComponent(proxyId)}/probe`, {});
}

export function checkPartnerProxyQuality(proxyId: string) {
  return apiPost<PartnerProxyQualityReport>(`/proxies/${encodeURIComponent(proxyId)}/quality`, {});
}

export function partnerProxyAccounts(proxyId: string) {
  return apiGet<PartnerProxyAccountView[]>(`/proxies/${encodeURIComponent(proxyId)}/accounts`);
}

export type PartnerAccountConnectionMetrics = {
  upstreamConnectMillis: number | null;
  proxyConnectMillis: number | null;
  partnerTunnelRttMillis: number | null;
  connectMeasuredAtUnixMillis: number | null;
  partnerConnectionId: string | null;
  partnerGeneration: number | null;
  proxyId: string | null;
  targetHost: string | null;
  targetPort: number | null;
};

export function configurePartnerAccountEgress(accountKey: string, egressSource: AccountEgressSource, proxyId: string | null) {
  return apiPost<unknown>(`/partner-llm-accounts/${encodeURIComponent(accountKey)}/egress`, { egressSource, proxyId });
}

export function generateOpenAICodexAuthUrl(redirectUri?: string) {
  return apiPost<LlmProviderOAuthAuthUrl>("/oauth/openai/generate-auth-url", {
    redirectUri
  });
}

export function exchangeOpenAICodexCode(request: LlmProviderOAuthExchangeCodeRequest) {
  return apiPost<OAuthAccountView>("/oauth/openai/exchange-code", request);
}

export function importOpenAICodexCredential(request: OpenAiCodexCredentialImportRequest) {
  return apiPost<OAuthAccountView>("/oauth/openai/import-credential", request);
}

export function generateClaudeCodeAuthUrl() {
  return apiPost<LlmProviderOAuthAuthUrl>("/oauth/claude/generate-auth-url", {});
}

export function generateClaudeSetupTokenAuthUrl() {
  return apiPost<LlmProviderOAuthAuthUrl>("/oauth/claude/generate-setup-token-url", {});
}

export function exchangeClaudeCode(request: LlmProviderOAuthExchangeCodeRequest) {
  return apiPost<OAuthAccountView>("/oauth/claude/exchange-code", request);
}

export type ClaudeCredentialImportRequest = AccountEgress & {
  format: typeof CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN;
  content: string;
  label?: string;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  moderation?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export function importClaudeCredential(request: ClaudeCredentialImportRequest) {
  return apiPost<OAuthAccountView>("/oauth/claude/import-credential", request);
}

export type AntigravityOAuthSessionView = {
  status:
    | typeof OAUTH_LOGIN_SESSION_STATUS.PENDING
    | typeof OAUTH_LOGIN_SESSION_STATUS.CALLBACK_RECEIVED
    | typeof OAUTH_LOGIN_SESSION_STATUS.FAILED;
  code: string | null;
  state: string | null;
  email: string | null;
  error: string | null;
};

export function generateAntigravityAuthUrl(redirectUri?: string) {
  return apiPost<LlmProviderOAuthAuthUrl>("/oauth/antigravity/generate-auth-url", {
    redirectUri
  });
}

export function getAntigravityOAuthSession(sessionId: string) {
  return apiGet<AntigravityOAuthSessionView>(`/oauth/antigravity/sessions/${encodeURIComponent(sessionId)}`);
}

export function exchangeAntigravityCode(request: LlmProviderOAuthExchangeCodeRequest) {
  return apiPost<OAuthAccountView>("/oauth/antigravity/exchange-code", request);
}

export type AntigravityCredentialImportRequest = AccountEgress & {
  format: typeof CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN;
  content: string;
  label?: string;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  moderation?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export function importAntigravityCredential(request: AntigravityCredentialImportRequest) {
  return apiPost<OAuthAccountView>("/oauth/antigravity/import-credential", request);
}

export type KiroDeviceAuthStartView = {
  sessionId: string;
  userCode: string;
  verificationUri: string;
  verificationUriComplete: string | null;
  region: string;
  startUrl: string;
  intervalSeconds: number;
  expiresAtUnix: number;
};

export type KiroDeviceAuthPollRequest = AccountEgress & {
  sessionId: string;
  label?: string;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  moderation?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export type KiroDeviceAuthPollView = {
  status:
    | typeof OAUTH_LOGIN_SESSION_STATUS.PENDING
    | typeof OAUTH_LOGIN_SESSION_STATUS.COMPLETED;
  account: OAuthAccountView | null;
};

export type KiroCredentialImportRequest = AccountEgress & {
  format:
    | typeof CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN
    | typeof CREDENTIAL_IMPORT_FORMAT.AUTH_JSON;
  content: string;
  region?: string;
  startUrl?: string;
  clientId?: string;
  clientSecret?: string;
  authMethod?: KiroAuthMethod;
  label?: string;
  replacesAccountKey?: string;
  replacesRegistrationId?: string;
  initialPublicRouteEnabled?: boolean;
  moderation?: boolean;
  confirmedAllowedUpstreamDomains?: string[];
};

export function startKiroDeviceAuth(request: AccountEgress & { region?: string; startUrl?: string }) {
  return apiPost<KiroDeviceAuthStartView>("/oauth/kiro/start-device-auth", request);
}

export function pollKiroDeviceAuth(request: KiroDeviceAuthPollRequest) {
  return apiPost<KiroDeviceAuthPollView>("/oauth/kiro/poll-device-auth", request);
}

export function importKiroCredential(request: KiroCredentialImportRequest) {
  return apiPost<OAuthAccountView>("/oauth/kiro/import-credential", request);
}

export async function partnerLlmAccountLifecycle(): Promise<PartnerLlmAccountLifecycleSnapshot> {
  const response = await requestEnvelope<PartnerLlmAccountLifecycleView[]>("/partner-llm-account-lifecycle", { method: "GET" }) as
    ApiSuccessResponse<PartnerLlmAccountLifecycleView[]> & Pick<PartnerLlmAccountLifecycleSnapshot, "projectionVersion" | "excludedKeys">;
  return { rows: response.data, projectionVersion: response.projectionVersion, excludedKeys: response.excludedKeys };
}

export function partnerLlmAccountLifecycleRow(credentialRegistrationId: string, accountPurpose?: string) {
  const query = accountPurpose ? `?accountPurpose=${encodeURIComponent(accountPurpose)}` : "";
  return apiGet<PartnerLlmAccountLifecycleUpdate>(`/partner-llm-account-lifecycle/${encodeURIComponent(credentialRegistrationId)}${query}`);
}

export function providerChannelTree() {
  return apiGet<LlmProviderChannelTreeView[]>("/llm-provider-channels/tree");
}

export function partnerPrivateSpaces() {
  return apiGet<PartnerPrivateSpaceView[]>("/partner-private-spaces");
}

export function partnerLlmAccountEvents() {
  return apiGet<PartnerLlmAccountEventView[]>("/partner-llm-account-events");
}

export async function updateRemotePartnerLlmAccountRouting(
  credentialRegistrationId: string,
  update: { routingEnabled?: boolean; publicRouteEnabled?: boolean }
): Promise<CompletedAccountRoutingCommand> {
  const command = await apiPost<AccountCommandView>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/routing`, update
  );
  const completed = await waitForAccountConfiguration(command.commandId);
  if (!completed.routingResult) throw browserError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED);
  return { ...completed, routingResult: completed.routingResult };
}

const ACCOUNT_CONFIGURATION_WAIT_TIMEOUT_MS = 60_000;

function waitForAccountConfiguration(commandId: string): Promise<AccountCommandView> {
  return new Promise<AccountCommandView>((resolve, reject) => {
    const source = new EventSource("/api/account-command-events/stream");
    let finished = false;
    let reads = Promise.resolve();
    const cleanup = () => {
      window.clearTimeout(timeout);
      source.removeEventListener("open", read);
      source.removeEventListener(PARTNER_SSE_EVENT.ACCOUNT_COMMAND_CHANGED, read);
      source.removeEventListener("error", onError);
      source.close();
    };
    const succeed = (command: AccountCommandView) => {
      if (finished) return;
      finished = true;
      cleanup();
      resolve(command);
    };
    const fail = (error: unknown) => {
      if (finished) return;
      finished = true;
      cleanup();
      reject(error);
    };
    const timeout = window.setTimeout(
      () => fail(browserError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_TIMEOUT)),
      ACCOUNT_CONFIGURATION_WAIT_TIMEOUT_MS
    );
    const read = () => {
      reads = reads.then(async () => {
        if (finished) return;
        const command = await apiGet<AccountCommandView>(`/account-commands/${encodeURIComponent(commandId)}`);
        if (finished) return;
        if (command.phase === ACCOUNT_COMMAND_PHASE.SUCCEEDED) {
          succeed(command);
        } else if (
          command.phase === ACCOUNT_COMMAND_PHASE.WAITING
          || command.phase === ACCOUNT_COMMAND_PHASE.TERMINAL
          || command.phase === ACCOUNT_COMMAND_PHASE.SUPERSEDED
          || command.phase === ACCOUNT_COMMAND_PHASE.CANCELLED
        ) {
          const history = command.operationHistory;
          const failure = history.attempts.find(attempt => attempt.attemptId === history.currentFailureAttemptId)?.failure;
          fail(failure ? new PartnerWebApiError(failure, failure.identity.httpCode)
            : browserError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED));
        }
      }).catch(fail);
    };
    const onError = () => {
      if (finished) return;
      if (source.readyState === EventSource.CLOSED) {
        fail(browserError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED));
      }
    };
    source.addEventListener("open", read);
    source.addEventListener(PARTNER_SSE_EVENT.ACCOUNT_COMMAND_CHANGED, read);
    source.addEventListener("error", onError);
  });
}

export function batchUpdatePartnerLlmAccounts(request: PartnerLlmAccountBatchUpdateRequest) {
  return apiPost<PartnerLlmAccountBatchResult>("/partner-llm-accounts/batch/update", request);
}

export function batchRecheckPartnerLlmAccounts(credentialRegistrationIds: string[]) {
  return apiPost<PartnerLlmAccountBatchResult>("/partner-llm-accounts/batch/recheck", {
    credentialRegistrationIds
  });
}

export function batchProvisionPartnerLlmAccounts(accountKeys: string[], targetWorkerName: string | null = null) {
  return apiPost<PartnerLlmAccountBatchResult>("/partner-llm-accounts/batch/provision", {
    accountKeys, targetWorkerName
  });
}

export function batchDeletePartnerLlmAccounts(items: PartnerLlmAccountBatchDeleteItem[]) {
  return apiPost<PartnerLlmAccountBatchResult>("/partner-llm-accounts/batch/delete", { items });
}

export function updateRemotePartnerLlmAccountSettings(
  credentialRegistrationId: string,
  accountDisplayName: string,
  routingEnabled: boolean,
  publicRouteEnabled: boolean,
  accountPurpose: typeof ACCOUNT_PURPOSE.STANDARD | typeof ACCOUNT_PURPOSE.MODERATION | null,
  targetWorkerName: string | null
) {
  return apiPost<PartnerLlmAccountLifecycleView[]>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/settings`,
    {
      accountDisplayName,
      routingEnabled,
      publicRouteEnabled,
      accountPurpose,
      targetWorkerName
    }
  );
}

export function updateRemotePartnerLlmAccountPrivateSpaces(
  credentialRegistrationId: string,
  privateSpaceIds: string[]
) {
  return apiPost<PartnerLlmAccountLifecycleView[]>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/private-spaces`,
    { privateSpaceIds }
  );
}

export function recheckRemotePartnerLlmAccount(credentialRegistrationId: string, requestId: string) {
  return apiPost<PartnerLlmAccountLifecycleView[]>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/recheck?requestId=${encodeURIComponent(requestId)}`,
    {}
  );
}

export function partnerLlmAccountConnectionTestOptions(credentialRegistrationId: string) {
  return apiGet<PartnerLlmAccountConnectionTestOptions>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/connection-test/options`
  );
}

export function testPartnerLlmAccountConnection(
  credentialRegistrationId: string,
  model: string,
  apiMode: string
) {
  return apiPost<PartnerLlmAccountConnectionTestResult>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/connection-test`,
    { model, apiMode }
  );
}

export type PartnerLlmAccountConnectionTestStreamStageEvent = {
  stage: ConnectionTestStreamStage | (string & {});
  elapsedMillis?: number;
  pingLatencyMillis?: number;
};

export type PartnerLlmAccountConnectionTestStreamDeltaEvent = {
  text: string;
  elapsedMillis?: number;
};

export type PartnerLlmAccountConnectionTestStreamHandlers = {
  onStage?: (event: PartnerLlmAccountConnectionTestStreamStageEvent) => void;
  onDelta?: (event: PartnerLlmAccountConnectionTestStreamDeltaEvent) => void;
  onResult?: (result: PartnerLlmAccountConnectionTestResult) => void;
  signal?: AbortSignal;
};

export async function streamPartnerLlmAccountConnectionTest(
  credentialRegistrationId: string,
  model: string,
  apiMode: string,
  handlers: PartnerLlmAccountConnectionTestStreamHandlers = {}
): Promise<PartnerLlmAccountConnectionTestResult> {
  const path = `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/connection-test/stream`;
  let response: Response;
  try {
    response = await fetch(`/api${path}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Accept: "text/event-stream",
      },
      body: JSON.stringify({ model, apiMode }),
      signal: handlers.signal,
    });
  } catch (cause) {
    if (cause instanceof DOMException && cause.name === "AbortError") throw cause;
    throw localWebApiError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED, 503, "transport", cause);
  }
  if (!response.ok) {
    const payload = await readApiResponse<PartnerLlmAccountConnectionTestResult>(response);
    if (!payload.success) {
      throw new PartnerWebApiError(payload.failure, response.status, payload.remoteError);
    }
    return payload.data;
  }
  const contentType = response.headers.get("content-type")?.toLowerCase() ?? "";
  if (!contentType.includes("text/event-stream") || !response.body) {
    const payload = await readApiResponse<PartnerLlmAccountConnectionTestResult>(response);
    if (!payload.success) {
      throw new PartnerWebApiError(payload.failure, response.status, payload.remoteError);
    }
    handlers.onResult?.(payload.data);
    return payload.data;
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let finalResult: PartnerLlmAccountConnectionTestResult | null = null;
  let streamError: PartnerWebApiError | null = null;

  const dispatchBlock = (block: string) => {
    let eventName: string = CONNECTION_TEST_SSE_EVENT.MESSAGE;
    const dataLines: string[] = [];
    for (const rawLine of block.split(/\r?\n/)) {
      if (!rawLine || rawLine.startsWith(":")) continue;
      if (rawLine.startsWith("event:")) {
        eventName = rawLine.slice(6).trim() || CONNECTION_TEST_SSE_EVENT.MESSAGE;
      } else if (rawLine.startsWith("data:")) {
        dataLines.push(rawLine.slice(5).trimStart());
      }
    }
    if (!dataLines.length) return;
    const rawData = dataLines.join("\n");
    let parsed: unknown;
    try {
      parsed = JSON.parse(rawData);
    } catch {
      return;
    }
    if (eventName === CONNECTION_TEST_SSE_EVENT.STAGE) {
      const obj = asPlainObject(parsed);
      if (obj && typeof obj.stage === "string") {
        handlers.onStage?.({
          stage: obj.stage,
          elapsedMillis: typeof obj.elapsedMillis === "number" ? obj.elapsedMillis : undefined,
          pingLatencyMillis: typeof obj.pingLatencyMillis === "number" ? obj.pingLatencyMillis : undefined,
        });
      }
    } else if (eventName === CONNECTION_TEST_SSE_EVENT.DELTA) {
      const obj = asPlainObject(parsed);
      if (obj && typeof obj.text === "string" && obj.text.length > 0) {
        handlers.onDelta?.({
          text: obj.text,
          elapsedMillis: typeof obj.elapsedMillis === "number" ? obj.elapsedMillis : undefined,
        });
      }
    } else if (eventName === CONNECTION_TEST_SSE_EVENT.RESULT) {
      finalResult = parsed as PartnerLlmAccountConnectionTestResult;
      handlers.onResult?.(finalResult);
    } else if (eventName === CONNECTION_TEST_SSE_EVENT.ERROR) {
      const obj = asPlainObject(parsed);
      const httpCode = typeof obj?.httpCode === "number" ? obj.httpCode : 500;
      const failure = coerceFailureRecord(null, obj, httpCode, "Connection test failed");
      const remoteError = coerceRemoteErrorIdentity(obj, httpCode);
      streamError = new PartnerWebApiError(failure, httpCode, remoteError);
    }
  };

  try {
    while (true) {
      const { value, done } = await reader.read();
      if (value) {
        buffer += decoder.decode(value, { stream: true });
        let splitIdx: number;
        while ((splitIdx = buffer.search(/\r?\n\r?\n/)) !== -1) {
          const match = buffer.slice(splitIdx).match(/^\r?\n\r?\n/);
          const sepLen = match ? match[0].length : 2;
          const block = buffer.slice(0, splitIdx);
          buffer = buffer.slice(splitIdx + sepLen);
          dispatchBlock(block);
        }
      }
      if (done) {
        buffer += decoder.decode();
        if (buffer.trim()) dispatchBlock(buffer);
        break;
      }
    }
  } finally {
    reader.releaseLock();
  }

  if (streamError) throw streamError;
  if (finalResult) return finalResult;
  throw localWebApiError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED, 502, "transport");
}

export type AccountBenefits = {
  provider: string;
  fetchedAtUnix: number;
  remainingResets: number | null;
  availableResets: number | null;
  canReset: boolean;
  resetCards: Array<{ label: string; remaining: number; expiresAt: string | null; available: boolean }>;
  cooldownUntil: string | null;
  credits: { hasCredits: boolean; unlimited: boolean; balance: string | null } | null;
  queryIncomplete: boolean;
};

export type AccountResetResult = {
  operationId: string;
  outcome: AccountBenefitsResetOutcome | (string & {});
  benefits: AccountBenefits | null;
  quotaRefreshed: boolean;
  replayed: boolean;
};

export function queryAccountBenefits(accountId: string) {
  return apiGet<AccountBenefits>(`/partner-llm-accounts/${encodeURIComponent(accountId)}/benefits`);
}

export function queryAccountResetResult(accountId: string, operationId: string) {
  return apiGet<{ result: AccountResetResult | null }>(`/partner-llm-accounts/${encodeURIComponent(accountId)}/benefits/resets/${encodeURIComponent(operationId)}`)
    .then(lookup => lookup.result);
}

export function resetAccountBenefits(accountId: string, operationId: string) {
  return apiPost<AccountResetResult>(`/partner-llm-accounts/${encodeURIComponent(accountId)}/benefits/reset`, { operationId });
}

export function refreshRemotePartnerLlmAccountUsage(credentialRegistrationId: string) {
  return apiPost<PartnerLlmAccountLifecycleView[]>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/usage/refresh`,
    {}
  );
}

export type CredentialProvisionEvidence = {
  upstreamStatusCode: number | null;
  upstreamErrorCode: string | null;
  upstreamBody: string | null;
};

export function credentialProvisionEvidence(provisionId: string) {
  return apiGet<CredentialProvisionEvidence>(`/partner-credentials/provisions/${encodeURIComponent(provisionId)}/evidence`);
}

export function partnerLlmAccountErrors(
  credentialRegistrationId: string,
  query: PartnerLlmAccountErrorEventQuery = {}
) {
  const search = new URLSearchParams();
  search.set("pageNo", String(query.pageNo ?? 1));
  search.set("pageSize", String(query.pageSize ?? 20));
  if (query.operationType) search.set("operationType", query.operationType);
  if (query.errorCode) search.set("errorCode", query.errorCode);
  if (query.recovered !== undefined) search.set("recovered", String(query.recovered));
  return apiGet<PartnerLlmAccountErrorEventPage>(
    `/partner-llm-accounts/${encodeURIComponent(credentialRegistrationId)}/errors?${search.toString()}`
  );
}

export function partnerLlmAccountErrorHistory(
  query: PartnerLlmAccountErrorEventQuery = {}
) {
  if (query.accountId) return partnerLlmAccountErrors(query.accountId, query);
  const search = new URLSearchParams();
  search.set("pageNo", String(query.pageNo ?? 1));
  search.set("pageSize", String(query.pageSize ?? 20));
  if (query.accountId) search.set("accountId", query.accountId);
  if (query.operationType) search.set("operationType", query.operationType);
  if (query.errorCode) search.set("errorCode", query.errorCode);
  if (query.recovered !== undefined) search.set("recovered", String(query.recovered));
  return apiGet<PartnerLlmAccountErrorEventPage>(
    `/partner-llm-account-errors?${search.toString()}`
  );
}

export function savePartnerLlmAccount(request: PartnerCredentialRequest) {
  return apiPost<OAuthAccountView>("/partner-llm-accounts", request);
}

export function deletePartnerLlmAccount(accountKey: string) {
  return apiDelete<OAuthAccountView[]>(`/partner-llm-accounts/${encodeURIComponent(accountKey)}`);
}

export function unloadWorkerCredential(registrationId: string) {
  return apiPost<void>(
    `/partner-llm-account-registrations/${encodeURIComponent(registrationId)}/unload`, {}
  );
}

export function deleteRemotePartnerLlmAccount(registrationId: string) {
  return apiDelete<PartnerLlmAccountLifecycleView[]>(
    `/partner-llm-account-registrations/${encodeURIComponent(registrationId)}`
  );
}

export type UploadWorker = { workerName: string; available: boolean };
export function getUploadAvailability() { return apiGet<boolean>("/upload-availability"); }
export function getUploadWorkers() { return apiGet<UploadWorker[]>("/upload-workers"); }

export function refreshPartnerLlmAccountToken(accountKey: string) {
  return apiPost<{credentialRegistrationId: string | null; command: AccountCommandView | null}>(
    `/partner-llm-accounts/${encodeURIComponent(accountKey)}/token/refresh`, {}
  );
}

export function provisionSavedPartnerLlmAccount(accountKey: string, targetWorkerName: string | null = null) {
  return apiPost<AccountCommandView>(
    `/partner-llm-accounts/${encodeURIComponent(accountKey)}/provision`,
    { targetWorkerName }
  );
}

export function teeTrustStatus() {
  return apiGet<TeeTrustStatus>("/tee/trust");
}

export function teeTrustReleaseHistory(query: TrustReleaseHistoryQuery = {}) {
  const search = new URLSearchParams();
  search.set("kind", query.kind ?? TRUST_RELEASE_HISTORY_KIND.ALL);
  if (query.status) search.set("status", query.status);
  search.set("pageNo", String(query.pageNo ?? 1));
  search.set("pageSize", String(query.pageSize ?? 20));
  return apiGet<TrustReleaseHistoryPage>(`/tee/trust/history?${search.toString()}`);
}

export function saveTeeTrustPolicy(policy: TeeTrustPolicyUpdateRequest) {
  return apiPost<TeeTrustStatus>("/tee/trust/policy", policy);
}

function apiGet<T>(path: string) {
  return request<T>(path, { method: "GET" });
}

export type LocalLoginRenewalView = { status: LocalLoginRenewalStatus; attemptedAt: number | null; nextAttemptAt: number | null; errorBizCode: number | null };
export type LocalLoginView = {
  provider: LocalLoginProvider;
  sourceId: string | null;
  identity: string | null;
  label?: string | null;
  email: string | null;
  expiresAt: number | null;
  status: LocalLoginStatus | (string & {});
  renewal: LocalLoginRenewalView;
  binding: { provider: LocalLoginProvider; sourceId: string; identity: string; accountKey: string; enabled: boolean; status: LocalLoginBindingStatus | (string & {}); lastCheckedAt: number; uploadPending: boolean; pendingStops: Array<{ accountKey: string; credentialRegistrationId: string; runtimeConfigRevision: number; tokenRevision: number }>; email?: string | null } | null;
};

export function desktopLoginCapability(): string | undefined {
  return (window as Window & { __PRIMEROUTER_DESKTOP_CAPABILITY__?: string }).__PRIMEROUTER_DESKTOP_CAPABILITY__;
}
export function discoverLocalLogins() { return request<LocalLoginView[]>("/local-logins", { method: "GET" }); }
export function inspectLocalLogin(provider: LocalLoginProvider) { return apiPost<LocalLoginView>("/local-logins/inspect", { provider }, 120_000); }
export function connectLocalLogin(
  view: LocalLoginView,
  egress: AccountEgress,
  confirmedAllowedUpstreamDomains?: string[]
) {
  return apiPost<void>(
    "/local-logins",
    {
      ...egress,
      provider: view.provider,
      sourceId: view.sourceId,
      identity: view.identity,
      ...(confirmedAllowedUpstreamDomains?.length ? { confirmedAllowedUpstreamDomains } : {})
    },
    120_000
  );
}
export function disconnectLocalLogin(provider: LocalLoginProvider) { return apiPost<void>("/local-logins/disconnect", { provider }); }
export function renewLocalLogin(provider: LocalLoginProvider) { return apiPost<LocalLoginRenewalView>("/local-logins/renew", { provider }, 180_000); }

function apiPost<T>(path: string, body: unknown, timeoutMs = 30_000) {
  return request<T>(path, {
    method: "POST",
    headers: {
      "content-type": "application/json"
    },
    body: JSON.stringify(body)
  }, timeoutMs);
}

function apiDelete<T>(path: string) {
  return request<T>(path, { method: "DELETE" });
}

async function request<T>(path: string, init: RequestInit, timeoutMs = 30_000): Promise<T> {
  return (await requestEnvelope<T>(path, init, timeoutMs)).data;
}

async function requestEnvelope<T>(path: string, init: RequestInit, timeoutMs = 30_000): Promise<ApiSuccessResponse<T>> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), timeoutMs);
  let response: Response;
  try {
    response = await fetch(`/api${path}`, {
      ...init,
      signal: init.signal ?? controller.signal,
      headers: {
        accept: "application/json",
        ...(path.startsWith("/local-logins") && desktopLoginCapability() ? { "x-primerouter-desktop": desktopLoginCapability()! } : {}),
        ...init.headers,
      },
    });
  } catch (cause) {
    const timeoutError = cause instanceof DOMException && cause.name === "AbortError";
    throw localWebApiError(
      timeoutError ? PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_TIMEOUT : PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED,
      timeoutError ? 504 : 503,
      "transport",
      cause
    );
  } finally { clearTimeout(timeout); }
  const payload = await readApiResponse<T>(response);
  if (!payload.success) throw new PartnerWebApiError(payload.failure, response.status, payload.remoteError);
  return payload;
}

async function readApiResponse<T>(response: Response): Promise<ApiResponse<T>> {
  const rawText = await response.text().catch(() => "");
  const trimmed = rawText.trim();
  if (!trimmed) {
    if (response.ok) {
      return { bizCode: 200, success: true, message: "success", data: undefined as T };
    }
    return { success: false, failure: coerceFailureRecord(null, null, response.status, response.statusText) };
  }
  let value: unknown;
  try {
    value = JSON.parse(trimmed);
  } catch {
    return { success: false, failure: coerceFailureRecord(null, null, response.status, compactRawErrorText(response, trimmed)) };
  }
  const obj = asPlainObject(value);
  if (obj) {
    if (obj.success === true) {
      return {
        bizCode: typeof obj.bizCode === "number" ? obj.bizCode : 200,
        success: true,
        message: typeof obj.message === "string" ? obj.message : "success",
        data: obj.data as T,
      };
    }
    if (obj.success === false || !response.ok) {
      return {
        success: false,
        failure: coerceFailureRecord(obj.failure, obj, response.status, response.statusText),
        remoteError: coerceRemoteErrorIdentity(obj.remoteError, response.status),
      };
    }
  }
  if (response.ok) {
    return { bizCode: 200, success: true, message: "success", data: value as T };
  }
  return { success: false, failure: coerceFailureRecord(null, null, response.status, compactRawErrorText(response, trimmed)) };
}

function asPlainObject(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function compactRawErrorText(response: Response, trimmed: string): string {
  if (/^<!doctype\b|^<html\b/i.test(trimmed)) {
    return response.statusText ? `HTTP ${response.status} ${response.statusText}` : `HTTP ${response.status}`;
  }
  return trimmed.length > 240 ? `${trimmed.slice(0, 240)}...` : trimmed;
}

function coerceRemoteErrorIdentity(value: unknown, fallbackHttpCode?: number): RemoteErrorIdentity | undefined {
  const obj = asPlainObject(value);
  if (!obj) return undefined;
  const bizCode = typeof obj.bizCode === "number" && Number.isFinite(obj.bizCode) ? obj.bizCode : 0;
  const errorCode = typeof obj.errorCode === "string" ? obj.errorCode.trim() : "";
  const message = typeof obj.message === "string" ? obj.message.trim() : "";
  if (!bizCode && !errorCode && !message) return undefined;
  const httpCode = typeof obj.httpCode === "number" && Number.isInteger(obj.httpCode) && obj.httpCode >= 100 && obj.httpCode <= 599
    ? obj.httpCode
    : (fallbackHttpCode || 502);
  const protocolCode = typeof obj.protocolCode === "string" && obj.protocolCode.trim() ? obj.protocolCode.trim() : undefined;
  return {
    bizCode,
    errorCode,
    httpCode,
    message: message || errorCode || `HTTP ${httpCode}`,
    ...(protocolCode ? { protocolCode } : {}),
  };
}

function coerceFailureRecord(
  rawFailure: unknown,
  envelope: Record<string, unknown> | null,
  httpStatus: number,
  statusText: string
): FailureRecord {
  const failureObj = asPlainObject(rawFailure);
  const identity = coerceRemoteErrorIdentity(failureObj?.identity, httpStatus)
    ?? coerceRemoteErrorIdentity(envelope, httpStatus)
    ?? {
      bizCode: 0,
      errorCode: "",
      httpCode: httpStatus || 502,
      message: (typeof envelope?.error === "string" && envelope.error.trim())
        || (typeof envelope?.message === "string" && envelope.message.trim())
        || statusText
        || `HTTP ${httpStatus || 502}`,
    };
  const params = asPlainObject(failureObj?.params) as ErrorParameters | null;
  const contexts = Array.isArray(failureObj?.contexts) ? failureObj.contexts as FailureRecord["contexts"] : undefined;
  const causes = Array.isArray(failureObj?.causes)
    ? failureObj.causes.map((cause) => coerceFailureRecord(cause, null, httpStatus, statusText))
    : undefined;
  return {
    identity,
    ...(params ? { params } : {}),
    ...(contexts ? { contexts } : {}),
    ...(causes?.length ? { causes } : {}),
  };
}

function localWebApiError(errorCode: PartnerWebErrorCode, httpCode: number, phase: string, cause?: unknown) {
  const status = webErrorStatus(errorCode);
  return new PartnerWebApiError({
    identity: { bizCode: status.bizCode, errorCode: status.errorCode, httpCode, message: status.message },
    contexts: [{ operation: "http.request", phase }],
  }, httpCode, undefined, { cause });
}
export function getClientContent():Promise<ClientContentDocument>{return request("/client-content",{method:"GET"});}
export function getClientNotices(locale:string):Promise<ClientNotice[]>{return request("/client-content/announcements?locale="+encodeURIComponent(locale),{method:"GET"});}

export type ClientContentDocument={schemaVersion:number;links:Array<{id:string;labels:Record<string,string>;url:string;enabled:boolean;products:string[]}>;announcements:Array<{id:string}>};
export type ClientNotice={id:string;title:string;content:string;updatedAt:string;startsAt?:string|null;endsAt?:string|null};

export type NetworkRouteView = {
  routeKey: string;
  partnerInstanceId: string;
  subjectType: NetworkRouteSubjectType;
  target: string;
  transport: NetworkRouteTransport;
  state: NetworkRouteCircuitState;
  healthEpoch: number;
  score: number | null;
  effectiveSamples: number;
  affectedRequests: number;
  independentFailures: number;
  cooldownUntilMillis: number;
  trialAvailable: boolean;
  connectLatencyMillis: number | null;
  lastFailure: FailureRecord | null;
  policyRevision: number;
};

export type OrgCustomChannelView = {
  id: string;
  orgId: string;
  code: string;
  name: string;
  llmProviderId?: string | null;
  llmProviderCode: string;
  executionConfig?: Record<string, unknown> | null;
  allowInsecureHttp: boolean;
  autoDiscoverModels: boolean;
  status: string;
  allowedUpstreamDomains?: string[];
};

export type PartnerByokAccountProvisionRequest = {
  orgId?: string;
  llmProviderCode?: string;
  channelId?: string;
  channelCode?: string;
  customChannelId?: string;
  accountDisplayName: string;
  apiKey: string;
  egressSource: AccountEgressSource;
  proxyId?: string;
  targetWorkerName?: string;
};

export function listOrgCustomChannels(orgId?: string) {
  const query = orgId?.trim() ? `?orgId=${encodeURIComponent(orgId.trim())}` : "";
  return request<OrgCustomChannelView[]>(`/org/custom-channels${query}`, { method: "GET" });
}

export function listPartnerByokAccounts(params?: { orgId?: string; keyword?: string; customChannelId?: string }) {
  const search = new URLSearchParams();
  if (params?.orgId?.trim()) search.set("orgId", params.orgId.trim());
  if (params?.keyword?.trim()) search.set("keyword", params.keyword.trim());
  if (params?.customChannelId?.trim()) search.set("customChannelId", params.customChannelId.trim());
  const suffix = search.toString() ? `?${search.toString()}` : "";
  return request<PartnerLlmAccountRemoteView[]>(`/partner-byok-accounts${suffix}`, { method: "GET" });
}

export function provisionPartnerByokAccount(body: PartnerByokAccountProvisionRequest) {
  return apiPost<Record<string, unknown>>("/partner-byok-accounts/provision", body, 120_000);
}

export function testPartnerByokAccountConnection(accountId: string, model?: string) {
  return apiPost<PartnerLlmAccountConnectionTestResult>(
    `/partner-byok-accounts/${encodeURIComponent(accountId)}/connection-test`,
    model ? { model } : {},
    120_000
  );
}

export function refreshPartnerByokAccountModels(accountId: string) {
  return apiPost<Record<string, unknown>>(
    `/partner-byok-accounts/${encodeURIComponent(accountId)}/refresh-models`,
    {},
    120_000
  );
}

export function setPartnerByokAccountEnabled(accountId: string, enabled: boolean) {
  return apiPost<Record<string, unknown>>(
    `/partner-byok-accounts/${encodeURIComponent(accountId)}/${enabled ? "enable" : "disable"}`,
    {}
  );
}

export function deletePartnerByokAccount(accountId: string) {
  return apiDelete<{ deleted: boolean }>(`/partner-byok-accounts/${encodeURIComponent(accountId)}`);
}
