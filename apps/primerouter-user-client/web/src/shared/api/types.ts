import type { RemoteErrorIdentity } from "../../i18n/generated/resolve-error";
import {
  SERVICE_TIER,
  TRUST_RELEASE_STATUS,
  type BillingTransactionStatus,
  type ChannelTypeCode,
  type ChargeLineItemType,
  type ChargeUnit,
  type ClientLocalKeyRouteSource,
  type ClientPrivateSpacePriceAcceptanceMode,
  type ClientProduct,
  type ClientRequestSource,
  type ClientRequestStatus,
  type ClientUpdatePhase,
  type DistributionKind,
  type EffortVariantLevel,
  type ModelType,
  type ModerationExecutionMode,
  type ModerationFeeStatus,
  type ModerationUserRuleField,
  type ModerationUserRuleOperator,
  type ModerationVerificationStatus,
  type PrivateSpaceRouteStatus,
  type ReasoningEffortAdjustment,
  type RelayRequestStatus,
  type RelayRequestType,
  type RequestModerationStatus,
  type ReviewDecisionSource,
  type ReviewRuleLogic,
  type RouteScopeType,
  type RouteSelectionMode,
  type ServiceTier,
  type SessionReadiness,
  type TeeTrustMode,
  type TeeTrustProfileState,
  type ThinkingMode,
  type TrustReleaseHistoryKind,
  type TrustReleaseStatus,
  type UpstreamTransportFailureReason,
  type UpstreamTransportFamily,
  type UpstreamTransportKind,
  type UpstreamTransportPolicy,
  type UsageRecordSource,
  type UsageRouteSourceType,
  type UsageSyncPhase,
  type UserClientInstanceKind,
} from "../constants/domain";

export type {
  BillingTransactionStatus,
  ChannelTypeCode,
  ChargeLineItemType,
  ChargeUnit,
  ClientLocalKeyRouteSource,
  ClientPrivateSpacePriceAcceptanceMode,
  ClientProduct,
  ClientRequestSource,
  ClientRequestStatus,
  ClientUpdatePhase,
  DistributionKind,
  EffortVariantLevel,
  ModelType,
  ModerationExecutionMode,
  ModerationFeeStatus,
  ModerationUserRuleField,
  ModerationUserRuleOperator,
  ModerationVerificationStatus,
  PrivateSpaceRouteStatus,
  ReasoningEffortAdjustment,
  RelayRequestStatus,
  RelayRequestType,
  RequestModerationStatus,
  ReviewDecisionSource,
  ReviewRuleLogic,
  RouteScopeType,
  RouteSelectionMode,
  ServiceTier,
  SessionReadiness,
  TeeTrustMode,
  TeeTrustProfileState,
  ThinkingMode,
  TrustReleaseHistoryKind,
  TrustReleaseStatus,
  UpstreamTransportFailureReason,
  UpstreamTransportFamily,
  UpstreamTransportKind,
  UpstreamTransportPolicy,
  UsageRecordSource,
  UsageRouteSourceType,
  UsageSyncPhase,
  UserClientInstanceKind,
};

export type LocalKeyRouteScope = {
  scopeType: RouteScopeType;
  providerCode?: string | null;
  channelCode?: string | null;
  planCode?: string | null;
  privateSpaceId?: string | null;
  privateSpaceCode?: string | null;
  orgByokPoolId?: string | null;
  allModelsAllowed: boolean;
  models: string[];
};

export type ClientWorkspaceModel = {
  model: string;
  displayName: string;
  authorName: string | null;
  maxInputTokens: number | null;
  supportedReasoningEfforts: string[];
  supportsImageInput: boolean;
  speedModes: string[];
  imageSizes: string[];
  modelType?: ModelType | null;
  effortVariant: ModelEffortVariant | null;
};

export type ClientEnterpriseMemberBudget = {
  memberBudgetPeriod: string;
  memberBudgetUsd?: number | string | null;
  memberSpentUsd: number | string;
  memberRemainingUsd?: number | string | null;
  memberRequestLimit?: number | null;
  memberRequestCount: number;
  memberRemainingRequests?: number | null;
};

export type ClientEnterpriseCatalogSummary = {
  apiKeyExpiresAtMs: number | null;
  allowedSpeeds: Record<string, string[]>;
  managedByOrg: boolean;
  orgId?: string | null;
  orgName?: string | null;
  workspaceId?: string | null;
  workspaceName?: string | null;
  orgGatewayBaseUrl?: string | null;
  requireCentralGateway: boolean;
  allowPlatformFallback: boolean;
  modelFallbacks: Record<string, string[]>;
  memberBudget?: ClientEnterpriseMemberBudget | null;
  models: ClientWorkspaceModel[];
};

export type ClientConnectionStatus = {
  clientInstance: UserClientInstance;
  status: SessionReadiness;
  service: string;
  apiKeyPresent: boolean;
  apiKeyPreview: string | null;
  bindAddr: string;
  portalBaseUrl: string;
  portalLinks: ClientPortalLink[];
  networkConfigLocked: boolean;
  desktopMode: boolean;
};

export type ClientSession = {
  valid: boolean;
  userId: string;
  apiKeyId: string;
  username: string | null;
  apiKeyName: string | null;
  apiKeyPreview: string;
};

export type StoredClientUser = {
  scope: {
    managedByOrg: boolean;
    orgId: string | null;
    orgName: string | null;
    workspaceName: string | null;
  } | null;
  userId: string;
  apiKeyId: string;
  username: string | null;
  apiKeyName: string | null;
  apiKeyPreview: string;
};

export type ClientPortalLink = {
  label: string;
  url: string;
};

export type ClientPolicySyncStatus = {
  syncing: boolean;
  failed: boolean;
  lastAttemptAt: number | null;
  lastSuccessAt: number | null;
};

export type ModelSpeedModes = {
  openai: typeof SERVICE_TIER.STANDARD | typeof SERVICE_TIER.FAST | typeof SERVICE_TIER.ULTRAFAST | null;
  anthropic: typeof SERVICE_TIER.STANDARD | typeof SERVICE_TIER.FAST | null;
};

export type ServiceTierMultiplierSummary = {
  serviceTier: string;
  multiplier: number | string;
};

export type PriceSummary = {
  webSearch?: string | number | null;
  credit?: string | number | null;
  contextTiers?: (Pick<PriceSummary, "input" | "output" | "cacheRead" | "cacheCreation" | "cacheCreation1h" | "cacheCreation30m" | "cacheCreation12h"> & { minTokensExclusive: number; maxTokensInclusive?: number | null })[];
  serviceTierMultipliers?: ServiceTierMultiplierSummary[];
  billingMode?: string;
  currency?: string | null;
  input?: number | string;
  output?: number | string;
  cacheCreation?: number | string | null;
  cacheCreation30m?: string | number | null;
  cacheCreation12h?: string | number | null;
  cacheWriteIncludedInInput?: boolean;
  cacheCreation1h?: number | string | null;
  cacheRead?: number | string | null;
  intervalCount?: number;
  primary?: string;
  secondary?: string | null;
  badges?: string[];
};

export type ModelEffortLevel = EffortVariantLevel;

export type ModelEffortVariant = {
  baseModel: string;
  baseDisplayName: string;
  effort: ModelEffortLevel | (string & {});
  isDefault: boolean;
};

export type ClientLocalKeyModelOption = {
  maxInputTokens: number | null;
  model: string;
  displayName: string;
  priceSummary: PriceSummary;
  priceRatio?: number | string | null;
  priceRatioOverridden: boolean;
  priceSource: string;
  effortVariant?: ModelEffortVariant | null;
};

export type ClientLocalKeyImageSpecOption = {
  inputTextUnitPriceUsd: string | number | null;
  inputImageUnitPriceUsd: string | number | null;
  cacheReadTextUnitPriceUsd: string | number | null;
  cacheReadImageUnitPriceUsd: string | number | null;
  imageModelSpecId: string;
  modelId: string;
  model: string;
  displayName: string;
  size: string;

  unitPriceUsd?: number | string | null;
  sortOrder: number;
};

export type ClientLocalKeyRouteOption = {
  information: ClientRouteInformation | null;
  id: string;
  sourceType: ClientLocalKeyRouteSource;
  providerCode: string;
  providerName: string;
  channelCode: string;
  channelName: string;
  planCode?: string | null;
  planName?: string | null;
  privateSpaceId?: string | null;
  privateSpaceCode?: string | null;
  privateSpaceName?: string | null;
  priceAcceptanceMode?: ClientPrivateSpacePriceAcceptanceMode | null;
  acceptedMaxSellRatio?: number | string | null;
  maximumPriceRatio?: number | string | null;
  allowedUpstreamDomains?: string[];
  models: ClientLocalKeyModelOption[];
  scope: LocalKeyRouteScope;
};

export type ClientLocalKeyRouteOptions = {
  imageSpecs: ClientLocalKeyImageSpecOption[];
  routes: ClientLocalKeyRouteOption[];
  privateSpaces: ClientPrivateSpaceIdentity[];
  enterprise?: ClientEnterpriseCatalogSummary | null;
};

export type ClientRouteInformation = {
  providerCode: string;
  channelId: string;
  channelCode: string;
  planId: string | null;
  privateSpaceId: string | null;
  moderation: { defaultDecision: ClientReviewDecision; reviewTargets?: ClientReviewTarget[] };
  models: { model: string; minimumRatio: string | number | null; medianRatio?: string | number | null }[];
  images: { imageModelSpecId: string; minimumUnitPriceUsd: string | number | null }[];
  observedAt: number;
};
export type ClientReviewTarget = {
  priority: number;
  providerCode: string;
  providerName: string;
  channelCode: string;
  channelName: string;
  model: string;
};
export type ClientReviewDecision = {
  source: ReviewDecisionSource;
  matchedRuleOrder: number | null;
  plan: ClientReviewPlan;
  violationLookbackDays: number | null;
  rules: ClientReviewRule[];
  defaultPlan: ClientReviewPlan | null;
};
export type ClientReviewPlan = { mode: ModerationExecutionMode; sampleRateBasisPoints: number; billingMultiplier?: string | number };
export type ClientReviewRule = {
  order: number;
  logic: ReviewRuleLogic;
  matched: boolean;
  selected: boolean;
  plan: ClientReviewPlan;
  conditions: {
    field: ModerationUserRuleField | (string & {});
    operator: ModerationUserRuleOperator | (string & {});
    value: string | number;
    actual: string | number | null;
    category: string;
    matched: boolean;
  }[];
};

export type ClientPrivateSpaceIdentity = {
  privateSpaceId: string;
  spaceCode: string;
  spaceName: string;
  memberStatus: string;
  spaceStatus: string;
  accessConfigured: boolean;
  routeStatus: PrivateSpaceRouteStatus;
  reasons: string[];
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

export type UpstreamDomainPolicy = {
  confirmedDomains?: string[];
  confirmedDomainsByProvider?: Record<string, string[]>;
  confirmedOrgIds?: string[];
};

export type TeeTrustRegistryStatus = {
  available: boolean;
  verified: boolean;
  version?: string | null;
  releaseSequence?: number | null;
  bundleSha256?: string | null;
  signingKeyId?: string | null;
  publishedAt?: string | null;
  profileCount: number;
  error?: string | null;
};

export type TeeTrustProfile = {
  id: string;
  teeProfile: string;
  teeProfileLabel: string;
  evidenceFormat: string;
  evidenceFormatLabel: string;
  attestedWorkerVersion: string;
  gitCommit?: string | null;
  claimsHash: string;
  claimCount: number;
  claims: Array<{ name: string; value: string }>;
  state: TeeTrustProfileState;
};

export type ClientCpaRuntimeStatus = {
  available: boolean;
  activeVersion?: string | null;
  activeGitCommit?: string | null;
  activeBinarySha256?: string | null;
  activatedAtUnixMillis?: number | null;
  observedVersion?: string | null;
  observedGitCommit?: string | null;
  observedBinarySha256?: string | null;
  previousObservedBinarySha256?: string | null;
  hotSwapDetected: boolean;
  lastObservedAtUnix?: number | null;
  state?: TeeTrustProfileState | null;
};

export type ClientTeeReleaseHistoryItem = {
  releaseId: string;
  releaseVersion: string;
  releaseSequence: number;
  gitCommit?: string | null;
  bundleSha256: string;
  registrySha256: string;
  status: TrustReleaseStatus;
  issuedAtUnixMillis: number;
  publishedAtUnixMillis: number;
};

export type ClientCpaReleaseHistoryItem = {
  releaseId: string;
  version: string;
  gitCommit: string;
  binarySha256: string;
  status: TrustReleaseStatus;
  activatedAtUnixMillis?: number | null;
  createdAtUnixMillis: number;
  state?: TeeTrustProfileState | null;
};

export type TeeTrustStatus = {
  service: string;
  policy: TeeTrustPolicy;
  cpaPolicy: CpaTrustPolicy;
  upstreamDomainPolicy?: UpstreamDomainPolicy;
  registry: TeeTrustRegistryStatus;
  profiles: TeeTrustProfile[];
  cpaRuntime: ClientCpaRuntimeStatus;
  teeReleases: ClientTeeReleaseHistoryItem[];
  cpaReleases: ClientCpaReleaseHistoryItem[];
  publicKeyCount: number;
  attestationMaxAgeSeconds: number;
  errors: string[];
};

export type TeeTrustPolicyUpdate = {
  policy?: TeeTrustPolicy;
  cpaPolicy?: CpaTrustPolicy;
  upstreamDomainPolicy?: UpstreamDomainPolicy;
};

export type TrustReleaseHistoryStatusFilter = "" | typeof TRUST_RELEASE_STATUS.ACTIVE | typeof TRUST_RELEASE_STATUS.RETIRED;

export type TrustReleaseHistoryQuery = {
  kind: TrustReleaseHistoryKind;
  status?: TrustReleaseHistoryStatusFilter;
  pageNo: number;
  pageSize: number;
};

export type TrustReleaseHistoryItem = {
  kind: TrustReleaseHistoryKind;
  releaseId: string;
  version: string;
  releaseSequence?: number | null;
  gitCommit?: string | null;
  digest: string;
  registrySha256?: string | null;
  status: TrustReleaseStatus;
  timestampUnixMillis: number;
  issuedAtUnixMillis?: number | null;
  publishedAtUnixMillis?: number | null;
};

export type TrustReleaseHistoryPage = {
  items: TrustReleaseHistoryItem[];
  total: number;
  pageNo: number;
  pageSize: number;
  totalPages: number;
};

export type ClientRequestRecord = {
  requestId: string;
  startedAtMs: number;
  completedAtMs?: number | null;
  durationMs?: number | null;
  method: string;
  path: string;
  protocol: string;
  provider: string;
  model?: string | null;
  status: ClientRequestStatus;
  httpStatus?: number | null;
  publicHttpStatus?: number | null;
  publicMessage?: string | null;
  errorCode?: string | null;
  bizCode?: number | null;
  message?: string | null;
  diagnostic?: string | null;
  remoteError?: RemoteErrorIdentity | null;
};

export type DiagnosticQuery = { pageNo: number; pageSize: number; keyword?: string; status?: ClientRequestStatus; endpoint?: string; startedFrom?: number; startedTo?: number };
export type DiagnosticPage = { items: ClientRequestRecord[]; pageNo: number; pageSize: number; total: number; totalPages: number; summary: { total: number; succeeded: number; failed: number; canceled: number; inProgress: number } };
export type DiagnosticOptions = { endpoints: string[] };

export type UserClientInstance = { id: string; name: string; os: string; version: string; kind: UserClientInstanceKind | (string & {}) };
export type UsageQuery = { pageNo: number; pageSize: number; keyword?: string; status?: RelayRequestStatus | (string & {}); llmProviderId?: string; apiKeyId?: string; channelId?: string; model?: string; serviceTier?: string; requestType?: RelayRequestType | (string & {}); routeSourceType?: UsageRouteSourceType | (string & {}); privateSpaceId?: string; createdFrom?: number; createdTo?: number };
export type UsageSyncStatus = {phase: UsageSyncPhase; initialComplete: boolean; syncedAtMs: number | null; recordCount: number; processed: number; errorCode: string | null; bizCode: number | null; message: string | null};
export type UsagePage = { items: UsageRecord[]; pagination: { pageNo: number; pageSize: number; total: number; totalPages: number }; sync: UsageSyncStatus };
export type UsageRecord = {
  recordSource?: UsageRecordSource; platformStatus?: RelayRequestStatus | (string & {}) | null; localObservation?: ClientRequestRecord; signedExecution?: unknown;
  hasUsageReceipt?: boolean;
  requestId: string; apiKeyId?: string | null; apiKeyName?: string | null; userClient?: UserClientInstance | null;
  llmProvider?: { id: string; code: string; name: string };
  model: { id: string; model: string; displayName: string; effortVariant?: ModelEffortVariant | null };
  channel?: { id: string; code: string; name: string; type: { code: ChannelTypeCode | (string & {}); name: string } } | null;
  plan?: { id: string; name: string } | null;
  routeSource: { type: UsageRouteSourceType | (string & {}); privateSpaceId?: string | null; privateSpaceName?: string | null; privateSpaceCode?: string | null };
  status: RelayRequestStatus | (string & {}); requestType: RelayRequestType | (string & {}); clientRequestSource: ClientRequestSource | (string & {}); inboundEndpoint: string; upstreamEndpoint: string;
  clientRequestSourceVersion?: string | null;
  reasoningEffort: string; requestedReasoningEffort?: string | null; reasoningEffortAdjustment?: ReasoningEffortAdjustment | (string & {}) | null;
  thinking?: { mode?: ThinkingMode | (string & {}) | null; budgetTokens?: number | null } | null;
  requestedServiceTier?: string | null; routedServiceTier?: string | null;
  billedServiceTier?: string | null; actualServiceTier?: string | null; upstreamResponseModel?: string | null;
  upstreamTransport?: { family: UpstreamTransportFamily | (string & {}); policyMode: UpstreamTransportPolicy | (string & {}); attempted: UpstreamTransportKind | (string & {}); finalTransport: UpstreamTransportKind | (string & {}); httpVersion?: string | null; responseContentType?: string | null; websocketOutcome?: string | null; websocketFailureReason?: UpstreamTransportFailureReason | (string & {}) | null } | null;
  workerFingerprintPlatform?: string | null; clientOperatingSystem?: string | null; cwdExtractionStatus?: string | null;
  sellRatio?: string | number | null; amount?: string | number | null; totalChargedAmount?: string | number | null;
  transactionId?: string | null; transactionStatus?: BillingTransactionStatus | (string & {}) | null; walletTxId?: string | null;
  firstTokenLatencyMillis?: number | null; totalDurationMillis?: number | null;
  inputTokens?: number | null; outputTokens?: number | null; totalTokens?: number | null; cachedTokens?: number | null;
  cacheCreationTokens?: number | null; cacheCreation5mTokens?: number | null; cacheCreation1hTokens?: number | null; cacheReadTokens?: number | null; reasoningTokens?: number | null;
  inputTextTokens?: number | null; inputImageTokens?: number | null; outputTextTokens?: number | null; outputImageTokens?: number | null;
  cacheReadTextTokens?: number | null; cacheReadImageTokens?: number | null;
  imageCount?: number | null; imageGenerationInputTokens?: number | null; imageGenerationOutputTokens?: number | null; imageGenerationTotalTokens?: number | null;
  imageGenerationInputTextTokens?: number | null; imageGenerationInputImageTokens?: number | null; imageGenerationOutputTextTokens?: number | null; imageGenerationOutputImageTokens?: number | null;
  errorCode?: string | null; bizCode?: number | null; errorReason?: string | null; createdAt: string; updatedAt: string;
  chargeBreakdown?: UsageChargeBreakdown | null;
  moderation?: UsageModeration | null;
};
export type UsageModeration = {
  status: RequestModerationStatus | (string & {}); types: string[]; upstreamBlocked: boolean; violationStatus: string; promptRecorded: boolean;
  modelLatencyMillis?: number | null; inputTokens: number; outputTokens: number; totalTokens: number; usageIncomplete: boolean;
  feeAmount: number | string; chargedAmount: number | string; feeStatus: ModerationFeeStatus | (string & {}); feeWaiverReasons: string[];
  feeDetails?: Array<{ model: string; billingMultiplier: number | string; amount: number | string; chargeBreakdown: UsageRecord['chargeBreakdown']; reviewSource?: string; upstreamDomain?: string | null }>;
};
export type UsageChargeBreakdown = {
  officialReferenceComplete?: boolean;
  apiReferenceAmount?: string | number | null; cacheWriteIncludedInInput?: boolean;
  billingRule: string; billingRatio: number | string; originalTotalAmount: number | string; totalAmount: number | string;
  contextTokens?: number | null; contextThreshold?: number | null;
  contextMultipliers?: Record<string, string | number>;
  serviceTier?: string | null;
  serviceTierMultiplier?: string | number | null;
  lineItems: Array<{ type: ChargeLineItemType | (string & {}); quantity: number | string; originalUnitPrice: string | number; priceRatio?: string | number | null; unitPrice: string | number; originalAmount: string | number; amount: string | number; unit: ChargeUnit | (string & {}); model?: string | null; size?: string | null; quality?: string | null }>;
};
export type UsageReceiptUpstream = {
  url?: string;
  method?: string;
  sentModel?: string | null;
  sentServiceTier?: string | null;
  sentSpeed?: string | null;
  sentServiceTierObserved?: boolean | null;
  thinking?: { mode?: ThinkingMode | (string & {}) | null; budgetTokens?: number | null } | null;
  responseReceived?: boolean;
  status?: number | null;
  executionConfigSha256?: string | null;
  allowedDomains?: string[];
};

export type UsageReceipt = Partial<Pick<UsageRecord,
  "inputTokens" | "outputTokens" | "totalTokens" | "cachedTokens" | "cacheCreationTokens" | "cacheCreation5mTokens" | "cacheCreation1hTokens" | "cacheReadTokens" | "reasoningTokens" |
  "inputTextTokens" | "inputImageTokens" | "outputTextTokens" | "outputImageTokens" | "cacheReadTextTokens" | "cacheReadImageTokens" | "imageCount" |
  "imageGenerationInputTokens" | "imageGenerationOutputTokens" | "imageGenerationTotalTokens" | "imageGenerationInputTextTokens" | "imageGenerationInputImageTokens" | "imageGenerationOutputTextTokens" | "imageGenerationOutputImageTokens" | "clientOperatingSystem" | "upstreamResponseModel"
>> & {
  requestId: string; attestedWorkerId?: string; usageFormat: string; receivedAt: string;
  verifiedTier?: string | null; serviceTier?: string | null; pathMappingStatus?: string | null;
  rawUsageJson: unknown; usageJson: unknown; signedReceiptJson?: string | null;
  signedReceiptSha256: string; usageSigningPublicKeyB64: string; signatureB64: string;
};
export type UsageRouteAttempt = {
  routeAttemptId: string; attemptNo: number; endpointType: string; status: string;
  attestedWorkerId?: string | null; partnerLlmAccountKey?: string | null; runtimeConfigRevision?: number | null;
  errorCode?: string | null; bizCode?: number | null; errorReason?: string | null; startedTime: number; finishedTime?: number | null;
  upstreamStatusCode?: number | null; upstreamErrorCode?: string | null; upstreamBody?: string | null; diagnostic?: string | null; downstreamCommitted: boolean;
};
export type UsageLatency = {
  routeAttemptId: string; attemptNo: number; endpointType: string;
  relaySessionStartTime?: number | null; relayAttemptFinishedTime?: number | null;
  relayFirstContentAfterBodyEndMillis?: number | null; relayFirstContentLatencyMillis?: number | null;
  attestedWorkerAttemptTotalLatencyMillis?: number | null; attestedWorkerFirstEmitChunkLatencyMillis?: number | null;
  attestedWorkerUpstreamFirstChunkLatencyMillis?: number | null;
  [key: string]: unknown;
};
export type ModerationReceipt = {
  executionId: string;
  signedReceiptJson: string; payloadJson: string; signatureB64: string;
  localSignatureVerified?: boolean; localVerificationStatus?: ModerationVerificationStatus; receivedAt: number;
};
export type HistoricalTeeProof = { challengeRequestId: string; attestedWorkerVersion: string; attestationDocumentJson: string; registryJson: string };
export type UsageDetail = {
  platformDetailPending?: boolean; historicalTeeProofs: HistoricalTeeProof[]; localEvidence?: unknown; moderationReceipts: ModerationReceipt[]; request: UsageRecord; usageReceipt: UsageReceipt | null;
  routeAttempts: UsageRouteAttempt[]; latencies: UsageLatency[];
  plaintextVisible: boolean; routeSelectionMode?: RouteSelectionMode | (string & {}) | null; routeSelectionReason?: string | null };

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
  operationHistory: import("./operation-history").OperationHistory;
  checkedAt?: number | null;
  operationId?: string | null;
};

export type ClientContentDocument={schemaVersion:number;links:Array<{id:string;labels:Record<string,string>;url:string;enabled:boolean;products:string[]}>;announcements:Array<{id:string}>};
export type ClientNotice={id:string;title:string;content:string;updatedAt:string;startsAt?:string|null;endsAt?:string|null};
