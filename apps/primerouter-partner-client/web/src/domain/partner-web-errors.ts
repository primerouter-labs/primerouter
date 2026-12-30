import { PartnerWebApiError, type PartnerLlmAccountLifecycleView } from "../api";
import type { Translate } from "./llm-provider";
import i18n from "../i18n";
import { failureMessage, isFailureRecord, errorMessage, errorCodeMessage, matchesErrorIdentity, type ErrorParameters, type FailureRecord, type RemoteErrorIdentity } from "../i18n/generated/resolve-error";
import { BizCodes } from "../i18n/generated/biz-codes";
import {
  ACCOUNT_SERVING_REASON_CODE,
  ApiErrorCode,
  PartnerWebErrorCode,
  type AccountServingReasonCode,
} from "../constants/error-codes";

export function displayApiErrorMessage(error: unknown) {
  if (error instanceof PartnerWebApiError) return failureChainMessage(error.failure, error.remoteError);
  if (isFailureRecord(error)) return failureChainMessage(error);
  console.error("Partner Client operation failed", error);
  return failureMessage(i18n.resolvedLanguage, undefined);
}

const TRANSPARENT_WRAPPER_BIZ_CODES = new Set<number>([
  BizCodes.PARTNER_CLIENT_RELAY_REMOTE_REQUEST_REJECTED,
  BizCodes.PARTNER_CLIENT_API_KEY_UNAUTHORIZED
]);

function resolveFailureText(record: FailureRecord): string {
  const translated = tryFailureMessage(record)
    ?? (record.identity.errorCode ? tryDisplayErrorCode(record.identity.errorCode) : null);
  if (translated) return translated;
  const raw = record.identity.message?.trim();
  return raw || failureMessage(i18n.resolvedLanguage, record);
}

function failureChainMessage(failure: FailureRecord, remoteError?: RemoteErrorIdentity) {
  const concrete = new Set<string>();
  const appendConcrete = (record: FailureRecord) => {
    if (!TRANSPARENT_WRAPPER_BIZ_CODES.has(record.identity.bizCode)) {
      concrete.add(resolveFailureText(record));
    }
    record.causes?.forEach(appendConcrete);
  };
  appendConcrete(failure);
  if (remoteError && !TRANSPARENT_WRAPPER_BIZ_CODES.has(remoteError.bizCode)) {
    concrete.add(resolveFailureText({ identity: remoteError }));
  }
  if (concrete.size > 0) return [...concrete].join("\n");
  return resolveFailureText(failure);
}

export function tryDisplayErrorIdentity(identity: { errorCode?: string | null; bizCode?: number | null; params?: ErrorParameters }): string | null {
  if (identity.bizCode != null) {
    if (identity.errorCode && !matchesErrorIdentity(identity.bizCode, identity.errorCode)) return null;
    return errorMessage(i18n.resolvedLanguage, identity.bizCode, identity.params) ?? null;
  }
  return identity.errorCode ? tryDisplayErrorCode(identity.errorCode) : null;
}

export function tryDisplayErrorCode(errorCode: string): string | null {
  const trimmed = errorCode.trim();
  if (!trimmed) return null;
  const translated = errorCodeMessage(i18n.resolvedLanguage, trimmed);
  if (translated) return translated;
  const key = servingReasonMessageKey(trimmed);
  return key ? i18n.t(key) : null;
}

export function tryFailureMessage(record: FailureRecord | null | undefined): string | null {
  if (!record?.identity) return null;
  const { bizCode, errorCode } = record.identity;
  if (errorCode && !matchesErrorIdentity(bizCode, errorCode)) return null;
  return errorMessage(i18n.resolvedLanguage, bizCode, record.params) ?? null;
}

export function displayErrorIdentity(identity: { errorCode?: string | null; bizCode?: number | null; params?: ErrorParameters }) {
  return tryDisplayErrorIdentity(identity) ?? failureMessage(i18n.resolvedLanguage, undefined);
}

export function displayErrorCode(errorCode: string) {
  return tryDisplayErrorCode(errorCode) ?? failureMessage(i18n.resolvedLanguage, undefined);
}

export function isSessionAuthFailure(error: unknown) {
  if (!(error instanceof PartnerWebApiError)) return false;
  if (error.errorCode === PartnerWebErrorCode.PARTNER_WEB_API_KEY_INVALID
    || SESSION_AUTH_BIZ_CODES.has(error.bizCode)) {
    return true;
  }
  const remote = error.remoteError;
  return remote != null && SESSION_AUTH_BIZ_CODES.has(remote.bizCode);
}

const SESSION_AUTH_BIZ_CODES = new Set<number>([
  BizCodes.USER_ACCOUNT_DISABLED,
  BizCodes.API_KEY_NOT_FOUND,
  BizCodes.API_KEY_INACTIVE,
  BizCodes.API_KEY_EXPIRED,
  BizCodes.PARTNER_API_KEY_NOT_FOUND,
  BizCodes.PARTNER_API_KEY_REVOKED,
  BizCodes.PARTNER_CLIENT_API_KEY_MISSING,
  BizCodes.PARTNER_CLIENT_API_KEY_UNAUTHORIZED,
  BizCodes.PARTNER_CLIENT_API_KEY_NOT_FOUND,
  BizCodes.PARTNER_CLIENT_API_KEY_DISABLED,
  BizCodes.PARTNER_CLIENT_WEB_SESSION_MISSING,
  BizCodes.PARTNER_CLIENT_WEB_SESSION_EXPIRED
]);

export function lifecycleReasonText(row: PartnerLlmAccountLifecycleView, t: Translate) {
  if (!row.summary.message) return null;
  const key = servingReasonMessageKey(row.summary.code);
  return key ? t(key) : errorCodeMessage(i18n.resolvedLanguage, row.summary.code) ?? null;
}

function servingReasonMessageKey(code: string): string | undefined {
  return PARTNER_SERVING_REASON_MESSAGE_KEYS[code as AccountServingReasonCode | ApiErrorCode];
}

const PARTNER_SERVING_REASON_MESSAGE_KEYS: Partial<Record<AccountServingReasonCode | ApiErrorCode, string>> = {
  [ApiErrorCode.PARTNER_ACCOUNT_MINIMUM_ONLINE_PERIOD_ACTIVE]: `apiErrors:${BizCodes.PARTNER_ACCOUNT_MINIMUM_ONLINE_PERIOD_ACTIVE}`,
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_REGISTRATION_INACTIVE]: "accounts:servingReasonRegistrationInactive",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_AUTH_CHECK_PENDING]: "accounts:servingReasonAuthPending",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_ACCESS_TOKEN_REFRESHING]: "accounts:errorReasonAccessTokenRefresh",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_LOCAL_LOGIN_EXPIRED]: "accounts:localLogin.states.expired",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_AUTH_ERROR_IDENTITY_MISSING]: "accounts:authorizationUnavailableDescription",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_ACCESS_ERROR_IDENTITY_MISSING]: "accounts:authorizationUnavailableDescription",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_ROUTING_POLICY_DISABLED]: "accounts:servingReasonRoutingDisabled",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CREDENTIAL_BINDING_PENDING]: "accounts:servingReasonBindingPending",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CREDENTIAL_BINDING_MISSING]: "accounts:servingReasonBindingUnavailable",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CREDENTIAL_BINDING_NOT_LOADED]: "accounts:servingReasonBindingUnavailable",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_PROBE_PENDING]: "accounts:servingReasonProbePending",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_PROBE_RUNNING]: "accounts:servingReasonProbePending",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_PROBE_ERROR_IDENTITY_MISSING]: "accounts:errorReasonUpstreamIdentityMissing",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_QUOTA_EXHAUSTED]: "accounts:errorReasonQuota",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_RATE_LIMITED]: "accounts:errorReasonRateLimit",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CIRCUIT_OPEN]: "accounts:servingReasonCircuitOpen",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_QUOTA_ERROR_IDENTITY_MISSING]: "accounts:errorReasonQuota",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_RATE_LIMIT_ERROR_IDENTITY_MISSING]: "accounts:errorReasonRateLimit",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CIRCUIT_ERROR_IDENTITY_MISSING]: "accounts:errorReasonUpstreamIdentityMissing",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CIRCUIT_OBSERVING]: "accounts:servingReasonCircuitObserving",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_ROUTE_SCOPE_UNASSIGNED]: "accounts:servingReasonRouteUnassigned",
  [ACCOUNT_SERVING_REASON_CODE.PARTNER_CLIENT_ACCOUNT_COMMAND_SUPERSEDED]: "primerouter:partnerClient.credentialOperationSuperseded",
  [ACCOUNT_SERVING_REASON_CODE.ATTESTED_WORKER_CHATGPT_SUBSCRIPTION_ACCOUNT_ID_MISSING]: "accounts:errorReasonAccountIdMissing",
};
