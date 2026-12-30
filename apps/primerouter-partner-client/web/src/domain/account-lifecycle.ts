import type {
  OAuthAccountView,
  PartnerLlmAccountLifecycleView,
  PartnerLlmAccountQuotaWindowCreditBucket,
  PartnerLlmAccountQuotaWindowDetail,
  PartnerLlmAccountStatusSnapshotView,
  PartnerLlmAccountSubscriptionQuotaWindowStatusView
} from "../api";
import { type Translate } from "./llm-provider";
import { formatLocaleDateTime, formatLocaleNumber } from "../i18n/format";
import { displayErrorCode } from "./partner-web-errors";
import {
  ACCOUNT_MAINTENANCE_PROBE_STATUS,
  ACCOUNT_PROBLEM_KIND,
  ACCOUNT_PURPOSE,
  ACCOUNT_RECOVERY,
  ACCOUNT_TIER,
  AUTHORIZATION_STATE,
  AVAILABILITY_STATE,
  CONCURRENCY_STATE,
  CREDENTIAL_AUTH_MODE,
  CREDENTIAL_KIND,
  CREDENTIAL_STATE,
  DEPLOYMENT_STATE,
  LIFECYCLE_ROW_INTENT,
  LIFECYCLE_SUMMARY_PHASE,
  OAUTH_REFRESHABLE_AUTH_MODES,
  PARTNER_ACCOUNT_CIRCUIT_STATE,
  PARTNER_ACCOUNT_KEY_TYPE,
  QUOTA_DETAIL_UNIT,
  QUOTA_STATE,
  QUOTA_WINDOW_OBSERVATION_STATUS,
  QUOTA_WINDOW_SCOPE_TYPE,
  RATE_LIMIT_STATE,
  REFRESH_OWNER,
  REGISTRATION_STATE,
  WORKER_CREDENTIAL_LOAD_STATE,
  WORKER_CREDENTIAL_STATUS,
  WORKER_RUNTIME_STATE,
  type AccountRecovery,
  type AccountTier,
  type WorkerCredentialLoadState,
} from "../constants/domain";
import { ApiErrorCode } from "../constants/error-codes";
import { BizCodes } from "../i18n/generated/biz-codes";

export type AccountActionRecommendation = {
  tone: "neutral" | "success" | "warning" | "danger";
  title: string;
  description: string;
};

export type WorkerCredentialLoadStatus = {
  state: WorkerCredentialLoadState;
  tone: "neutral" | "success" | "warning" | "danger";
  label: string;
};

export function accountDisplayName(account: OAuthAccountView) {
  return account.label || account.email || account.accountId || account.accountKey;
}

export function lifecycleTone(row: PartnerLlmAccountLifecycleView) {
  switch (row.summary.phase) {
    case LIFECYCLE_SUMMARY_PHASE.READY:
      return "success" as const;
    case LIFECYCLE_SUMMARY_PHASE.ACTION_REQUIRED:
    case LIFECYCLE_SUMMARY_PHASE.BLOCKED:
      return "danger" as const;
    case LIFECYCLE_SUMMARY_PHASE.LOCAL_ONLY:
      return "neutral" as const;
    default:
      return "warning" as const;
  }
}

export function servingTone(row: PartnerLlmAccountLifecycleView) {
  switch (row.availability.state) {
    case AVAILABILITY_STATE.READY:
      return "success" as const;
    case AVAILABILITY_STATE.BLOCKED:
      return "danger" as const;
    case AVAILABILITY_STATE.UNREGISTERED:
      return "neutral" as const;
    default:
      return "warning" as const;
  }
}

export function servingLabel(row: PartnerLlmAccountLifecycleView, t: Translate) {
  if (row.availability.state === AVAILABILITY_STATE.UNREGISTERED) return t("accounts:routingUnregistered");
  if (row.availability.state === AVAILABILITY_STATE.PENDING) {
    return t((row.remote?.accountPurpose ?? row.local?.accountPurpose) === ACCOUNT_PURPOSE.MODERATION
      ? "accounts:moderationPending" : "accounts:routingPending");
  }
  if ((row.remote?.accountPurpose ?? row.local?.accountPurpose) === ACCOUNT_PURPOSE.MODERATION) {
    return t(row.availability.state === AVAILABILITY_STATE.READY ? "accounts:moderationAvailable" : "accounts:moderationUnavailable");
  }
  return t(row.availability.state === AVAILABILITY_STATE.READY ? "accounts:routingReady" : "accounts:routingBlocked");
}

export function requiresRelayRegistration(row: PartnerLlmAccountLifecycleView) {
  return row.intent === LIFECYCLE_ROW_INTENT.ACTIVE && row.registration.state === REGISTRATION_STATE.UNREGISTERED;
}

export function accountActionRecommendation(
  row: PartnerLlmAccountLifecycleView,
  t: Translate
): AccountActionRecommendation {
  if (row.local?.refreshOwner === REFRESH_OWNER.OFFICIAL_CLIENT && row.credential.state === CREDENTIAL_STATE.REAUTHORIZATION_REQUIRED) {
    return { tone: "warning", title: t("accounts:localLogin.states.expired"), description: t("accounts:localLogin.description") };
  }
  const combinedReasons = [
    ...row.authorization.reasons,
    ...(row.remote?.serving.blockers ?? [])
  ];
  const hasIdentityVerificationBlock = combinedReasons.some((reason) =>
    reason.evidence?.kind === ACCOUNT_PROBLEM_KIND.IDENTITY_VERIFICATION
    || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_IDENTITY_VERIFICATION_REQUIRED
    || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_CLAUDE_IDENTITY_VERIFICATION_REQUIRED
  );
  const hasTosViolationBlock = combinedReasons.some((reason) =>
    reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION
    || reason.evidence?.errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION
    || reason.evidence?.bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION
  );
  const hasAccountAccessBlock = row.authorization.state === AUTHORIZATION_STATE.ACCESS_BLOCKED
    || combinedReasons.some((reason) =>
      reason.evidence?.kind === ACCOUNT_PROBLEM_KIND.ACCESS
      || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION
      || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_WORKSPACE_DEACTIVATED
      || reason.code === ApiErrorCode.ATTESTED_WORKER_OAUTH_REFRESH_ACCOUNT_ON_HOLD
      || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED
      || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED
      || reason.code === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED
      || reason.code === ApiErrorCode.PARTNER_CLIENT_OAUTH_PROVIDER_ACCESS_RESTRICTED
    );
  const accessRecoveryDescription = hasIdentityVerificationBlock
    ? t("accounts:actionRecoverIdentityVerification")
    : hasTosViolationBlock
      ? t("accounts:actionRecoverTosViolation")
      : hasAccountAccessBlock
        ? t("accounts:actionRecoverAccountAccess")
        : null;
  const recoveryDescriptions: Record<AccountRecovery, string> = {
    [ACCOUNT_RECOVERY.REAUTHORIZE]: isApiKeyLifecycleAccount(row)
      ? t("accounts:actionReplaceCredential")
      : t("accounts:actionReauthorizeOAuth"),
    [ACCOUNT_RECOVERY.REPLACE_CREDENTIAL]: t("accounts:actionReplaceCredential"),
    [ACCOUNT_RECOVERY.WORKER_ONLINE]: t("accounts:actionCheckRuntime"),
    [ACCOUNT_RECOVERY.RUNTIME_SESSION]: t("accounts:accountCommandRecovery.runtimeSession"),
    [ACCOUNT_RECOVERY.POLICY_CHANGE]: t("accounts:actionReviewPolicy"),
    [ACCOUNT_RECOVERY.PARTNER_AUTHENTICATION]: t("accounts:accountCommandRecovery.partnerAuthentication"),
    [ACCOUNT_RECOVERY.CLIENT_UPDATE]: t("accounts:accountCommandRecovery.clientUpdate"),
    [ACCOUNT_RECOVERY.OPERATOR_INTERVENTION]: accessRecoveryDescription ?? row.summary.message ?? t("accounts:actionCheckRuntime"),
    [ACCOUNT_RECOVERY.TIMER]: t("accounts:actionWaitRateLimit"),
    [ACCOUNT_RECOVERY.RELAY_RECONCILIATION]: t("accounts:actionUploadCredential"),
    [ACCOUNT_RECOVERY.NONE]: accessRecoveryDescription
      ?? (isApiKeyLifecycleAccount(row) && row.quota.state === QUOTA_STATE.EXHAUSTED
        ? t("accounts:actionRecoverBillingQuota")
        : row.availability.state === AVAILABILITY_STATE.READY ? t("accounts:actionHealthy") : t("accounts:actionUploadCredential"))
  };
  const description = recoveryDescriptions[row.summary.recovery];
  return {
    tone: lifecycleTone(row),
    title: t("accounts:actionRecommended"),
    description
  };
}

export function hasAuthProblem(row: PartnerLlmAccountLifecycleView) {
  return row.authorization.state === AUTHORIZATION_STATE.AUTH_ERROR
    || row.authorization.state === AUTHORIZATION_STATE.ACCESS_BLOCKED;
}

export function canRecheckRemoteAccount(
  row: PartnerLlmAccountLifecycleView,
  authenticated: boolean,
  busy: boolean
) {
  return Boolean(
    authenticated
    && !busy
    && row.actions.recheck
  );
}

export function authorizationErrorCode(row: PartnerLlmAccountLifecycleView) {
  return row.authorization.reasonCode;
}

export function remoteCredentialStatusApplies(row: PartnerLlmAccountLifecycleView) {
  // These observations describe Relay's active credential, independently of local target revisions.
  return row.remote != null;
}

export function isAccountUploadEligible(row: PartnerLlmAccountLifecycleView) {
  return row.actions.upload;
}

export function effectiveAuthStatus(row: PartnerLlmAccountLifecycleView) {
  return row.authorization.state;
}

export function workerRuntimeStatus(row: PartnerLlmAccountLifecycleView, t: Translate): {
  tone: "neutral" | "success" | "warning" | "danger";
  label: string;
  detail?: string;
} {
  switch (row.workerRuntime?.state) {
    case WORKER_RUNTIME_STATE.ONLINE: return { tone: "success", label: t("accounts:workerRuntimeOnline") };
    case WORKER_RUNTIME_STATE.OFFLINE: return {
      tone: row.remote?.boundWorkerRetired ? "warning" : "danger",
      label: t(row.remote?.boundWorkerRetired ? "accounts:boundWorkerRetired" : "accounts:workerRuntimeOffline")
    };
    case WORKER_RUNTIME_STATE.GENERATION_STALE: return {
      tone: "success",
      label: t("accounts:workerRuntimeOnline"),
      detail: t("accounts:workerRuntimeGenerationStale")
    };
    default: return { tone: "neutral", label: t("accounts:workerRuntimeUnknown") };
  }
}

export function workerCredentialLoadStatus(
  row: PartnerLlmAccountLifecycleView,
  t: Translate
): WorkerCredentialLoadStatus {
  // Relay's loading observation and this Client's desired deployment are independent.
  if (!row.remote) return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.NOT_DEPLOYED, "neutral", t("accounts:workerLoadNotDeployed"));
  const state = row.remote.workerCredentialStatus;
  if (!row.remote.workerDeploymentEnabled) {
    return state === WORKER_CREDENTIAL_STATUS.DELETE_PENDING
      ? workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.DELETING, "warning", t("accounts:workerUnloadPending"))
      : workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.REMOVED, "neutral", t("accounts:workerManuallyOffline"));
  }
  switch (state) {
    case WORKER_CREDENTIAL_STATUS.LOADED: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.LOADED, "success", t("accounts:workerLoadLoaded"));
    case WORKER_CREDENTIAL_STATUS.UNCONFIRMED: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.UNCONFIRMED, "neutral", t("accounts:workerLoadUnconfirmed"));
    case WORKER_CREDENTIAL_STATUS.REMOVED: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.REMOVED, "neutral", t("accounts:workerLoadRemoved"));
    case WORKER_CREDENTIAL_STATUS.DELETE_PENDING: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.DELETING, "warning", t("accounts:workerLoadDeleting"));
    case WORKER_CREDENTIAL_STATUS.SUPERSEDED: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.SUPERSEDED, "warning", t("accounts:workerLoadSuperseded"));
    case WORKER_CREDENTIAL_STATUS.PENDING: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.PENDING, "warning", t("accounts:workerLoadPending"));
    case WORKER_CREDENTIAL_STATUS.MISSING: return workerLoadStatus(WORKER_CREDENTIAL_LOAD_STATE.MISSING, "neutral", t("accounts:workerLoadMissing"));
  }
}

export function deploymentSynchronizationLabel(row: PartnerLlmAccountLifecycleView, t: Translate) {
  return t(`accounts:deploymentStates.${row.deployment.state}`);
}

export function lifecyclePhaseLabel(row: PartnerLlmAccountLifecycleView, t: Translate) {
  return row.summary.phase === LIFECYCLE_SUMMARY_PHASE.READY
    ? servingLabel(row, t)
    : t(`accounts:lifecyclePhases.${row.summary.phase}`);
}

function workerLoadStatus(
  state: WorkerCredentialLoadStatus["state"],
  tone: WorkerCredentialLoadStatus["tone"],
  label: string
): WorkerCredentialLoadStatus {
  return { state, tone, label };
}

export function isAwaitingInitialStatusCheck(row: PartnerLlmAccountLifecycleView) {
  if (row.deployment.state !== DEPLOYMENT_STATE.LOADED
    || row.authorization.observedAt || row.quota.observedAt) {
    return false;
  }
  return row.authorization.state === AUTHORIZATION_STATE.PENDING_CHECK
    && row.quota.state === QUOTA_STATE.PENDING_CHECK;
}

export function hasHealthCircuitProblem(row: PartnerLlmAccountLifecycleView) {
  return remoteCredentialStatusApplies(row) && row.remote?.circuit.state === PARTNER_ACCOUNT_CIRCUIT_STATE.OPEN;
}

export function hasProbeFailure(row: PartnerLlmAccountLifecycleView) {
  return remoteCredentialStatusApplies(row)
    && row.remote?.maintenance?.probeStatus === ACCOUNT_MAINTENANCE_PROBE_STATUS.FAILED;
}

export function hasPendingProbe(row: PartnerLlmAccountLifecycleView) {
  if (!remoteCredentialStatusApplies(row)) {
    return false;
  }
  const maintenance = row.remote?.maintenance;
  return Boolean(
    maintenance &&
    (maintenance.probeStatus === ACCOUNT_MAINTENANCE_PROBE_STATUS.RUNNING ||
      (maintenance.probeStatus === ACCOUNT_MAINTENANCE_PROBE_STATUS.READY && !maintenance.lastProbeAt))
  );
}

export function hasQualityStatusProblem(row: PartnerLlmAccountLifecycleView) {
  return [
    row.authorization.state,
    row.quota.state,
    row.rateLimit.state,
    row.concurrency.state
  ].some((value) => value && value !== AUTHORIZATION_STATE.OK && value !== AUTHORIZATION_STATE.PENDING_CHECK);
}

export function quotaWindowText(
  used: string | number | null,
  remaining: string | number | null,
  resetAt: string | null,
  t: Translate
) {
  const parts: string[] = [];
  if (used != null) {
    parts.push(t("accounts:usedPercent", { percent: formatPercentValue(used) }));
  }
  if (remaining != null) {
    parts.push(t("accounts:remainingPercent", { percent: formatPercentValue(remaining) }));
  }
  if (resetAt) {
    parts.push(t("accounts:resetAt", { time: formatIsoTime(resetAt) }));
  }
  return parts.length ? parts.join(" · ") : "-";
}

export function quotaWindowsWithRemaining(
  status: PartnerLlmAccountStatusSnapshotView,
  credentialAuthMode: string,
) {
  const windows = status.quotaWindows.filter(hasRemainingPercent);
  if (credentialAuthMode !== CREDENTIAL_AUTH_MODE.ANTIGRAVITY_OAUTH) return windows;
  return windows.filter(window => window.scopeType === QUOTA_WINDOW_SCOPE_TYPE.MODEL_GROUP).sort((left, right) =>
    (left.upstreamLimitGroup ?? "").localeCompare(right.upstreamLimitGroup ?? "")
    || (right.upstreamWindowMinutes ?? right.durationMinutes ?? 0)
      - (left.upstreamWindowMinutes ?? left.durationMinutes ?? 0)
  );
}

export function quotaWindowsWithData(status: PartnerLlmAccountStatusSnapshotView) {
  return status.quotaWindows.filter((window) =>
    window.usedPercent != null ||
    window.remainingPercent != null ||
    window.resetAt != null ||
    window.status != null ||
    window.thresholdExceeded != null ||
    window.quotaDetail != null
  );
}

export function formatCreditAmount(value: number) {
  if (!Number.isFinite(value)) {
    return "-";
  }
  const rounded = Math.round(value * 100) / 100;
  return (Object.is(rounded, -0) ? 0 : rounded).toString();
}

export function quotaCreditsSummary(
  detail: PartnerLlmAccountQuotaWindowDetail | null | undefined,
  t: Translate
) {
  if (
    detail?.unit !== QUOTA_DETAIL_UNIT.CREDITS
    || typeof detail.used !== "number"
    || !Number.isFinite(detail.used)
    || typeof detail.limit !== "number"
    || !Number.isFinite(detail.limit)
  ) {
    return null;
  }
  return t("accounts:quotaCreditsUsage", {
    used: formatCreditAmount(detail.used),
    limit: formatCreditAmount(detail.limit)
  });
}

function formatCreditBucketExpiry(
  bucket: PartnerLlmAccountQuotaWindowCreditBucket,
  t: Translate
) {
  if (typeof bucket.expires_at !== "number" || !Number.isFinite(bucket.expires_at) || bucket.expires_at <= 0) {
    return null;
  }
  return t("accounts:benefitsExpires", { time: formatUnixTime(bucket.expires_at) });
}

function isValidCreditBucket(
  bucket: PartnerLlmAccountQuotaWindowCreditBucket | null | undefined
): bucket is PartnerLlmAccountQuotaWindowCreditBucket {
  return Boolean(
    bucket
    && typeof bucket.used === "number"
    && Number.isFinite(bucket.used)
    && typeof bucket.limit === "number"
    && Number.isFinite(bucket.limit)
  );
}

export function quotaCreditsBreakdown(
  detail: PartnerLlmAccountQuotaWindowDetail | null | undefined,
  t: Translate
): string[] {
  if (detail?.unit !== QUOTA_DETAIL_UNIT.CREDITS) {
    return [];
  }
  const lines: string[] = [];
  if (isValidCreditBucket(detail.base) && (detail.base.limit > 0 || detail.base.used > 0)) {
    const baseText = t("accounts:quotaCreditsBase", {
      used: formatCreditAmount(detail.base.used),
      limit: formatCreditAmount(detail.base.limit)
    });
    const expiry = formatCreditBucketExpiry(detail.base, t);
    lines.push(expiry ? `${baseText} · ${expiry}` : baseText);
  }
  if (isValidCreditBucket(detail.free_trial)) {
    const trialText = t("accounts:quotaCreditsFreeTrial", {
      used: formatCreditAmount(detail.free_trial.used),
      limit: formatCreditAmount(detail.free_trial.limit)
    });
    const expiry = formatCreditBucketExpiry(detail.free_trial, t);
    lines.push(expiry ? `${trialText} · ${expiry}` : trialText);
  }
  if (Array.isArray(detail.bonuses)) {
    for (const bonus of detail.bonuses) {
      if (!isValidCreditBucket(bonus)) {
        continue;
      }
      const name = bonus.display_name?.trim();
      const bonusText = name
        ? t("accounts:quotaCreditsBonusNamed", {
            name,
            used: formatCreditAmount(bonus.used),
            limit: formatCreditAmount(bonus.limit)
          })
        : t("accounts:quotaCreditsBonus", {
            used: formatCreditAmount(bonus.used),
            limit: formatCreditAmount(bonus.limit)
          });
      const expiry = formatCreditBucketExpiry(bonus, t);
      lines.push(expiry ? `${bonusText} · ${expiry}` : bonusText);
    }
  }
  return lines;
}

export function quotaRoutingBlockReason(
  row: PartnerLlmAccountLifecycleView,
  t: Translate
) {
  if (!remoteCredentialStatusApplies(row)) {
    return null;
  }
  const status = row.remote?.statusSnapshot;
  if (!status || status.quotaStatus !== QUOTA_STATE.EXHAUSTED) {
    return null;
  }
  if (isApiKeyLifecycleAccount(row)) return t("accounts:actionRecoverBillingQuota");
  const blockedWindow = status.quotaWindows.find((window) => {
    if (window.scopeType !== QUOTA_WINDOW_SCOPE_TYPE.ACCOUNT) {
      return false;
    }
    const remainingPercent = percentNumber(window.remainingPercent);
    const reservePercent = percentNumber(window.reservePercent);
    return window.status === QUOTA_WINDOW_OBSERVATION_STATUS.EXHAUSTED
      || window.thresholdExceeded === true
      || (remainingPercent != null && remainingPercent <= 0)
      || (remainingPercent != null && reservePercent != null && remainingPercent <= reservePercent);
  });
  if (!blockedWindow) {
    return quotaResetRecommendation(status, t);
  }

  const values = {
    window: quotaWindowLabel(blockedWindow, t),
    remaining: formatPercentValue(blockedWindow.remainingPercent ?? 0),
    reserve: blockedWindow.reservePercent == null
      ? null
      : formatPercentValue(blockedWindow.reservePercent),
    time: blockedWindow.resetAt ? formatIsoTime(blockedWindow.resetAt) : null
  };
  if (values.reserve && values.time) {
    return t("accounts:routingReasonQuotaGuardrailWithReset", values);
  }
  if (values.reserve) {
    return t("accounts:routingReasonQuotaGuardrail", values);
  }
  if (values.time) {
    return t("accounts:routingReasonQuotaExhaustedWithReset", values);
  }
  return t("accounts:routingReasonQuotaExhausted", values);
}

export function quotaWindowLabel(
  window: PartnerLlmAccountStatusSnapshotView["quotaWindows"][number],
  t: Translate
) {
  let windowLabel: string;
  switch (window.upstreamWindowMinutes ?? window.durationMinutes) {
    case 300:
      windowLabel = t("accounts:quotaWindow5Hours");
      break;
    case 10_080:
      windowLabel = t(window.scopeType === QUOTA_WINDOW_SCOPE_TYPE.MODEL_GROUP ? "accounts:quotaWindowWeekly" : "accounts:quotaWindow7Days");
      break;
    case 43_200:
      windowLabel = t("accounts:quotaWindow30Days");
      break;
    default:
      windowLabel = window.displayName || window.windowCode;
      break;
  }
  return [
    window.scopeModelName || window.scopeModelId,
    window.scopeSurface,
    windowLabel
  ].filter(Boolean).join(" · ");
}

function hasRemainingPercent(
  window: PartnerLlmAccountSubscriptionQuotaWindowStatusView
): window is PartnerLlmAccountSubscriptionQuotaWindowStatusView & { remainingPercent: string | number } {
  return window.remainingPercent != null;
}

export function formatPercentValue(value: string | number) {
  const numberValue = Number(value);
  if (!Number.isFinite(numberValue)) {
    return `${value}%`;
  }
  return `${numberValue.toFixed(numberValue >= 10 ? 0 : 1)}%`;
}

export function formatInteger(value: number) {
  return Number.isFinite(value) ? formatLocaleNumber(value) : "-";
}

export function percentNumber(value: string | number | null | undefined) {
  if (value == null || value === "") {
    return null;
  }
  const numberValue = Number(value);
  return Number.isFinite(numberValue) ? numberValue : null;
}

export function formatOptionalPercent(value: string | number | null, t: Translate) {
  return value == null ? t("accounts:noLimit") : formatPercentValue(value);
}

export function formatScore(value: string | number) {
  const numberValue = Number(value);
  if (!Number.isFinite(numberValue)) {
    return String(value);
  }
  return numberValue.toFixed(1);
}

export function statusValueTone(value: string) {
  if (value === AUTHORIZATION_STATE.OK) {
    return "success" as const;
  }
  if (!value || value === AUTHORIZATION_STATE.PENDING_CHECK || value === QUOTA_STATE.NOT_APPLICABLE) {
    return "neutral" as const;
  }
  if (value === QUOTA_STATE.UNAVAILABLE) {
    return "danger" as const;
  }
  if (value === RATE_LIMIT_STATE.RATE_LIMITED || value === CONCURRENCY_STATE.LIMITED || value === AUTHORIZATION_STATE.REFRESHING) {
    return "warning" as const;
  }
  return "danger" as const;
}

export function accountStatusValueLabel(value: string, t: Translate, _awaitingInitialCheck = false) {
  switch (value) {
    case AUTHORIZATION_STATE.OK:
      return t("accounts:statusOk");
    case AUTHORIZATION_STATE.REFRESHING:
      return t("accounts:statusRefreshing");
    case AUTHORIZATION_STATE.ACCESS_BLOCKED:
      return t("accounts:statusAccessBlocked");
    case AUTHORIZATION_STATE.AUTH_ERROR:
      return t("accounts:statusAuthError");
    case QUOTA_STATE.EXHAUSTED:
      return t("accounts:statusExhausted");
    case RATE_LIMIT_STATE.RATE_LIMITED:
      return t("accounts:statusRateLimited");
    case CONCURRENCY_STATE.LIMITED:
      return t("accounts:statusLimited");
    case QUOTA_STATE.UNAVAILABLE:
      return t("accounts:quotaUnavailable");
    case AUTHORIZATION_STATE.PENDING_CHECK:
    case "":
      return t("accounts:statusPendingCheck");
    case QUOTA_STATE.NOT_APPLICABLE:
      return t("accounts:statusNotApplicable");
    default:
      return t("accounts:statusInvalid");
  }
}

export function errorCodeLabel(value: string, t: Translate) {
  return displayErrorCode(value);
}

export function probeStatusLabel(value: string, t: Translate) {
  switch (value) {
    case ACCOUNT_MAINTENANCE_PROBE_STATUS.READY:
      return t("accounts:probeReady");
    case ACCOUNT_MAINTENANCE_PROBE_STATUS.RUNNING:
      return t("accounts:probeRunning");
    case ACCOUNT_MAINTENANCE_PROBE_STATUS.FAILED:
      return t("accounts:probeFailed");
    default:
      return t("accounts:statusInvalid");
  }
}

export function probeStatusLabelForRow(row: PartnerLlmAccountLifecycleView, t: Translate) {
  if (!remoteCredentialStatusApplies(row)) {
    return t("accounts:statusPendingCheck");
  }
  return probeStatusLabel(row.remote?.maintenance?.probeStatus ?? "", t);
}

export function lifecycleUpdatedLabel(row: PartnerLlmAccountLifecycleView) {
  if (row.remote?.updatedAt) {
    return formatIsoTime(row.remote.updatedAt);
  }
  if (row.local?.updatedAtUnix) {
    return formatUnixTime(row.local.updatedAtUnix);
  }
  return "-";
}

export function lifecycleSearchText(row: PartnerLlmAccountLifecycleView) {
  return [
    row.lifecycleKey,
    row.displayName,
    row.llmProviderCode,
    row.upstreamAccountId,
    row.summary.phase,
    row.summary.code,
    row.summary.message,
    row.summary.recovery,
    row.credential.state,
    row.registration.state,
    row.deployment.state,
    row.authorization.state,
    row.authorization.reasonCode,
    row.quota.state,
    row.rateLimit.state,
    row.concurrency.state,
    row.availability.state,
    ...row.deployment.reasons.map((reason) => reason.code),
    ...row.authorization.reasons.map((reason) => reason.code),
    ...row.quota.reasons.map((reason) => reason.code),
    ...row.rateLimit.reasons.map((reason) => reason.code),
    ...row.concurrency.reasons.map((reason) => reason.code),
    row.local?.accountKey,
    row.local?.label,
    row.local?.accountId,
    row.local?.credentialKind,
    row.local?.authMode,
    row.remote?.credentialRegistrationId,
    row.remote?.partnerLlmAccountKey,
    row.remote?.partnerLlmAccountKeyType,
    row.remote?.accountTier,
    row.remote?.accountDisplayName,
    row.remote?.accountEmail,
    row.remote?.serving.state,
    row.remote?.serving.primaryReason?.code,
    row.remote?.circuit.state,
    row.remote?.circuit.errorCode,
    row.remote?.maintenance?.probeStatus,
    row.remote?.maintenance?.errorCode,
    row.remote?.maintenance?.bizCode,
    row.remote?.maintenance?.httpCode,
    row.remote?.maintenance?.upstreamErrorCode,
    row.remote?.maintenance?.message,
    row.remote?.statusSnapshot.authStatus,
    row.remote?.statusSnapshot.quotaStatus,
    row.remote?.statusSnapshot.rateLimitStatus,
    row.remote?.statusSnapshot.concurrencyStatus,
    ...row.remote?.statusSnapshot.currentProblems.flatMap((problem) => [problem.errorCode, problem.message, problem.upstreamBody]) ?? [],
  ]
    .filter((value): value is string => Boolean(value))
    .join(" ")
    .toLowerCase();
}

export function estimatedOAuthRefreshAt(row: PartnerLlmAccountLifecycleView): number | null {
  if (isApiKeyLifecycleAccount(row)) return null;
  if (row.remote) {
    const time = Date.parse(row.remote.estimatedOAuthRefreshAt ?? "");
    return Number.isFinite(time) ? time : null;
  }
  const local = row.local;
  if (
    local?.credentialKind !== CREDENTIAL_KIND.OAUTH_TOKENS ||
    !local.authMode ||
    !OAUTH_REFRESHABLE_AUTH_MODES.includes(local.authMode)
  ) return null;
  const time = local.accessTokenExpiresAtUnix * 1_000;
  return time > 0 && Number.isFinite(new Date(time).getTime()) ? time : null;
}

export function accountTierLabel(
  value: string | null | undefined,
  planName: string | null | undefined,
) {
  const tier = value?.trim();
  if (!tier) {
    return "-";
  }
  const knownLabels: Record<AccountTier, string> = {
    [ACCOUNT_TIER.FREE]: "Free",
    [ACCOUNT_TIER.PLUS]: "Plus",
    [ACCOUNT_TIER.PRO]: "Pro",
    [ACCOUNT_TIER.MAX]: "Max",
    [ACCOUNT_TIER.TEAM]: "Team",
    [ACCOUNT_TIER.BUSINESS]: "Business",
    [ACCOUNT_TIER.ENTERPRISE]: "Enterprise",
    [ACCOUNT_TIER.EDU]: "Edu",
    [ACCOUNT_TIER.GO]: "Go",
    [ACCOUNT_TIER.API]: "API"
  };
  return planName?.trim() || (knownLabels[tier.toLowerCase() as AccountTier] ?? tier);
}

export function shortAccountKey(value: string) {
  if (value.length <= 28) {
    return value;
  }
  return `${value.slice(0, 12)}...${value.slice(-8)}`;
}

export function isApiKeyLifecycleAccount(row: PartnerLlmAccountLifecycleView) {
  if (row.remote) {
    return row.remote.partnerLlmAccountKeyType === PARTNER_ACCOUNT_KEY_TYPE.API_KEY_SHA256;
  }
  return row.local?.credentialKind === CREDENTIAL_KIND.API_KEY;
}

export function formatUnixTime(value: number) {
  if (!Number.isFinite(value) || value <= 0) {
    return "-";
  }
  return formatLocaleDateTime(value * 1000);
}

export function formatIsoTime(value: string | null | undefined) {
  if (!value) {
    return "-";
  }
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? formatLocaleDateTime(parsed) : value;
}

export function latestAccountCallAt(row: PartnerLlmAccountLifecycleView) {
  return row.remote?.lastCallAt ?? null;
}

function quotaResetRecommendation(status: PartnerLlmAccountStatusSnapshotView, t: Translate) {
  const resetAt = status.quotaWindows.find((window) => window.resetAt)?.resetAt;
  if (resetAt) {
    return t("accounts:actionWaitQuotaReset", { time: formatIsoTime(resetAt) });
  }
  return t("accounts:actionWaitQuota");
}
