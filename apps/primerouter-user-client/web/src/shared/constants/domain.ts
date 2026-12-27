export const CLIENT_PRODUCT = {
  USER_CLIENT: "USER_CLIENT",
  PARTNER_CLIENT: "PARTNER_CLIENT",
} as const;
export type ClientProduct = (typeof CLIENT_PRODUCT)[keyof typeof CLIENT_PRODUCT];

export const ROUTE_SCOPE_TYPE = {
  PLATFORM: "PLATFORM",
  LLM_PROVIDER: "LLM_PROVIDER",
  CHANNEL: "CHANNEL",
  PLAN: "PLAN",
  PRIVATE_SPACE: "PRIVATE_SPACE",
  ORG_BYOK_POOL: "ORG_BYOK_POOL",
} as const;
export type RouteScopeType = (typeof ROUTE_SCOPE_TYPE)[keyof typeof ROUTE_SCOPE_TYPE];

export const ROUTE_SELECTION_MODE = {
  SMART: "SMART",
  ORDERED: "ORDERED",
} as const;
export type RouteSelectionMode = (typeof ROUTE_SELECTION_MODE)[keyof typeof ROUTE_SELECTION_MODE];

export const CHANNEL_TYPE_CODE = {
  API_KEY: "API_KEY",
  SUBSCRIPTION: "SUBSCRIPTION",
} as const;
export type ChannelTypeCode = (typeof CHANNEL_TYPE_CODE)[keyof typeof CHANNEL_TYPE_CODE];

export const CLIENT_LOCAL_KEY_ROUTE_SOURCE = {
  PUBLIC_MARKET: "PUBLIC_MARKET",
  PRIVATE_CHANNEL: "PRIVATE_CHANNEL",
} as const;
export type ClientLocalKeyRouteSource = (typeof CLIENT_LOCAL_KEY_ROUTE_SOURCE)[keyof typeof CLIENT_LOCAL_KEY_ROUTE_SOURCE];

export const CLIENT_PRIVATE_SPACE_PRICE_ACCEPTANCE_MODE = {
  LOCKED_AT_ACCEPTANCE: "LOCKED_AT_ACCEPTANCE",
  FOLLOW_API_KEY_CAP: "FOLLOW_API_KEY_CAP",
} as const;
export type ClientPrivateSpacePriceAcceptanceMode =
  (typeof CLIENT_PRIVATE_SPACE_PRICE_ACCEPTANCE_MODE)[keyof typeof CLIENT_PRIVATE_SPACE_PRICE_ACCEPTANCE_MODE];

export const PRIVATE_SPACE_ROUTE_STATUS = {
  ROUTABLE: "ROUTABLE",
  PARTIAL: "PARTIAL",
  UNROUTABLE: "UNROUTABLE",
} as const;
export type PrivateSpaceRouteStatus = (typeof PRIVATE_SPACE_ROUTE_STATUS)[keyof typeof PRIVATE_SPACE_ROUTE_STATUS];

export const MODERATION_EXECUTION_MODE = {
  DISABLED: "DISABLED",
  SYNC_MODEL: "SYNC_MODEL",
  ASYNC_MODEL: "ASYNC_MODEL",
} as const;
export type ModerationExecutionMode = (typeof MODERATION_EXECUTION_MODE)[keyof typeof MODERATION_EXECUTION_MODE];

export const REVIEW_DECISION_SOURCE = {
  POLICY_DISABLED: "POLICY_DISABLED",
  USER_RULE: "USER_RULE",
  USER_DEFAULT: "USER_DEFAULT",
  CHANNEL_RULE: "CHANNEL_RULE",
  DEFAULT: "DEFAULT",
} as const;
export type ReviewDecisionSource = (typeof REVIEW_DECISION_SOURCE)[keyof typeof REVIEW_DECISION_SOURCE];

export const REVIEW_RULE_LOGIC = {
  ALL: "ALL",
  ANY: "ANY",
} as const;
export type ReviewRuleLogic = (typeof REVIEW_RULE_LOGIC)[keyof typeof REVIEW_RULE_LOGIC];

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
} as const;
export type TrustReleaseStatus = (typeof TRUST_RELEASE_STATUS)[keyof typeof TRUST_RELEASE_STATUS];

export const CLIENT_REQUEST_STATUS = {
  IN_PROGRESS: "in_progress",
  SUCCEEDED: "succeeded",
  FAILED: "failed",
  CANCELED: "canceled",
} as const;
export type ClientRequestStatus = (typeof CLIENT_REQUEST_STATUS)[keyof typeof CLIENT_REQUEST_STATUS];

export const USER_CLIENT_INSTANCE_KIND = {
  DESKTOP: "DESKTOP",
  GATEWAY: "GATEWAY",
} as const;
export type UserClientInstanceKind = (typeof USER_CLIENT_INSTANCE_KIND)[keyof typeof USER_CLIENT_INSTANCE_KIND];

export const USAGE_SYNC_PHASE = {
  IDLE: "idle",
  SYNCING: "syncing",
  OFFLINE: "offline",
} as const;
export type UsageSyncPhase = (typeof USAGE_SYNC_PHASE)[keyof typeof USAGE_SYNC_PHASE];

export const USAGE_RECORD_SOURCE = {
  LOCAL: "LOCAL",
  RESTORED: "RESTORED",
  RELAY: "RELAY",
} as const;
export type UsageRecordSource = (typeof USAGE_RECORD_SOURCE)[keyof typeof USAGE_RECORD_SOURCE];

export const USAGE_ROUTE_SOURCE_TYPE = {
  PUBLIC_MARKET: "PUBLIC_MARKET",
  PRIVATE_SPACE: "PRIVATE_SPACE",
  ORG_BYOK_POOL: "ORG_BYOK_POOL",
  ENTERPRISE: "ENTERPRISE",
  UNKNOWN: "UNKNOWN",
} as const;
export type UsageRouteSourceType = (typeof USAGE_ROUTE_SOURCE_TYPE)[keyof typeof USAGE_ROUTE_SOURCE_TYPE];

export const RELAY_REQUEST_STATUS = {
  RECEIVED: "RECEIVED",
  CHARGE_PENDING: "CHARGE_PENDING",
  ATTESTED_WORKER_FORWARDING: "ATTESTED_WORKER_FORWARDING",
  WAITING_USAGE_RECEIPT: "WAITING_USAGE_RECEIPT",
  ROUTE_STALE: "ROUTE_STALE",
  COMPLETED: "COMPLETED",
  NOT_CHARGED: "NOT_CHARGED",
  CHARGE_FAILED: "CHARGE_FAILED",
  FAILED: "FAILED",
  CANCELLED: "CANCELLED",
} as const;
export type RelayRequestStatus = (typeof RELAY_REQUEST_STATUS)[keyof typeof RELAY_REQUEST_STATUS];

export const RELAY_REQUEST_TYPE = {
  SYNC: "SYNC",
  STREAM: "STREAM",
  WEBSOCKET: "WEBSOCKET",
} as const;
export type RelayRequestType = (typeof RELAY_REQUEST_TYPE)[keyof typeof RELAY_REQUEST_TYPE];

export const RELAY_REQUEST_TYPE_LIST: readonly RelayRequestType[] = [
  RELAY_REQUEST_TYPE.SYNC,
  RELAY_REQUEST_TYPE.STREAM,
  RELAY_REQUEST_TYPE.WEBSOCKET,
];

export const MODERATION_FEE_STATUS = {
  INVALID: "INVALID",
  AWAITING_REQUEST_OUTCOME: "AWAITING_REQUEST_OUTCOME",
  PENDING: "PENDING",
  CONFIRMED: "CONFIRMED",
  WAIVED: "WAIVED",
  NOT_CHARGED: "NOT_CHARGED",
} as const;
export type ModerationFeeStatus = (typeof MODERATION_FEE_STATUS)[keyof typeof MODERATION_FEE_STATUS];

export const MODERATION_VERIFICATION_STATUS = {
  VERIFIED: "VERIFIED",
  INVALID: "INVALID",
  KEY_UNCONFIRMED: "KEY_UNCONFIRMED",
} as const;
export type ModerationVerificationStatus = (typeof MODERATION_VERIFICATION_STATUS)[keyof typeof MODERATION_VERIFICATION_STATUS];

export const SERVICE_TIER = {
  STANDARD: "standard",
  FAST: "fast",
  ULTRAFAST: "ultrafast",
  PRIORITY: "priority",
} as const;
export type ServiceTier = (typeof SERVICE_TIER)[keyof typeof SERVICE_TIER];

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
} as const;
export type ApiKeyEndpointAuth = (typeof API_KEY_ENDPOINT_AUTH)[keyof typeof API_KEY_ENDPOINT_AUTH];
