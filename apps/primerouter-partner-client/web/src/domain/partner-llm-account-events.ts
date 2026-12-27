import type { PartnerLlmAccountEventView, PartnerLlmAccountLifecycleView } from "../api";
import { PARTNER_ACCOUNT_EVENT_STATUS, PARTNER_ACCOUNT_EVENT_TYPE } from "../constants/domain";
import { errorCodeLabel, shortAccountKey } from "./account-lifecycle";
import type { Translate } from "./llm-provider";

export const MAX_PARTNER_LLM_ACCOUNT_EVENTS = 20;

export function parsePartnerLlmAccountEvent(data: string): PartnerLlmAccountEventView | null {
  try {
    const value = JSON.parse(data) as Partial<PartnerLlmAccountEventView>;
    if (!value || typeof value !== "object" || Array.isArray(value)) {
      return null;
    }
    if (!value.lifecycleUpdate && (!isNonEmptyString(value.eventId) || !isNonEmptyString(value.eventType))) {
      return null;
    }
    return {
      lifecycleUpdate: value.lifecycleUpdate,
      eventId: value.eventId ? String(value.eventId) : "",
      eventType: value.eventType ? String(value.eventType) : "",
      requestId: value.requestId ? String(value.requestId) : null,
      accountId: value.accountId ? String(value.accountId) : "",
      llmProviderId: value.llmProviderId ? String(value.llmProviderId) : "",
      partnerLlmAccountKey: value.partnerLlmAccountKey ? String(value.partnerLlmAccountKey) : "",
      accountTier: value.accountTier ? String(value.accountTier) : null,
      accountEmail: value.accountEmail ? String(value.accountEmail) : null,
      status: value.status ? String(value.status) : "",
      errorCode: value.errorCode ? String(value.errorCode) : null,
      failureReason: value.failureReason ? String(value.failureReason) : null,
      observedAt: value.observedAt ? String(value.observedAt) : ""
    };
  } catch (error) {
    console.error("Failed to parse partner account event", error);
    return null;
  }
}

export function pushPartnerLlmAccountEvent(
  current: PartnerLlmAccountEventView[],
  event: PartnerLlmAccountEventView,
  maxEvents = MAX_PARTNER_LLM_ACCOUNT_EVENTS
) {
  if (current.some((item) => item.eventId === event.eventId)) {
    return current;
  }
  return [event, ...current].slice(0, maxEvents);
}

export function partnerLlmAccountEventLabel(event: PartnerLlmAccountEventView, t: Translate) {
  switch (event.eventType) {
    case PARTNER_ACCOUNT_EVENT_TYPE.ACCOUNT_USED:
      return t("accounts:activityUsed");
    case PARTNER_ACCOUNT_EVENT_TYPE.ACCOUNT_FAILURE:
      return t("accounts:activityFailed");
    case PARTNER_ACCOUNT_EVENT_TYPE.STATUS_REPORTED:
      return t("accounts:activityStatusReported");
    case PARTNER_ACCOUNT_EVENT_TYPE.EGRESS_OBSERVATION_UPDATED:
      return t("accounts:activityEgressObservationUpdated");
    default:
      return event.eventType;
  }
}

export function findPartnerLlmAccountEventRow(
  event: PartnerLlmAccountEventView,
  rows: PartnerLlmAccountLifecycleView[]
) {
  return rows.find((item) =>
    item.remote?.credentialRegistrationId === event.accountId ||
    item.remote?.partnerLlmAccountKey === event.partnerLlmAccountKey ||
    item.lifecycleKey === event.accountId
  ) ?? null;
}

export function partnerLlmAccountEventAccountLabel(
  event: PartnerLlmAccountEventView,
  rows: PartnerLlmAccountLifecycleView[]
) {
  const row = findPartnerLlmAccountEventRow(event, rows);
  return row?.displayName || event.accountEmail || shortAccountKey(event.partnerLlmAccountKey);
}

export function partnerLlmAccountEventDetail(
  event: PartnerLlmAccountEventView,
  t: Translate,
  formatFailureReason: (message: string) => string
) {
  if (event.eventType === PARTNER_ACCOUNT_EVENT_TYPE.EGRESS_OBSERVATION_UPDATED) {
    return t("accounts:activityEgressObservationUpdated");
  }
  if (event.failureReason) {
    return formatFailureReason(event.failureReason);
  }
  if (event.errorCode) {
    return errorCodeLabel(event.errorCode, t);
  }
  const status = event.status;
  if (status === PARTNER_ACCOUNT_EVENT_STATUS.SUCCESS) {
    return t("accounts:activitySuccess");
  }
  if (status === PARTNER_ACCOUNT_EVENT_STATUS.FAILURE) {
    return t("accounts:activityFailure");
  }
  return null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.length > 0;
}
