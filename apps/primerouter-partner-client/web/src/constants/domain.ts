export const CLIENT_PRODUCT = {
  USER_CLIENT: "USER_CLIENT",
  PARTNER_CLIENT: "PARTNER_CLIENT",
} as const;
export type ClientProduct = (typeof CLIENT_PRODUCT)[keyof typeof CLIENT_PRODUCT];

export const ACCOUNT_PURPOSE = {
  STANDARD: "STANDARD",
  MODERATION: "MODERATION",
  BYOK: "BYOK",
} as const;
export type AccountPurpose = (typeof ACCOUNT_PURPOSE)[keyof typeof ACCOUNT_PURPOSE];

export const CHANNEL_TYPE_CODE = {
  API_KEY: "API_KEY",
  SUBSCRIPTION: "SUBSCRIPTION",
} as const;
export type ChannelTypeCode = (typeof CHANNEL_TYPE_CODE)[keyof typeof CHANNEL_TYPE_CODE];

export const PARTNER_ACCOUNT_KEY_TYPE = {
  API_KEY_SHA256: "API_KEY_SHA256",
  OAUTH_ACCOUNT_ID: "OAUTH_ACCOUNT_ID",
} as const;
export type PartnerAccountKeyType = (typeof PARTNER_ACCOUNT_KEY_TYPE)[keyof typeof PARTNER_ACCOUNT_KEY_TYPE];

export const CREDENTIAL_KIND = {
  API_KEY: "apiKey",
  OAUTH_TOKENS: "oauthTokens",
} as const;
export type CredentialKind = (typeof CREDENTIAL_KIND)[keyof typeof CREDENTIAL_KIND];

export const CREDENTIAL_AUTH_MODE = {
  API_KEY: "apiKey",
  CODEX: "codex",
  CODEX_PAT: "codexPat",
  CLAUDE_OAUTH: "claudeOAuth",
  CLAUDE_SETUP_TOKEN: "claudeSetupToken",
  ANTIGRAVITY_OAUTH: "antigravity_oauth",
  KIRO_CPA_OAUTH: "kiroCpaOAuth",
} as const;
export type PartnerCredentialAuthMode = (typeof CREDENTIAL_AUTH_MODE)[keyof typeof CREDENTIAL_AUTH_MODE];

export const OAUTH_REFRESHABLE_AUTH_MODES: readonly PartnerCredentialAuthMode[] = [
  CREDENTIAL_AUTH_MODE.CODEX,
  CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH,
  CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH,
  CREDENTIAL_AUTH_MODE.KIRO_CPA_OAUTH,
];

export const REFRESH_OWNER = {
  WORKER: "worker",
  OFFICIAL_CLIENT: "officialClient",
} as const;
export type PartnerCredentialRefreshOwner = (typeof REFRESH_OWNER)[keyof typeof REFRESH_OWNER];

export const ACCOUNT_EGRESS_SOURCE = {
  ATTESTED_WORKER: "ATTESTED_WORKER",
  PARTNER_CLIENT: "PARTNER_CLIENT",
  PROXY: "PROXY",
  PARTNER_PROXY: "PARTNER_PROXY",
} as const;
export type AccountEgressSource = (typeof ACCOUNT_EGRESS_SOURCE)[keyof typeof ACCOUNT_EGRESS_SOURCE];

export const LOCAL_ACCOUNT_INTENT = {
  LOCAL_ONLY: "LOCAL_ONLY",
  ACTIVE: "ACTIVE",
  DELETE_REQUESTED: "DELETE_REQUESTED",
} as const;
export type LocalAccountIntent = (typeof LOCAL_ACCOUNT_INTENT)[keyof typeof LOCAL_ACCOUNT_INTENT];

export const LIFECYCLE_ROW_INTENT = {
  LOCAL_ONLY: "LOCAL_ONLY",
  ACTIVE: "ACTIVE",
  DELETE_REQUESTED: "DELETE_REQUESTED",
  REMOTE_ONLY: "REMOTE_ONLY",
} as const;
export type LifecycleRowIntent = (typeof LIFECYCLE_ROW_INTENT)[keyof typeof LIFECYCLE_ROW_INTENT];

export const LIFECYCLE_SUMMARY_PHASE = {
  LOCAL_ONLY: "LOCAL_ONLY",
  DELETING: "DELETING",
  READY: "READY",
  PENDING: "PENDING",
  ACTION_REQUIRED: "ACTION_REQUIRED",
  BLOCKED: "BLOCKED",
} as const;
export type LifecycleSummaryPhase = (typeof LIFECYCLE_SUMMARY_PHASE)[keyof typeof LIFECYCLE_SUMMARY_PHASE];

export const AVAILABILITY_STATE = {
  UNREGISTERED: "UNREGISTERED",
  READY: "READY",
  PENDING: "PENDING",
  BLOCKED: "BLOCKED",
} as const;
export type AvailabilityState = (typeof AVAILABILITY_STATE)[keyof typeof AVAILABILITY_STATE];

export const SERVING_STATE = {
  READY: "READY",
  PENDING: "PENDING",
  BLOCKED: "BLOCKED",
} as const;
export type ServingState = (typeof SERVING_STATE)[keyof typeof SERVING_STATE];

export const SERVING_REASON_DIMENSION = {
  REGISTRATION: "REGISTRATION",
  ROUTING_POLICY: "ROUTING_POLICY",
  AUTHORIZATION: "AUTHORIZATION",
  PARTNER_RUNTIME: "PARTNER_RUNTIME",
  WORKER_RUNTIME: "WORKER_RUNTIME",
  WORKER_BINDING: "WORKER_BINDING",
  PROBE: "PROBE",
  EGRESS: "EGRESS",
  QUOTA: "QUOTA",
  RATE_LIMIT: "RATE_LIMIT",
  CONCURRENCY: "CONCURRENCY",
  CIRCUIT: "CIRCUIT",
  ROUTE_SCOPE: "ROUTE_SCOPE",
} as const;
export type ServingReasonDimension = (typeof SERVING_REASON_DIMENSION)[keyof typeof SERVING_REASON_DIMENSION];

export const SERVING_REASON_SOURCE = {
  ERROR_EVENT: "ERROR_EVENT",
  RUNTIME_FACT: "RUNTIME_FACT",
  INCONSISTENT_STATE: "INCONSISTENT_STATE",
} as const;
export type ServingReasonSource = (typeof SERVING_REASON_SOURCE)[keyof typeof SERVING_REASON_SOURCE];

export const SERVING_REASON_EFFECT = {
  BLOCK: "BLOCK",
  PENDING: "PENDING",
  WARNING: "WARNING",
} as const;
export type ServingReasonEffect = (typeof SERVING_REASON_EFFECT)[keyof typeof SERVING_REASON_EFFECT];

export const ACCOUNT_COMMAND_TYPE = {
  ENSURE_DEPLOYED: "ENSURE_DEPLOYED",
  DELETE_ACCOUNT: "DELETE_ACCOUNT",
  SYNC_CONFIGURATION: "SYNC_CONFIGURATION",
  TEE_ROLLOUT: "TEE_ROLLOUT",
} as const;
export type AccountCommandType = (typeof ACCOUNT_COMMAND_TYPE)[keyof typeof ACCOUNT_COMMAND_TYPE];

export const ACCOUNT_COMMAND_PHASE = {
  QUEUED: "queued",
  RUNNING: "running",
  WAITING: "waiting",
  SUCCEEDED: "succeeded",
  SUPERSEDED: "superseded",
  CANCELLED: "cancelled",
  TERMINAL: "terminal",
} as const;
export type AccountCommandPhase = (typeof ACCOUNT_COMMAND_PHASE)[keyof typeof ACCOUNT_COMMAND_PHASE];

export const ACCOUNT_RECOVERY = {
  NONE: "none",
  TIMER: "timer",
  WORKER_ONLINE: "workerOnline",
  RUNTIME_SESSION: "runtimeSession",
  RELAY_RECONCILIATION: "relayReconciliation",
  POLICY_CHANGE: "policyChange",
  PARTNER_AUTHENTICATION: "partnerAuthentication",
  REAUTHORIZE: "reauthorize",
  REPLACE_CREDENTIAL: "replaceCredential",
  CLIENT_UPDATE: "clientUpdate",
  OPERATOR_INTERVENTION: "operatorIntervention",
} as const;
export type AccountRecovery = (typeof ACCOUNT_RECOVERY)[keyof typeof ACCOUNT_RECOVERY];

export const MAINTENANCE_OWNER = {
  THIS_CLIENT: "THIS_CLIENT",
  OTHER_CLIENT: "OTHER_CLIENT",
} as const;
export type MaintenanceOwner = (typeof MAINTENANCE_OWNER)[keyof typeof MAINTENANCE_OWNER];

export const CREDENTIAL_STATE = {
  PRESENT: "PRESENT",
  ABSENT: "ABSENT",
  REAUTHORIZATION_REQUIRED: "REAUTHORIZATION_REQUIRED",
} as const;
export type CredentialState = (typeof CREDENTIAL_STATE)[keyof typeof CREDENTIAL_STATE];

export const REGISTRATION_STATE = {
  UNREGISTERED: "UNREGISTERED",
  ACTIVE: "ACTIVE",
  DELETE_PENDING: "DELETE_PENDING",
  DELETED: "DELETED",
} as const;
export type RegistrationState = (typeof REGISTRATION_STATE)[keyof typeof REGISTRATION_STATE];

export const DEPLOYMENT_STATE = {
  NOT_REQUESTED: "NOT_REQUESTED",
  LOADED: "LOADED",
  STALE: "STALE",
  PENDING: "PENDING",
  MISSING: "MISSING",
  SUPERSEDED: "SUPERSEDED",
  DELETE_PENDING: "DELETE_PENDING",
  REMOVED: "REMOVED",
} as const;
export type DeploymentState = (typeof DEPLOYMENT_STATE)[keyof typeof DEPLOYMENT_STATE];

export const WORKER_CREDENTIAL_STATUS = {
  LOADED: "LOADED",
  UNCONFIRMED: "UNCONFIRMED",
  MISSING: "MISSING",
  PENDING: "PENDING",
  SUPERSEDED: "SUPERSEDED",
  DELETE_PENDING: "DELETE_PENDING",
  REMOVED: "REMOVED",
} as const;
export type WorkerCredentialStatus = (typeof WORKER_CREDENTIAL_STATUS)[keyof typeof WORKER_CREDENTIAL_STATUS];

export const WORKER_RUNTIME_STATUS = {
  ONLINE: "ONLINE",
  OFFLINE: "OFFLINE",
  GENERATION_STALE: "GENERATION_STALE",
} as const;
export type WorkerRuntimeStatus = (typeof WORKER_RUNTIME_STATUS)[keyof typeof WORKER_RUNTIME_STATUS];

export const WORKER_RUNTIME_STATE = {
  UNOBSERVED: "UNOBSERVED",
  ONLINE: "ONLINE",
  OFFLINE: "OFFLINE",
  GENERATION_STALE: "GENERATION_STALE",
} as const;
export type WorkerRuntimeState = (typeof WORKER_RUNTIME_STATE)[keyof typeof WORKER_RUNTIME_STATE];

export const AUTHORIZATION_STATE = {
  PENDING_CHECK: "PENDING_CHECK",
  OK: "OK",
  REFRESHING: "REFRESHING",
  ACCESS_BLOCKED: "ACCESS_BLOCKED",
  AUTH_ERROR: "AUTH_ERROR",
} as const;
export type AuthorizationState = (typeof AUTHORIZATION_STATE)[keyof typeof AUTHORIZATION_STATE];

export const QUOTA_STATE = {
  PENDING_CHECK: "PENDING_CHECK",
  OK: "OK",
  EXHAUSTED: "EXHAUSTED",
  NOT_APPLICABLE: "NOT_APPLICABLE",
  UNAVAILABLE: "UNAVAILABLE",
} as const;
export type QuotaState = (typeof QUOTA_STATE)[keyof typeof QUOTA_STATE];

export const RATE_LIMIT_STATE = {
  PENDING_CHECK: "PENDING_CHECK",
  OK: "OK",
  RATE_LIMITED: "RATE_LIMITED",
  UNAVAILABLE: "UNAVAILABLE",
} as const;
export type RateLimitState = (typeof RATE_LIMIT_STATE)[keyof typeof RATE_LIMIT_STATE];

export const CONCURRENCY_STATE = {
  PENDING_CHECK: "PENDING_CHECK",
  OK: "OK",
  LIMITED: "LIMITED",
  UNAVAILABLE: "UNAVAILABLE",
} as const;
export type ConcurrencyState = (typeof CONCURRENCY_STATE)[keyof typeof CONCURRENCY_STATE];

export const PARTNER_ACCOUNT_CIRCUIT_STATE = {
  AVAILABLE: "AVAILABLE",
  OBSERVING: "OBSERVING",
  OPEN: "OPEN",
  DISABLED: "DISABLED",
  CLOSED: "CLOSED",
} as const;
export type PartnerAccountCircuitState = (typeof PARTNER_ACCOUNT_CIRCUIT_STATE)[keyof typeof PARTNER_ACCOUNT_CIRCUIT_STATE];

export const CLIENT_CLEANUP_STATUS = {
  PENDING: "PENDING",
  ACKED: "ACKED",
  REJECTED: "REJECTED",
} as const;
export type ClientCleanupStatus = (typeof CLIENT_CLEANUP_STATUS)[keyof typeof CLIENT_CLEANUP_STATUS];

export const ACCOUNT_MAINTENANCE_PROBE_STATUS = {
  READY: "READY",
  RUNNING: "RUNNING",
  FAILED: "FAILED",
} as const;
export type AccountMaintenanceProbeStatus = (typeof ACCOUNT_MAINTENANCE_PROBE_STATUS)[keyof typeof ACCOUNT_MAINTENANCE_PROBE_STATUS];

export const ACCOUNT_PROBLEM_SCOPE_TYPE = {
  ACCOUNT: "ACCOUNT",
  MODEL: "MODEL",
  MODEL_FAMILY: "MODEL_FAMILY",
  CAPABILITY: "CAPABILITY",
  MODEL_CAPABILITY: "MODEL_CAPABILITY",
} as const;
export type AccountProblemScopeType = (typeof ACCOUNT_PROBLEM_SCOPE_TYPE)[keyof typeof ACCOUNT_PROBLEM_SCOPE_TYPE];

export const ACCOUNT_PROBLEM_KIND = {
  AUTH: "AUTH",
  ACCESS: "ACCESS",
  IDENTITY_VERIFICATION: "IDENTITY_VERIFICATION",
  UNCLASSIFIED: "UNCLASSIFIED",
  AUTH_REFRESH: "AUTH_REFRESH",
  QUOTA: "QUOTA",
  RATE_LIMIT: "RATE_LIMIT",
  CONCURRENCY: "CONCURRENCY",
  ROUTE: "ROUTE",
  MODEL: "MODEL",
  OPERATION: "OPERATION",
} as const;
export type AccountProblemKind = (typeof ACCOUNT_PROBLEM_KIND)[keyof typeof ACCOUNT_PROBLEM_KIND];

export const ACCOUNT_PROBLEM_IMPACT = {
  CREDENTIAL: "CREDENTIAL",
  ACCOUNT_ACCESS: "ACCOUNT_ACCESS",
  ACCOUNT_CAPACITY: "ACCOUNT_CAPACITY",
  EGRESS_ROUTE: "EGRESS_ROUTE",
  MODEL: "MODEL",
  OPERATION: "OPERATION",
} as const;
export type AccountProblemImpact = (typeof ACCOUNT_PROBLEM_IMPACT)[keyof typeof ACCOUNT_PROBLEM_IMPACT];

export const ACCOUNT_PROBLEM_RECOVERY = {
  REAUTHORIZE: "REAUTHORIZE",
  REFRESH_TOKEN: "REFRESH_TOKEN",
  VERIFY_QUOTA: "VERIFY_QUOTA",
  VERIFY_RATE_LIMIT: "VERIFY_RATE_LIMIT",
  VERIFY_CONCURRENCY: "VERIFY_CONCURRENCY",
  VERIFY_ROUTE: "VERIFY_ROUTE",
  VERIFY_MODEL: "VERIFY_MODEL",
  VERIFY_OPERATION: "VERIFY_OPERATION",
} as const;
export type AccountProblemRecovery = (typeof ACCOUNT_PROBLEM_RECOVERY)[keyof typeof ACCOUNT_PROBLEM_RECOVERY];

export const QUOTA_WINDOW_SCOPE_TYPE = {
  ACCOUNT: "ACCOUNT",
  MODEL: "MODEL",
  SURFACE: "SURFACE",
  MODEL_SURFACE: "MODEL_SURFACE",
  MODEL_GROUP: "MODEL_GROUP",
} as const;
export type QuotaWindowScopeType = (typeof QUOTA_WINDOW_SCOPE_TYPE)[keyof typeof QUOTA_WINDOW_SCOPE_TYPE];

export const QUOTA_WINDOW_OBSERVATION_STATUS = {
  OK: "OK",
  NEAR_LIMIT: "NEAR_LIMIT",
  EXHAUSTED: "EXHAUSTED",
  UNKNOWN: "UNKNOWN",
} as const;
export type QuotaWindowObservationStatus = (typeof QUOTA_WINDOW_OBSERVATION_STATUS)[keyof typeof QUOTA_WINDOW_OBSERVATION_STATUS];

export const MODEL_CAPABILITY_STATUS = {
  DISCOVERED: "DISCOVERED",
  VERIFIED_AVAILABLE: "VERIFIED_AVAILABLE",
  RESTRICTED: "RESTRICTED",
  UNAVAILABLE: "UNAVAILABLE",
} as const;
export type ModelCapabilityStatus = (typeof MODEL_CAPABILITY_STATUS)[keyof typeof MODEL_CAPABILITY_STATUS];

export const ACCOUNT_CONNECTION_TEST_MODE = {
  RESPONSES: "responses",
  MESSAGES: "messages",
  CHAT_COMPLETIONS: "chat_completions",
  COMPACT: "compact",
} as const;
export type AccountConnectionTestMode = (typeof ACCOUNT_CONNECTION_TEST_MODE)[keyof typeof ACCOUNT_CONNECTION_TEST_MODE];

export const ACCOUNT_CONNECTION_TEST_STATUS = {
  OPERATIONAL: "operational",
  DEGRADED: "degraded",
  FAILED: "failed",
  ERROR: "error",
} as const;
export type AccountConnectionTestStatus = (typeof ACCOUNT_CONNECTION_TEST_STATUS)[keyof typeof ACCOUNT_CONNECTION_TEST_STATUS];

export const PROBE_STAGE = {
  CREDENTIAL: "CREDENTIAL",
  EGRESS: "EGRESS",
  AUTHORIZATION: "AUTHORIZATION",
  QUOTA: "QUOTA",
  CAPABILITIES: "CAPABILITIES",
  PERSIST: "PERSIST",
  ROUTING: "ROUTING",
} as const;
export type ProbeStage = (typeof PROBE_STAGE)[keyof typeof PROBE_STAGE];

export const PROBE_STAGE_ORDER: readonly ProbeStage[] = [
  PROBE_STAGE.CREDENTIAL,
  PROBE_STAGE.EGRESS,
  PROBE_STAGE.AUTHORIZATION,
  PROBE_STAGE.QUOTA,
  PROBE_STAGE.CAPABILITIES,
  PROBE_STAGE.PERSIST,
  PROBE_STAGE.ROUTING,
];

export const PROBE_STEP_STATE = {
  WAITING: "WAITING",
  RUNNING: "RUNNING",
  SUCCEEDED: "SUCCEEDED",
  FAILED: "FAILED",
  SKIPPED: "SKIPPED",
} as const;
export type ProbeStepState = (typeof PROBE_STEP_STATE)[keyof typeof PROBE_STEP_STATE];

export const PARTNER_ACCOUNT_EVENT_TYPE = {
  ACCOUNT_USED: "ACCOUNT_USED",
  ACCOUNT_FAILURE: "ACCOUNT_FAILURE",
  STATUS_REPORTED: "STATUS_REPORTED",
  CREDENTIAL_INVENTORY_CHANGED: "CREDENTIAL_INVENTORY_CHANGED",
  EGRESS_OBSERVATION_UPDATED: "EGRESS_OBSERVATION_UPDATED",
  PROBE_PROGRESS: "PROBE_PROGRESS",
} as const;
export type PartnerAccountEventType = (typeof PARTNER_ACCOUNT_EVENT_TYPE)[keyof typeof PARTNER_ACCOUNT_EVENT_TYPE];

export const PARTNER_ACCOUNT_EVENT_STATUS = {
  SUCCESS: "SUCCESS",
  FAILURE: "FAILURE",
  RUNNING: "RUNNING",
  COMPLETED: "COMPLETED",
} as const;
export type PartnerAccountEventStatus = (typeof PARTNER_ACCOUNT_EVENT_STATUS)[keyof typeof PARTNER_ACCOUNT_EVENT_STATUS];

export const TEE_TRUST_MODE = {
  TRUST_REGISTRY_ALL: "trustRegistryAll",
  MANUAL_ALLOWLIST: "manualAllowlist",
} as const;
export type TeeTrustMode = (typeof TEE_TRUST_MODE)[keyof typeof TEE_TRUST_MODE];

export const TEE_TRUST_PROFILE_STATE = {
  TRUSTED: "trusted",
  BLOCKED: "blocked",
  UNTRUSTED: "untrusted",
} as const;
export type TeeTrustProfileState = (typeof TEE_TRUST_PROFILE_STATE)[keyof typeof TEE_TRUST_PROFILE_STATE];

export const TRUST_RELEASE_HISTORY_KIND = {
  ALL: "all",
  TEE: "tee",
  CPA: "cpa",
} as const;
export type TrustReleaseHistoryKind = (typeof TRUST_RELEASE_HISTORY_KIND)[keyof typeof TRUST_RELEASE_HISTORY_KIND];

export const TRUST_RELEASE_STATUS = {
  WAITING_FOR_WORKER: "WAITING_FOR_WORKER",
  READY_TO_MIGRATE: "READY_TO_MIGRATE",
  SYNCING: "SYNCING",
  SWITCHING: "SWITCHING",
  UPLOADED: "UPLOADED",
  ACTIVE: "ACTIVE",
  DRAINING: "DRAINING",
  RETIRED: "RETIRED",
  OBSERVED: "OBSERVED",
  DEPRECATED: "DEPRECATED",
  PUBLISHED: "PUBLISHED",
  REVOKED: "REVOKED",
  DRAFT: "DRAFT",
  CANDIDATE: "CANDIDATE",
} as const;
export type TrustReleaseStatus = (typeof TRUST_RELEASE_STATUS)[keyof typeof TRUST_RELEASE_STATUS];

export const PARTNER_INSTANCE_ACCESS = {
  CHECKING: "checking",
  AVAILABLE: "available",
  UNAVAILABLE: "unavailable",
  DISABLED: "disabled",
  RECHECKING: "rechecking",
  UNAUTHORIZED: "unauthorized",
} as const;
export type PartnerInstanceAccess = (typeof PARTNER_INSTANCE_ACCESS)[keyof typeof PARTNER_INSTANCE_ACCESS];

export const PARTNER_PROXY_PROTOCOL = {
  HTTP: "http",
  HTTPS: "https",
  SOCKS5: "socks5",
  SOCKS5H: "socks5h",
} as const;
export type PartnerProxyProtocol = (typeof PARTNER_PROXY_PROTOCOL)[keyof typeof PARTNER_PROXY_PROTOCOL];

export const PARTNER_PROXY_FALLBACK_MODE = {
  NONE: "none",
  DIRECT: "direct",
  PROXY: "proxy",
} as const;
export type PartnerProxyFallbackMode = (typeof PARTNER_PROXY_FALLBACK_MODE)[keyof typeof PARTNER_PROXY_FALLBACK_MODE];

export const PARTNER_PROXY_PROBE_STATUS = {
  UNTESTED: "untested",
  SUCCESS: "success",
  FAILED: "failed",
} as const;
export type PartnerProxyProbeStatus = (typeof PARTNER_PROXY_PROBE_STATUS)[keyof typeof PARTNER_PROXY_PROBE_STATUS];

export const PARTNER_PROXY_QUALITY_STATUS = {
  HEALTHY: "healthy",
  WARNING: "warning",
  FAILED: "failed",
  CHALLENGE: "challenge",
} as const;
export type PartnerProxyQualityStatus = (typeof PARTNER_PROXY_QUALITY_STATUS)[keyof typeof PARTNER_PROXY_QUALITY_STATUS];

export const NETWORK_ROUTE_CIRCUIT_STATE = {
  CLOSED: "CLOSED",
  OPEN: "OPEN",
  HALF_OPEN: "HALF_OPEN",
} as const;
export type NetworkRouteCircuitState = (typeof NETWORK_ROUTE_CIRCUIT_STATE)[keyof typeof NETWORK_ROUTE_CIRCUIT_STATE];

export const NETWORK_ROUTE_TRANSPORT = {
  HTTP: "HTTP",
  WS: "WS",
} as const;
export type NetworkRouteTransport = (typeof NETWORK_ROUTE_TRANSPORT)[keyof typeof NETWORK_ROUTE_TRANSPORT];

export const KIRO_AUTH_METHOD = {
  IDC: "idc",
  SOCIAL: "social",
  EXTERNAL_IDP: "external_idp",
  API_KEY: "api_key",
} as const;
export type KiroAuthMethod = (typeof KIRO_AUTH_METHOD)[keyof typeof KIRO_AUTH_METHOD];

export const MODEL_TYPE = {
  TEXT: "TEXT",
  IMAGE_GENERATION: "IMAGE_GENERATION",
  AUDIO: "AUDIO",
} as const;
export type ModelType = (typeof MODEL_TYPE)[keyof typeof MODEL_TYPE];

export const API_KEY_ENDPOINT_AUTH = {
  BEARER: "bearer",
  X_API_KEY: "x-api-key",
  X_GOOG_API_KEY: "x-goog-api-key",
  API_KEY: "api-key",
  NONE: "none",
  CPA_SIDECAR: "cpa_sidecar",
} as const;
export type ApiKeyEndpointAuth = (typeof API_KEY_ENDPOINT_AUTH)[keyof typeof API_KEY_ENDPOINT_AUTH];

export const CLIENT_UPDATE_PHASE = {
  IDLE: "IDLE",
  CHECKING: "CHECKING",
  AVAILABLE: "AVAILABLE",
  DOWNLOADING: "DOWNLOADING",
  VERIFYING: "VERIFYING",
  READY_TO_INSTALL: "READY_TO_INSTALL",
  INSTALLING: "INSTALLING",
  PENDING_CONFIRMATION: "PENDING_CONFIRMATION",
  COMPLETED: "COMPLETED",
  FAILED: "FAILED",
} as const;
export type ClientUpdatePhase = (typeof CLIENT_UPDATE_PHASE)[keyof typeof CLIENT_UPDATE_PHASE];

export const DISTRIBUTION_KIND = {
  SOURCE_BUILD: "SOURCE_BUILD",
  STANDALONE: "STANDALONE",
  DESKTOP: "DESKTOP",
  DOCKER_COMPOSE: "DOCKER_COMPOSE",
} as const;
export type DistributionKind = (typeof DISTRIBUTION_KIND)[keyof typeof DISTRIBUTION_KIND];

export const ACCOUNT_ERROR_OPERATION_TYPE = {
  REQUEST: "REQUEST",
  PROBE: "PROBE",
  PROFILE_REFRESH: "PROFILE_REFRESH",
  USAGE_REFRESH: "USAGE_REFRESH",
  OAUTH_REFRESH: "OAUTH_REFRESH",
  CREDENTIAL_PROVISION: "CREDENTIAL_PROVISION",
  CONNECTION_TEST: "CONNECTION_TEST",
  STATUS_REPORT: "STATUS_REPORT",
} as const;
export type AccountErrorOperationType =
  (typeof ACCOUNT_ERROR_OPERATION_TYPE)[keyof typeof ACCOUNT_ERROR_OPERATION_TYPE];

export const OPERATION_CONTEXT_NAME = {
  CREDENTIAL_PROVISION: "credential_provision",
} as const;
export type OperationContextName =
  (typeof OPERATION_CONTEXT_NAME)[keyof typeof OPERATION_CONTEXT_NAME];

export const PROVIDER_CODE = {
  OPENAI: "openai",
  ANTHROPIC: "anthropic",
  GOOGLE: "google",
  DEEPSEEK: "deepseek",
  ANTIGRAVITY: "antigravity",
  KIRO: "kiro",
} as const;
export type ProviderCode = (typeof PROVIDER_CODE)[keyof typeof PROVIDER_CODE];

export const SUBSCRIPTION_CHANNEL_CODE = {
  CODEX: "codex",
  CLAUDE_OAUTH: "claude_oauth",
  ANTIGRAVITY_OAUTH: "antigravity_oauth",
  KIRO_CPA: "kiro_cpa",
} as const;
export type SubscriptionChannelCode =
  (typeof SUBSCRIPTION_CHANNEL_CODE)[keyof typeof SUBSCRIPTION_CHANNEL_CODE];

export const EFFORT_VARIANT_LEVEL = {
  LOW: "low",
  MEDIUM: "medium",
  HIGH: "high",
  XHIGH: "xhigh",
} as const;
export type EffortVariantLevel = (typeof EFFORT_VARIANT_LEVEL)[keyof typeof EFFORT_VARIANT_LEVEL];

export const ACCOUNT_BENEFITS_RESET_OUTCOME = {
  RESET: "RESET",
  ALREADY_USED: "ALREADY_USED",
  NOT_LIMITED: "NOT_LIMITED",
  COOLDOWN: "COOLDOWN",
  INELIGIBLE: "INELIGIBLE",
  NOT_AVAILABLE: "NOT_AVAILABLE",
  UNCONFIRMED: "UNCONFIRMED",
} as const;
export type AccountBenefitsResetOutcome =
  (typeof ACCOUNT_BENEFITS_RESET_OUTCOME)[keyof typeof ACCOUNT_BENEFITS_RESET_OUTCOME];

export const ACCOUNT_TIER = {
  FREE: "free",
  PLUS: "plus",
  PRO: "pro",
  MAX: "max",
  TEAM: "team",
  BUSINESS: "business",
  ENTERPRISE: "enterprise",
  EDU: "edu",
  GO: "go",
  API: "api",
} as const;
export type AccountTier = (typeof ACCOUNT_TIER)[keyof typeof ACCOUNT_TIER];

export const QUOTA_DETAIL_UNIT = {
  CREDITS: "credits",
} as const;
export type QuotaDetailUnit = (typeof QUOTA_DETAIL_UNIT)[keyof typeof QUOTA_DETAIL_UNIT];

export const LOCAL_LOGIN_PROVIDER = {
  CODEX: "codex",
  CLAUDE: "claude",
  CLAUDE_DESKTOP: "claudeDesktop",
  ANTIGRAVITY: "antigravity",
  KIRO: "kiro",
} as const;
export type LocalLoginProvider = (typeof LOCAL_LOGIN_PROVIDER)[keyof typeof LOCAL_LOGIN_PROVIDER];

export const LOCAL_LOGIN_STATUS = {
  AVAILABLE: "available",
  EXPIRED: "expired",
  MISSING: "missing",
  API_KEY: "apiKey",
  TOKEN_MISSING: "tokenMissing",
  LOGIN_DETECTED: "loginDetected",
  NON_OFFICIAL_PROVIDER: "nonOfficialProvider",
  UNAVAILABLE: "unavailable",
  AUTHORIZATION_REQUIRED: "authorizationRequired",
  UNSUPPORTED: "unsupported",
  INVALID: "invalid",
  FINGERPRINT_UNAVAILABLE: "fingerprintUnavailable",
  PENDING: "pending",
  SYNCED: "synced",
  PAUSED: "paused",
  TAKEN_OVER: "takenOver",
  ACCOUNT_CHANGED: "accountChanged",
  UPLOAD_FAILED: "uploadFailed",
} as const;
export type LocalLoginStatus = (typeof LOCAL_LOGIN_STATUS)[keyof typeof LOCAL_LOGIN_STATUS];

export const LOCAL_LOGIN_RENEWAL_STATUS = {
  IDLE: "idle",
  RUNNING: "running",
  RENEWED: "renewed",
  WAITING: "waiting",
  FAILED: "failed",
} as const;
export type LocalLoginRenewalStatus =
  (typeof LOCAL_LOGIN_RENEWAL_STATUS)[keyof typeof LOCAL_LOGIN_RENEWAL_STATUS];

export const LOCAL_LOGIN_BINDING_STATUS = {
  PENDING: "pending",
  SYNCED: "synced",
  PAUSED: "paused",
  TAKEN_OVER: "takenOver",
  ACCOUNT_CHANGED: "accountChanged",
  UPLOAD_FAILED: "uploadFailed",
  AUTHORIZATION_REQUIRED: "authorizationRequired",
  INVALID: "invalid",
  UNAVAILABLE: "unavailable",
} as const;
export type LocalLoginBindingStatus =
  (typeof LOCAL_LOGIN_BINDING_STATUS)[keyof typeof LOCAL_LOGIN_BINDING_STATUS];

export const CONNECTION_TEST_SSE_EVENT = {
  MESSAGE: "message",
  STAGE: "stage",
  DELTA: "delta",
  RESULT: "result",
  ERROR: "error",
} as const;
export type ConnectionTestSseEvent =
  (typeof CONNECTION_TEST_SSE_EVENT)[keyof typeof CONNECTION_TEST_SSE_EVENT];

export const CONNECTION_TEST_STREAM_STAGE = {
  QUEUED: "queued",
  CONNECTING: "connecting",
  CONNECTED: "connected",
  THINKING: "thinking",
  STREAMING: "streaming",
} as const;
export type ConnectionTestStreamStage =
  (typeof CONNECTION_TEST_STREAM_STAGE)[keyof typeof CONNECTION_TEST_STREAM_STAGE];

export const PROXY_QUALITY_CHECK_STATUS = {
  PASSED: "passed",
  WARNING: "warning",
  FAILED: "failed",
  CHALLENGE: "challenge",
} as const;
export type ProxyQualityCheckStatus =
  (typeof PROXY_QUALITY_CHECK_STATUS)[keyof typeof PROXY_QUALITY_CHECK_STATUS];

export const PROXY_QUALITY_TARGET = {
  BASE_CONNECTIVITY: "baseConnectivity",
  OPENAI: "openai",
  ANTHROPIC: "anthropic",
} as const;
export type ProxyQualityTarget = (typeof PROXY_QUALITY_TARGET)[keyof typeof PROXY_QUALITY_TARGET];

export const PROXY_IMPORT_ITEM_STATUS = {
  ADDED: "added",
  UPDATED: "updated",
  DUPLICATE: "duplicate",
  INVALID: "invalid",
  FAILED: "failed",
} as const;
export type ProxyImportItemStatus =
  (typeof PROXY_IMPORT_ITEM_STATUS)[keyof typeof PROXY_IMPORT_ITEM_STATUS];

export const PROXY_LIST_STATUS = {
  ACTIVE: "active",
  INACTIVE: "inactive",
  EXPIRED: "expired",
} as const;
export type ProxyListStatus = (typeof PROXY_LIST_STATUS)[keyof typeof PROXY_LIST_STATUS];

export const PROXY_LIST_SORT_BY = {
  NAME: "name",
  LATENCY: "latency",
  CREATED: "created",
  EXPIRES: "expires",
} as const;
export type ProxyListSortBy = (typeof PROXY_LIST_SORT_BY)[keyof typeof PROXY_LIST_SORT_BY];

export const PROXY_LIST_SORT_ORDER = {
  ASC: "asc",
  DESC: "desc",
} as const;
export type ProxyListSortOrder = (typeof PROXY_LIST_SORT_ORDER)[keyof typeof PROXY_LIST_SORT_ORDER];

export const MIHOMO_NODE_PROBE_STATUS = {
  SUCCESS: "success",
  TIMEOUT: "timeout",
  FAILED: "failed",
  DNS_FAILED: "dnsFailed",
  UNAVAILABLE: "unavailable",
  UNSUPPORTED: "unsupported",
} as const;
export type MihomoNodeProbeStatus =
  (typeof MIHOMO_NODE_PROBE_STATUS)[keyof typeof MIHOMO_NODE_PROBE_STATUS];

export const TEE_PROFILE_KIND = {
  SEV_SNP: "sev_snp",
} as const;
export type TeeProfileKind = (typeof TEE_PROFILE_KIND)[keyof typeof TEE_PROFILE_KIND];

export const TEE_REGISTRY_ERROR_CODE = {
  RELAY_UNAVAILABLE: "relayUnavailable",
  REGISTRY_UNAVAILABLE: "registryUnavailable",
  REGISTRY_RESPONSE_INVALID: "registryResponseInvalid",
  REGISTRY_SIGNATURE_INVALID: "registrySignatureInvalid",
} as const;
export type TeeRegistryErrorCode =
  (typeof TEE_REGISTRY_ERROR_CODE)[keyof typeof TEE_REGISTRY_ERROR_CODE];

export const CATALOG_RECORD_STATUS = {
  ACTIVE: "ACTIVE",
  DISABLED: "DISABLED",
} as const;
export type CatalogRecordStatus =
  (typeof CATALOG_RECORD_STATUS)[keyof typeof CATALOG_RECORD_STATUS];

export const PRIVATE_SPACE_STATUS = {
  ACTIVE: "ACTIVE",
  DISABLED: "DISABLED",
} as const;
export type PrivateSpaceStatus = (typeof PRIVATE_SPACE_STATUS)[keyof typeof PRIVATE_SPACE_STATUS];

export const NETWORK_ROUTE_SUBJECT_TYPE = {
  PARTNER: "PARTNER",
  PROXY: "PROXY",
} as const;
export type NetworkRouteSubjectType =
  (typeof NETWORK_ROUTE_SUBJECT_TYPE)[keyof typeof NETWORK_ROUTE_SUBJECT_TYPE];

export const OAUTH_LOGIN_SESSION_STATUS = {
  PENDING: "pending",
  CALLBACK_RECEIVED: "callbackReceived",
  COMPLETED: "completed",
  FAILED: "failed",
} as const;
export type OAuthLoginSessionStatus =
  (typeof OAUTH_LOGIN_SESSION_STATUS)[keyof typeof OAUTH_LOGIN_SESSION_STATUS];

export const CREDENTIAL_SOURCE_TYPE = {
  API_KEY: "apiKey",
  CODEX_AUTH: "codexAuth",
  CLAUDE_AUTH: "claudeAuth",
  ANTIGRAVITY_AUTH: "antigravityAuth",
  KIRO_AUTH: "kiroAuth",
} as const;
export type CredentialSourceType =
  (typeof CREDENTIAL_SOURCE_TYPE)[keyof typeof CREDENTIAL_SOURCE_TYPE];

export const CREDENTIAL_IMPORT_FORMAT = {
  TOKEN: "token",
  REFRESH_TOKEN: "refreshToken",
  AUTH_JSON: "authJson",
} as const;
export type CredentialImportFormat =
  (typeof CREDENTIAL_IMPORT_FORMAT)[keyof typeof CREDENTIAL_IMPORT_FORMAT];

export const CREDENTIAL_SETUP_METHOD = {
  OAUTH: "oauth",
  SETUP_TOKEN: "setupToken",
  DEVICE_AUTH: "deviceAuth",
  TOKEN: CREDENTIAL_IMPORT_FORMAT.TOKEN,
  REFRESH_TOKEN: CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN,
} as const;
export type CredentialSetupMethod =
  (typeof CREDENTIAL_SETUP_METHOD)[keyof typeof CREDENTIAL_SETUP_METHOD];

export const PARTNER_ACCOUNT_DATA_FORMAT = "primerouter-accounts" as const;

export const RECHECK_DIALOG_STATUS = {
  RUNNING: "running",
  READY: "ready",
  BLOCKED: "blocked",
  PENDING: "pending",
  FAILED: "failed",
} as const;
export type RecheckDialogStatus =
  (typeof RECHECK_DIALOG_STATUS)[keyof typeof RECHECK_DIALOG_STATUS];

export const ACCOUNT_PROBLEM_CAPABILITY_KEY = {
  IMAGES_GENERATIONS: "images.generations",
} as const;
export type AccountProblemCapabilityKey =
  (typeof ACCOUNT_PROBLEM_CAPABILITY_KEY)[keyof typeof ACCOUNT_PROBLEM_CAPABILITY_KEY];

export const PARTNER_SSE_EVENT = {
  PARTNER_LLM_ACCOUNT_CHANGED: "partnerLlmAccountChanged",
  ACCOUNT_COMMAND_CHANGED: "accountCommandChanged",
  ACCOUNT_SYNC_REQUIRED: "accountSyncRequired",
} as const;
export type PartnerSseEvent = (typeof PARTNER_SSE_EVENT)[keyof typeof PARTNER_SSE_EVENT];

export const PROVIDER_CODE_ALIAS = {
  CLAUDE: "claude",
  CHATGPT: "chatgpt",
  GEMINI: "gemini",
} as const;
export type ProviderCodeAlias = (typeof PROVIDER_CODE_ALIAS)[keyof typeof PROVIDER_CODE_ALIAS];

export const CREDENTIAL_IMPORT_ACCOUNT_TYPE = {
  SETUP_TOKEN: "setup-token",
  APIKEY: "apikey",
} as const;
export type CredentialImportAccountType =
  (typeof CREDENTIAL_IMPORT_ACCOUNT_TYPE)[keyof typeof CREDENTIAL_IMPORT_ACCOUNT_TYPE];

export const CREDENTIAL_AUTH_MODE_ALIAS = {
  PERSONAL_ACCESS_TOKEN: "personal_access_token",
} as const;
export type CredentialAuthModeAlias =
  (typeof CREDENTIAL_AUTH_MODE_ALIAS)[keyof typeof CREDENTIAL_AUTH_MODE_ALIAS];

export const EGRESS_WARNING_COUNTRY_CODE = {
  CN: "CN",
} as const;
export type EgressWarningCountryCode =
  (typeof EGRESS_WARNING_COUNTRY_CODE)[keyof typeof EGRESS_WARNING_COUNTRY_CODE];

export const SERVING_REASON_SUFFIX = {
  ERROR_IDENTITY_MISSING: "_ERROR_IDENTITY_MISSING",
} as const;
export type ServingReasonSuffix =
  (typeof SERVING_REASON_SUFFIX)[keyof typeof SERVING_REASON_SUFFIX];

export const DESKTOP_MIHOMO_PROXY_USERNAME_PREFIX = "primerouter-mihomo-" as const;

export const EFFECTIVE_PROXY_KIND = {
  PROXY: "proxy",
  DIRECT: "direct",
  UNAVAILABLE: "unavailable",
} as const;
export type EffectiveProxyKind =
  (typeof EFFECTIVE_PROXY_KIND)[keyof typeof EFFECTIVE_PROXY_KIND];

export const WORKER_CREDENTIAL_LOAD_STATE = {
  NOT_DEPLOYED: "notDeployed",
  LOADED: "loaded",
  UNCONFIRMED: "unconfirmed",
  PENDING: "pending",
  MISSING: "missing",
  SUPERSEDED: "superseded",
  DELETING: "deleting",
  REMOVED: "removed",
} as const;
export type WorkerCredentialLoadState =
  (typeof WORKER_CREDENTIAL_LOAD_STATE)[keyof typeof WORKER_CREDENTIAL_LOAD_STATE];

export const SESSION_CHECK_STATE = {
  LOADING: "loading",
  MISSING: "missing",
  CHECKING: "checking",
  CHECKING_VERSION: "checkingVersion",
  VALID: "valid",
  INVALID: "invalid",
  NETWORK_ERROR: "networkError",
  VERSION_ERROR: "versionError",
  INSTANCE_ERROR: "instanceError",
} as const;
export type SessionCheckState = (typeof SESSION_CHECK_STATE)[keyof typeof SESSION_CHECK_STATE];

export const ACCOUNT_CONFIRM_ACTION = {
  ENABLE_ROUTING: "enableRouting",
  DELETE: "delete",
  DELETE_BULK: "deleteBulk",
} as const;
export type AccountConfirmAction =
  (typeof ACCOUNT_CONFIRM_ACTION)[keyof typeof ACCOUNT_CONFIRM_ACTION];

export const FILTER_ALL = "all" as const;

export const ACCOUNT_ROUTING_FILTER = {
  ALL: FILTER_ALL,
  ENABLED: "enabled",
  DISABLED: "disabled",
} as const;
export type AccountRoutingFilter =
  (typeof ACCOUNT_ROUTING_FILTER)[keyof typeof ACCOUNT_ROUTING_FILTER];

export const ACCOUNT_SCOPE_FILTER = {
  ALL: FILTER_ALL,
  OFFICIAL: "official",
  PRIVATE: "private",
  BOTH: "both",
  UNASSIGNED: "unassigned",
} as const;
export type AccountScopeFilter =
  (typeof ACCOUNT_SCOPE_FILTER)[keyof typeof ACCOUNT_SCOPE_FILTER];

export const ACCOUNT_ISSUE_FILTER = {
  ALL: FILTER_ALL,
  HEALTHY: "healthy",
  ATTENTION: "attention",
  AUTH: "auth",
  QUOTA: "quota",
  RATE_LIMIT: "rateLimit",
  CONCURRENCY: "concurrency",
  PROBE: "probe",
  HEALTH: "health",
  LOCAL_ONLY: "localOnly",
} as const;
export type AccountIssueFilter =
  (typeof ACCOUNT_ISSUE_FILTER)[keyof typeof ACCOUNT_ISSUE_FILTER];

export const ACCOUNT_SORT = {
  ATTENTION: "attention",
  NAME: "name",
  QUOTA: "quota",
  UPDATED: "updated",
} as const;
export type AccountSort = (typeof ACCOUNT_SORT)[keyof typeof ACCOUNT_SORT];

export const CAPABILITY_FILTER = {
  ALL: FILTER_ALL,
  VERIFIED: "verified",
  RESTRICTED: "restricted",
  DISCOVERED: "discovered",
} as const;
export type CapabilityFilter = (typeof CAPABILITY_FILTER)[keyof typeof CAPABILITY_FILTER];

export const CLASH_IMPORT_ISSUE = {
  UNSUPPORTED: "unsupported",
  INVALID: "invalid",
  DUPLICATE: "duplicate",
} as const;
export type ClashImportIssue = (typeof CLASH_IMPORT_ISSUE)[keyof typeof CLASH_IMPORT_ISSUE];

export const MIHOMO_PROBE_KIND = {
  TCP: "tcp",
  DELAY: "delay",
} as const;
export type MihomoProbeKind = (typeof MIHOMO_PROBE_KIND)[keyof typeof MIHOMO_PROBE_KIND];

export const TEE_TRUST_TAB = {
  RUNTIME: "runtime",
  HISTORY: "history",
} as const;
export type TeeTrustTab = (typeof TEE_TRUST_TAB)[keyof typeof TEE_TRUST_TAB];

export const APP_VIEW = {
  ACCOUNTS: "accounts",
  ERRORS: "errors",
  PROXIES: "proxies",
  CLASH_NODES: "clash-nodes",
  TRUST: "trust",
} as const;
export type AppView = (typeof APP_VIEW)[keyof typeof APP_VIEW];

export const LOCAL_LOGIN_SUPPLY_STATUS = {
  UNKNOWN: "unknown",
  DISABLED: "disabled",
  READY: "ready",
  UNAVAILABLE: "unavailable",
} as const;
export type LocalLoginSupplyStatus =
  (typeof LOCAL_LOGIN_SUPPLY_STATUS)[keyof typeof LOCAL_LOGIN_SUPPLY_STATUS];

export const CLIENT_CONTENT_LINK_ID = {
  DOCS: "docs",
} as const;
export type ClientContentLinkId =
  (typeof CLIENT_CONTENT_LINK_ID)[keyof typeof CLIENT_CONTENT_LINK_ID];
