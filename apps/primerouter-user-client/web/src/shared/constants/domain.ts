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
  OBSERVED: "OBSERVED",
  DEPRECATED: "DEPRECATED",
  PUBLISHED: "PUBLISHED",
  REVOKED: "REVOKED",
  DRAFT: "DRAFT",
  CANDIDATE: "CANDIDATE",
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
  DEFAULT: "default",
  STANDARD: "standard",
  STANDARD_ONLY: "standard_only",
  AUTO: "auto",
  PRIORITY: "priority",
  FAST: "fast",
  FLEX: "flex",
  ULTRAFAST: "ultrafast",
} as const;
export type ServiceTier = (typeof SERVICE_TIER)[keyof typeof SERVICE_TIER];

export const SERVICE_TIER_FILTER = {
  UNREPORTED: "unreported",
} as const;
export type ServiceTierFilter = (typeof SERVICE_TIER_FILTER)[keyof typeof SERVICE_TIER_FILTER];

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

export const SESSION_READINESS = {
  READY: "ready",
  NEEDS_API_KEY: "needs_api_key",
} as const;
export type SessionReadiness = (typeof SESSION_READINESS)[keyof typeof SESSION_READINESS];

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

export const REQUEST_MODERATION_STATUS = {
  REVIEWED: "REVIEWED",
  FAILED: "FAILED",
  PENDING: "PENDING",
  RESULT_MISSING: "RESULT_MISSING",
  NOT_REQUIRED: "NOT_REQUIRED",
  NOT_REVIEWED: "NOT_REVIEWED",
  NO_RECORD: "NO_RECORD",
} as const;
export type RequestModerationStatus = (typeof REQUEST_MODERATION_STATUS)[keyof typeof REQUEST_MODERATION_STATUS];

export const SKIPPED_REQUEST_MODERATION_STATUSES: readonly string[] = [
  REQUEST_MODERATION_STATUS.NO_RECORD,
  REQUEST_MODERATION_STATUS.NOT_REVIEWED,
  REQUEST_MODERATION_STATUS.NOT_REQUIRED,
];

/** Single-L `"CANCELED"` matches `BillingTransactionStatus` in awesome-billing-service. */
export const BILLING_TRANSACTION_STATUS = {
  OPEN: "OPEN",
  SUCCEEDED: "SUCCEEDED",
  CANCELED: "CANCELED",
  FAILED: "FAILED",
} as const;
export type BillingTransactionStatus = (typeof BILLING_TRANSACTION_STATUS)[keyof typeof BILLING_TRANSACTION_STATUS];

export const CHARGE_UNIT = {
  TOKEN: "token",
  IMAGE: "image",
  REQUEST: "request",
  CREDIT: "credit",
  CHARACTERS: "characters",
  SECONDS: "seconds",
} as const;
export type ChargeUnit = (typeof CHARGE_UNIT)[keyof typeof CHARGE_UNIT];

export const CHARGE_LINE_ITEM_TYPE = {
  INPUT: "INPUT",
  OUTPUT: "OUTPUT",
  REASONING: "REASONING",
  IMAGE: "IMAGE",
  IMAGE_INPUT: "IMAGE_INPUT",
  CACHE_READ: "CACHE_READ",
  IMAGE_CACHE_READ: "IMAGE_CACHE_READ",
  WEB_SEARCH: "WEB_SEARCH",
  UPSTREAM_CREDITS: "UPSTREAM_CREDITS",
  INPUT_TEXT: "INPUT_TEXT",
  IMAGE_INPUT_TEXT: "IMAGE_INPUT_TEXT",
  IMAGE_INPUT_IMAGE: "IMAGE_INPUT_IMAGE",
  IMAGE_OUTPUT_TOKEN_REFERENCE: "IMAGE_OUTPUT_TOKEN_REFERENCE",
  IMAGE_OUTPUT_IMAGE: "IMAGE_OUTPUT_IMAGE",
  IMAGE_OUTPUT_TEXT: "IMAGE_OUTPUT_TEXT",
  IMAGE_CACHE_READ_TEXT: "IMAGE_CACHE_READ_TEXT",
  IMAGE_CACHE_READ_IMAGE: "IMAGE_CACHE_READ_IMAGE",
  IMAGE_CACHE_CREATION: "IMAGE_CACHE_CREATION",
  IMAGE_CACHE_CREATION_5M: "IMAGE_CACHE_CREATION_5M",
  IMAGE_CACHE_CREATION_1H: "IMAGE_CACHE_CREATION_1H",
  INPUT_IMAGE: "INPUT_IMAGE",
  CACHE_READ_TEXT: "CACHE_READ_TEXT",
  CACHE_READ_IMAGE: "CACHE_READ_IMAGE",
  CACHE_CREATION: "CACHE_CREATION",
  CACHE_CREATION_5M: "CACHE_CREATION_5M",
  CACHE_CREATION_1H: "CACHE_CREATION_1H",
  CACHE_CREATION_30M: "CACHE_CREATION_30M",
  IMAGE_CACHE_CREATION_30M: "IMAGE_CACHE_CREATION_30M",
  CACHE_CREATION_12H: "CACHE_CREATION_12H",
  IMAGE_CACHE_CREATION_12H: "IMAGE_CACHE_CREATION_12H",
  OUTPUT_TEXT: "OUTPUT_TEXT",
  OUTPUT_IMAGE: "OUTPUT_IMAGE",
  IMAGE_OUTPUT: "IMAGE_OUTPUT",
  INPUT_AUDIO: "INPUT_AUDIO",
  OUTPUT_AUDIO: "OUTPUT_AUDIO",
  AUDIO_INPUT_CHARACTERS: "AUDIO_INPUT_CHARACTERS",
  AUDIO_INPUT_DURATION: "AUDIO_INPUT_DURATION",
} as const;
export type ChargeLineItemType = (typeof CHARGE_LINE_ITEM_TYPE)[keyof typeof CHARGE_LINE_ITEM_TYPE];

export const USAGE_EVENT_TYPE = {
  UPSTREAM_CREDITS: "upstream_credits",
} as const;
export type UsageEventType = (typeof USAGE_EVENT_TYPE)[keyof typeof USAGE_EVENT_TYPE];

export const CLIENT_REQUEST_SOURCE = {
  CLAUDE_CODE: "CLAUDE_CODE",
  CLAUDE_DESKTOP: "CLAUDE_DESKTOP",
  CLAUDE_CODE_IDE: "CLAUDE_CODE_IDE",
  CLAUDE_AGENT_SDK: "CLAUDE_AGENT_SDK",
  CODEX: "CODEX",
  CODEX_DESKTOP: "CODEX_DESKTOP",
  CODEX_IDE: "CODEX_IDE",
  PI: "PI",
  WORKBUDDY: "WORKBUDDY",
  OPENCODE: "OPENCODE",
  UNKNOWN: "UNKNOWN",
} as const;
export type ClientRequestSource = (typeof CLIENT_REQUEST_SOURCE)[keyof typeof CLIENT_REQUEST_SOURCE];

export const REASONING_EFFORT_ADJUSTMENT = {
  UNSUPPORTED_BY_MODEL: "UNSUPPORTED_BY_MODEL",
  CROSS_PROTOCOL_MAPPING: "CROSS_PROTOCOL_MAPPING",
  NATIVE_PROTOCOL_MAPPING: "NATIVE_PROTOCOL_MAPPING",
  MODEL_HAS_NO_EFFORT: "MODEL_HAS_NO_EFFORT",
} as const;
export type ReasoningEffortAdjustment =
  (typeof REASONING_EFFORT_ADJUSTMENT)[keyof typeof REASONING_EFFORT_ADJUSTMENT];

export const REASONING_EFFORT_DEFAULT = {
  UNSPECIFIED: "UNSPECIFIED",
  DEFAULT: "DEFAULT",
  UNKNOWN: "UNKNOWN",
} as const;
export type ReasoningEffortDefault =
  (typeof REASONING_EFFORT_DEFAULT)[keyof typeof REASONING_EFFORT_DEFAULT];

export const THINKING_MODE = {
  ENABLED: "enabled",
  DISABLED: "disabled",
  ADAPTIVE: "adaptive",
} as const;
export type ThinkingMode = (typeof THINKING_MODE)[keyof typeof THINKING_MODE];

export const EFFORT_VARIANT_LEVEL = {
  LOW: "low",
  MEDIUM: "medium",
  HIGH: "high",
  XHIGH: "xhigh",
} as const;
export type EffortVariantLevel = (typeof EFFORT_VARIANT_LEVEL)[keyof typeof EFFORT_VARIANT_LEVEL];

export const REASONING_EFFORT_LEVEL = {
  NONE: "none",
  MINIMAL: "minimal",
  LOW: EFFORT_VARIANT_LEVEL.LOW,
  MEDIUM: EFFORT_VARIANT_LEVEL.MEDIUM,
  HIGH: EFFORT_VARIANT_LEVEL.HIGH,
  XHIGH: EFFORT_VARIANT_LEVEL.XHIGH,
  MAX: "max",
  ULTRA: "ultra",
} as const;
export type ReasoningEffortLevel = (typeof REASONING_EFFORT_LEVEL)[keyof typeof REASONING_EFFORT_LEVEL];

export const UPSTREAM_TRANSPORT_POLICY = {
  AUTO_SESSION_ROUTE: "auto_session_route",
  WS_THEN_HTTP: "ws_then_http",
  FORCE_WS: "force_ws",
  FORCE_HTTP: "force_http",
  HTTP_ONLY: "http_only",
  LOCAL_ONLY: "local_only",
  HTTP_THEN_LOCAL: "http_then_local",
  DISABLED: "disabled",
} as const;
export type UpstreamTransportPolicy =
  (typeof UPSTREAM_TRANSPORT_POLICY)[keyof typeof UPSTREAM_TRANSPORT_POLICY];

export const UPSTREAM_TRANSPORT_KIND = {
  WEBSOCKET: "websocket",
  HTTP: "http",
  LOCAL: "local",
  NONE: "none",
} as const;
export type UpstreamTransportKind =
  (typeof UPSTREAM_TRANSPORT_KIND)[keyof typeof UPSTREAM_TRANSPORT_KIND];

export const UPSTREAM_TRANSPORT_FAILURE_REASON = {
  SESSION_ROUTE_HTTP: "session_route_http",
  ROUTE_HEALTH_HTTP: "route_health_http",
} as const;
export type UpstreamTransportFailureReason =
  (typeof UPSTREAM_TRANSPORT_FAILURE_REASON)[keyof typeof UPSTREAM_TRANSPORT_FAILURE_REASON];

export const UPSTREAM_TRANSPORT_FAMILY = {
  CPA_SIDECAR_UDS: "cpa_sidecar_uds",
  CPA_HTTP: "cpa_http",
  CODEX_RESPONSES: "codex_responses",
} as const;
export type UpstreamTransportFamily =
  (typeof UPSTREAM_TRANSPORT_FAMILY)[keyof typeof UPSTREAM_TRANSPORT_FAMILY];

export const EXECUTED_OPERATION = {
  OPENAI_RESPONSES: "openai.responses",
  OPENAI_RESPONSES_COMPACT: "openai.responses_compact",
  OPENAI_RESPONSES_INPUT_TOKENS: "openai.responses_input_tokens",
  OPENAI_ALPHA_SEARCH: "openai.alpha_search",
  OPENAI_CHAT_COMPLETIONS: "openai.chat_completions",
  OPENAI_COMPLETIONS: "openai.completions",
  OPENAI_IMAGES_GENERATIONS: "openai.images_generations",
  OPENAI_IMAGES_EDITS: "openai.images_edits",
  OPENAI_AUDIO_SPEECH: "openai.audio_speech",
  OPENAI_AUDIO_TRANSCRIPTIONS: "openai.audio_transcriptions",
  OPENAI_AUDIO_TRANSLATIONS: "openai.audio_translations",
  OPENAI_FILES: "openai.files",
  CLAUDE_MESSAGES: "claude.messages",
  CLAUDE_COUNT_TOKENS: "claude.count_tokens",
  OPENAI_RESPONSES_WEBSOCKET: "openai.responses.websocket",
  GOOGLE_GENERATE_CONTENT: "google.generate_content",
  GOOGLE_STREAM_GENERATE_CONTENT: "google.stream_generate_content",
  GOOGLE_INTERACTIONS: "google.interactions",
  GOOGLE_MODELS: "google.models",
} as const;
export type ExecutedOperation = (typeof EXECUTED_OPERATION)[keyof typeof EXECUTED_OPERATION];

export const MODERATION_USER_RULE_FIELD = {
  REGISTRATION_AGE_DAYS: "REGISTRATION_AGE_DAYS",
  SETTLED_TOTAL_SPEND_USD: "SETTLED_TOTAL_SPEND_USD",
  CONFIRMED_VIOLATION_COUNT: "CONFIRMED_VIOLATION_COUNT",
  CATEGORY_CONFIRMED_VIOLATION_COUNT: "CATEGORY_CONFIRMED_VIOLATION_COUNT",
  DAYS_SINCE_LAST_CONFIRMED_VIOLATION: "DAYS_SINCE_LAST_CONFIRMED_VIOLATION",
} as const;
export type ModerationUserRuleField =
  (typeof MODERATION_USER_RULE_FIELD)[keyof typeof MODERATION_USER_RULE_FIELD];

export const MODERATION_USER_RULE_OPERATOR = {
  LT: "LT",
  LTE: "LTE",
  EQ: "EQ",
  GTE: "GTE",
  GT: "GT",
} as const;
export type ModerationUserRuleOperator =
  (typeof MODERATION_USER_RULE_OPERATOR)[keyof typeof MODERATION_USER_RULE_OPERATOR];

export const DESKTOP_TOOL = {
  CODEX: "CODEX",
  CLAUDE: "CLAUDE",
  CLAUDE_DESKTOP: "CLAUDE_DESKTOP",
} as const;
export type DesktopTool = (typeof DESKTOP_TOOL)[keyof typeof DESKTOP_TOOL];

export const DESKTOP_TOOL_ENDPOINT_KIND = {
  OFFICIAL_DEFAULT: "OFFICIAL_DEFAULT",
  OFFICIAL: "OFFICIAL",
  LOCAL: "LOCAL",
  CUSTOM: "CUSTOM",
  UNCONFIRMED: "UNCONFIRMED",
} as const;
export type DesktopToolEndpointKind =
  (typeof DESKTOP_TOOL_ENDPOINT_KIND)[keyof typeof DESKTOP_TOOL_ENDPOINT_KIND];

export const DESKTOP_TOOL_ACTION_KIND = {
  CONNECT: "CONNECT",
  SWITCH: "SWITCH",
  DELETE: "DELETE",
  EDIT: "EDIT",
  OFFICIAL_LOGIN: "OFFICIAL_LOGIN",
  STANDALONE_WEB_SEARCH: "STANDALONE_WEB_SEARCH",
  WRITE_MODEL_CATALOG: "WRITE_MODEL_CATALOG",
  UNIFIED_HISTORY: "UNIFIED_HISTORY",
  OFFICIAL: "OFFICIAL",
} as const;
export type DesktopToolActionKind =
  (typeof DESKTOP_TOOL_ACTION_KIND)[keyof typeof DESKTOP_TOOL_ACTION_KIND];

export const DESKTOP_TOOL_OPERATION = {
  CONNECT: DESKTOP_TOOL_ACTION_KIND.CONNECT,
  RESTORE: "RESTORE",
  SWITCH: DESKTOP_TOOL_ACTION_KIND.SWITCH,
  EDIT: DESKTOP_TOOL_ACTION_KIND.EDIT,
  DELETE: DESKTOP_TOOL_ACTION_KIND.DELETE,
} as const;
export type DesktopToolOperation =
  (typeof DESKTOP_TOOL_OPERATION)[keyof typeof DESKTOP_TOOL_OPERATION];

export const DESKTOP_TOOL_EDITOR_ACTION = {
  READ: "READ",
  PARSE: "PARSE",
  PRESET1M: "PRESET1M",
} as const;
export type DesktopToolEditorAction =
  (typeof DESKTOP_TOOL_EDITOR_ACTION)[keyof typeof DESKTOP_TOOL_EDITOR_ACTION];

export const DESKTOP_TOOL_DOCUMENT = {
  PRIMARY: "PRIMARY",
} as const;
export type DesktopToolDocumentPrimary =
  (typeof DESKTOP_TOOL_DOCUMENT)[keyof typeof DESKTOP_TOOL_DOCUMENT];

export const DESKTOP_TOOL_LAUNCH_AGENT = {
  CODEX_APP: "CODEX_APP",
  CODEX_CLI: "CODEX_CLI",
  CLAUDE_CODE: "CLAUDE_CODE",
  CLAUDE_DESKTOP: "CLAUDE_DESKTOP",
} as const;
export type DesktopToolLaunchAgent =
  (typeof DESKTOP_TOOL_LAUNCH_AGENT)[keyof typeof DESKTOP_TOOL_LAUNCH_AGENT];

export const DESKTOP_TOOL_LAUNCH_STATUS = {
  LAUNCHED: "LAUNCHED",
  NOT_INSTALLED: "NOT_INSTALLED",
} as const;
export type DesktopToolLaunchStatus =
  (typeof DESKTOP_TOOL_LAUNCH_STATUS)[keyof typeof DESKTOP_TOOL_LAUNCH_STATUS];

export const BROWSER_FOLDER_SLOT = {
  CODEX: DESKTOP_TOOL.CODEX,
  CLAUDE: DESKTOP_TOOL.CLAUDE,
  CLAUDE_DESKTOP: DESKTOP_TOOL.CLAUDE_DESKTOP,
  CLAUDE_APP: "CLAUDE_APP",
} as const;
export type BrowserFolderSlot = (typeof BROWSER_FOLDER_SLOT)[keyof typeof BROWSER_FOLDER_SLOT];

export const CC_SWITCH_APP = {
  CLAUDE: "claude",
  CODEX: "codex",
} as const;
export type CcSwitchApp = (typeof CC_SWITCH_APP)[keyof typeof CC_SWITCH_APP];

export const PROVIDER_CODE = {
  OPENAI: "openai",
  ANTHROPIC: "anthropic",
  GOOGLE: "google",
  GEMINI: "gemini",
  ANTIGRAVITY: "antigravity",
  DEEPSEEK: "deepseek",
  KIRO: "kiro",
} as const;
export type ProviderCode = (typeof PROVIDER_CODE)[keyof typeof PROVIDER_CODE];

export const PROVIDER_CODE_ALIAS = {
  CLAUDE: "claude",
  CHATGPT: "chatgpt",
  KIRO_CPA: "kiro_cpa",
} as const;
export type ProviderCodeAlias = (typeof PROVIDER_CODE_ALIAS)[keyof typeof PROVIDER_CODE_ALIAS];

export const FILTER_ALL_VALUE = "all" as const;

export const AGENT_CONFIG_WASM_ACTION = {
  PROFILES: "profiles",
  MANAGE: "manage",
} as const;
export type AgentConfigWasmAction =
  (typeof AGENT_CONFIG_WASM_ACTION)[keyof typeof AGENT_CONFIG_WASM_ACTION];

export const AGENT_CONFIG_WASM_COMMAND_KIND = {
  PLAN: "plan",
  CATALOG: "catalog",
  EDITOR: "editor",
} as const;
export type AgentConfigWasmCommandKind =
  (typeof AGENT_CONFIG_WASM_COMMAND_KIND)[keyof typeof AGENT_CONFIG_WASM_COMMAND_KIND];

export const BROWSER_CONFIG_ERROR_CODE = {
  NO_CODEX_MODELS: "NoCodexModels",
} as const;
export type BrowserConfigErrorCode =
  (typeof BROWSER_CONFIG_ERROR_CODE)[keyof typeof BROWSER_CONFIG_ERROR_CODE];

export const CLIENT_PLATFORM_OS = {
  WINDOWS: "windows",
  MAC: "mac",
  LINUX: "linux",
  OTHER: "other",
} as const;
export type ClientPlatformOs = (typeof CLIENT_PLATFORM_OS)[keyof typeof CLIENT_PLATFORM_OS];

export const BROWSER_DIRECTORY_SUPPORT = {
  SUPPORTED: "supported",
  INSECURE: "insecure",
  UNSUPPORTED: "unsupported",
} as const;
export type BrowserDirectorySupport =
  (typeof BROWSER_DIRECTORY_SUPPORT)[keyof typeof BROWSER_DIRECTORY_SUPPORT];

export const CLAUDE_DESKTOP_FOLDER_NAME = {
  CONFIG_LIBRARY: "configLibrary",
  CLAUDE: "Claude",
  CLAUDE_3P: "Claude-3p",
} as const;
export type ClaudeDesktopFolderName =
  (typeof CLAUDE_DESKTOP_FOLDER_NAME)[keyof typeof CLAUDE_DESKTOP_FOLDER_NAME];

export const CPA_SIDECAR_ENDPOINT_PREFIX = "unix://cpa-sidecar/" as const;

export const DESKTOP_TOOL_SETTING_LABEL = {
  CONTEXT_WINDOW: "contextWindow",
  COMPACT_THRESHOLD: "compactThreshold",
  MODEL: "model",
  REASONING_EFFORT: "reasoningEffort",
  DISABLE_1M: "disable1m",
} as const;
export type DesktopToolSettingLabel =
  (typeof DESKTOP_TOOL_SETTING_LABEL)[keyof typeof DESKTOP_TOOL_SETTING_LABEL];

export const CPA_ALIGNMENT_KIND = {
  BLOCKED: "blocked",
  CHANGED: "changed",
  ALIGNED: "aligned",
  WAITING: "waiting",
  EMPTY: "empty",
} as const;
export type CpaAlignmentKind = (typeof CPA_ALIGNMENT_KIND)[keyof typeof CPA_ALIGNMENT_KIND];

export const TRUST_TAB = {
  RUNTIME: "runtime",
  HISTORY: "history",
} as const;
export type TrustTab = (typeof TRUST_TAB)[keyof typeof TRUST_TAB];

export const OUTBOUND_ALLOWLIST_FILTER = {
  ALL: "all",
  OFFICIAL: "official",
  CONFIRMED: "confirmed",
  PENDING: "pending",
} as const;
export type OutboundAllowlistFilter =
  (typeof OUTBOUND_ALLOWLIST_FILTER)[keyof typeof OUTBOUND_ALLOWLIST_FILTER];

export const USAGE_PAGE_TAB = {
  USAGE: "usage",
  DIAGNOSTICS: "diagnostics",
} as const;
export type UsagePageTab = (typeof USAGE_PAGE_TAB)[keyof typeof USAGE_PAGE_TAB];

export const USAGE_DETAIL_TAB = {
  OVERVIEW: "overview",
  TOKENS: "tokens",
  ROUTES: "routes",
  MODERATION: "moderation",
  RECEIPT: "receipt",
} as const;
export type UsageDetailTab = (typeof USAGE_DETAIL_TAB)[keyof typeof USAGE_DETAIL_TAB];

export const USAGE_TIME_RANGE = {
  TODAY: "today",
  HOURS_24: "24",
  DAYS_7: "168",
  DAYS_30: "720",
  ALL: "all",
  CUSTOM: "custom",
} as const;
export type UsageTimeRange = (typeof USAGE_TIME_RANGE)[keyof typeof USAGE_TIME_RANGE];

export const WORKSPACE_MODEL_KIND_FILTER = {
  ALL: "all",
  TEXT: "text",
  IMAGE: "image",
  AUDIO: "audio",
} as const;
export type WorkspaceModelKindFilter =
  (typeof WORKSPACE_MODEL_KIND_FILTER)[keyof typeof WORKSPACE_MODEL_KIND_FILTER];

export const CLIENT_SECTION = {
  PLATFORM_ROUTING: "platformRouting",
  REQUESTS: "requests",
  TRUST: "trust",
  OUTBOUND_ALLOWLIST: "outboundAllowlist",
  AGENTS: "agents",
} as const;
export type ClientSection = (typeof CLIENT_SECTION)[keyof typeof CLIENT_SECTION];

export const FOLDER_ACTION = {
  CHOOSE: "choose",
  RENEW: "renew",
  UNLINK: "unlink",
} as const;
export type FolderAction = (typeof FOLDER_ACTION)[keyof typeof FOLDER_ACTION];

export const CLIENT_CONTENT_LINK_ID = {
  DOCS: "docs",
} as const;
export type ClientContentLinkId =
  (typeof CLIENT_CONTENT_LINK_ID)[keyof typeof CLIENT_CONTENT_LINK_ID];
