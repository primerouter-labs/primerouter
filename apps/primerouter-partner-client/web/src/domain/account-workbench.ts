import type { LlmProviderChannelTreeView, PartnerLlmAccountLifecycleView } from "../api";
import { requireLlmProviderCode, type LlmProviderFilter } from "./llm-provider";
import {
  accountProviderGroupCode,
  channelDisplayNameFromCatalog,
  providerDisplayNameFromCatalog
} from "./llm-provider-channel-catalog";
import {
  AVAILABILITY_STATE,
  CONCURRENCY_STATE,
  LIFECYCLE_ROW_INTENT,
  LIFECYCLE_SUMMARY_PHASE,
  QUOTA_STATE,
  RATE_LIMIT_STATE,
} from "../constants/domain";
import {
  hasAuthProblem,
  hasHealthCircuitProblem,
  hasPendingProbe,
  hasProbeFailure,
  hasQualityStatusProblem,
  isAccountUploadEligible,
  isApiKeyLifecycleAccount,
  lifecycleSearchText
} from "./account-lifecycle";

export type AccountRoutingFilter = "all" | "enabled" | "disabled";
export type AccountScopeFilter = "all" | "official" | "private" | "both" | "unassigned";
export type AccountIssueFilter =
  | "all"
  | "healthy"
  | "attention"
  | "auth"
  | "quota"
  | "rateLimit"
  | "concurrency"
  | "probe"
  | "health"
  | "localOnly";
export type AccountSort = "attention" | "name" | "quota" | "updated";

export type AccountCounts = ReturnType<typeof summarizeAccountRows>;
export type AccountBulkCounts = ReturnType<typeof summarizeSelectedAccountRows>;

export function summarizeAccountRows(accountRows: PartnerLlmAccountLifecycleView[]) {
  const remote = accountRows.filter((row) => row.remote).length;
  const active = accountRows.filter((row) => row.availability.state === AVAILABILITY_STATE.READY).length;
  const degraded = accountRows.filter((row) =>
    row.availability.state === AVAILABILITY_STATE.PENDING || row.availability.state === AVAILABILITY_STATE.BLOCKED
  ).length;
  const refreshable = accountRows.filter((row) => row.local?.refreshTokenPresent).length;
  const attention = accountRows.filter((row) =>
    row.summary.phase === LIFECYCLE_SUMMARY_PHASE.ACTION_REQUIRED ||
    row.summary.phase === LIFECYCLE_SUMMARY_PHASE.BLOCKED ||
    hasAuthProblem(row) ||
    hasPendingProbe(row) ||
    hasQualityStatusProblem(row) ||
    hasHealthCircuitProblem(row)
  ).length;

  return {
    total: accountRows.length,
    local: accountRows.filter((row) => row.local).length,
    remote,
    active,
    healthy: accountRows.filter((row) =>
      row.availability.state === AVAILABILITY_STATE.READY &&
      !hasAuthProblem(row) &&
      !hasPendingProbe(row) &&
      !hasHealthCircuitProblem(row) &&
      !hasQualityStatusProblem(row)
    ).length,
    degraded,
    localOnly: accountRows.filter((row) => row.summary.phase === LIFECYCLE_SUMMARY_PHASE.LOCAL_ONLY).length,
    remoteOnly: accountRows.filter((row) => row.intent === LIFECYCLE_ROW_INTENT.REMOTE_ONLY).length,
    refreshable,
    attention,
    authIssues: accountRows.filter(hasAuthProblem).length,
    quotaIssues: accountRows.filter((row) => row.quota.state === QUOTA_STATE.EXHAUSTED).length,
    rateLimitIssues: accountRows.filter((row) => row.rateLimit.state === RATE_LIMIT_STATE.RATE_LIMITED).length,
    concurrencyIssues: accountRows.filter((row) => row.concurrency.state === CONCURRENCY_STATE.LIMITED).length,
    probeIssues: accountRows.filter(hasProbeFailure).length,
    healthIssues: accountRows.filter(hasHealthCircuitProblem).length
  };
}

export function filterAccountRows({
  accountRows,
  providerChannels,
  providerFilter,
  channelFilter,
  tierFilter,
  routingFilter,
  scopeFilter,
  privateSpaceFilter,
  issueFilter,
  localClientOnly,
  sort,
  search
}: {
  accountRows: PartnerLlmAccountLifecycleView[];
  providerChannels: LlmProviderChannelTreeView[];
  providerFilter: LlmProviderFilter;
  channelFilter: string;
  tierFilter: string;
  routingFilter: AccountRoutingFilter;
  scopeFilter: AccountScopeFilter;
  privateSpaceFilter: string;
  issueFilter: AccountIssueFilter;
  localClientOnly: boolean;
  sort: AccountSort;
  search: string;
}) {
  const query = search.trim().toLowerCase();
  return accountRows.filter((row) => {
    if (localClientOnly && !row.local) {
      return false;
    }
    const llmProviderCode = requireLlmProviderCode(accountProviderGroupCode(row));
    if (providerFilter !== "all" && llmProviderCode !== providerFilter) {
      return false;
    }
    if (channelFilter !== "all" && accountChannelFilterValue(row) !== channelFilter) {
      return false;
    }
    if (
      tierFilter !== "all" &&
      (row.remote?.accountTier?.trim().toLowerCase() || "") !== tierFilter
    ) {
      return false;
    }
    if (routingFilter === "enabled" && !row.remote?.routingPolicyEnabled) {
      return false;
    }
    if (routingFilter === "disabled" && (!row.remote || row.remote.routingPolicyEnabled)) {
      return false;
    }
    if (!matchesScopeFilter(row, scopeFilter)) {
      return false;
    }
    if (
      privateSpaceFilter !== "all" &&
      !row.remote?.privateSpaceIds.includes(privateSpaceFilter)
    ) {
      return false;
    }
    if (!matchesIssueFilter(row, issueFilter)) {
      return false;
    }
    if (!query) {
      return true;
    }
    return [
      lifecycleSearchText(row),
      row.channelId,
      row.channelCode,
      providerDisplayNameFromCatalog(accountProviderGroupCode(row), providerChannels, undefined, row.remote?.llmProviderName),
      channelDisplayNameFromCatalog(row, providerChannels)
    ]
      .join(" ")
      .toLowerCase()
      .includes(query);
  }).sort((left, right) => compareAccountRows(left, right, sort));
}

export function accountChannelFilterValue(row: PartnerLlmAccountLifecycleView) {
  const provider = requireLlmProviderCode(accountProviderGroupCode(row));
  const channel = (row.channelCode || row.local?.channelCode || row.channelId || "").trim().toLowerCase();
  return channel ? `${provider}:${channel}` : `${provider}:unassigned`;
}

function matchesScopeFilter(
  row: PartnerLlmAccountLifecycleView,
  scopeFilter: AccountScopeFilter
) {
  if (scopeFilter === "all") {
    return true;
  }
  if (!row.remote) {
    return scopeFilter === "unassigned";
  }
  const official = row.remote.publicRouteEnabled;
  const privateSpace = row.remote.privateSpaceIds.length > 0;
  if (scopeFilter === "official") {
    return official && !privateSpace;
  }
  if (scopeFilter === "private") {
    return !official && privateSpace;
  }
  if (scopeFilter === "both") {
    return official && privateSpace;
  }
  return !official && !privateSpace;
}

function matchesIssueFilter(
  row: PartnerLlmAccountLifecycleView,
  issueFilter: AccountIssueFilter
) {
  if (issueFilter === "all") {
    return true;
  }
  if (issueFilter === "healthy") {
    return Boolean(
      row.availability.state === AVAILABILITY_STATE.READY &&
      !hasAuthProblem(row) &&
      !hasPendingProbe(row) &&
      !hasHealthCircuitProblem(row) &&
      !hasQualityStatusProblem(row)
    );
  }
  if (issueFilter === "attention") {
    return Boolean(
      row.summary.phase === LIFECYCLE_SUMMARY_PHASE.ACTION_REQUIRED ||
      row.summary.phase === LIFECYCLE_SUMMARY_PHASE.BLOCKED ||
      hasAuthProblem(row) ||
      hasPendingProbe(row) ||
      hasQualityStatusProblem(row) ||
      hasHealthCircuitProblem(row)
    );
  }
  if (issueFilter === "auth") {
    return hasAuthProblem(row);
  }
  if (issueFilter === "quota") {
    return row.quota.state === QUOTA_STATE.EXHAUSTED;
  }
  if (issueFilter === "rateLimit") {
    return row.rateLimit.state === RATE_LIMIT_STATE.RATE_LIMITED;
  }
  if (issueFilter === "concurrency") {
    return row.concurrency.state === CONCURRENCY_STATE.LIMITED;
  }
  if (issueFilter === "probe") {
    return hasProbeFailure(row);
  }
  if (issueFilter === "health") {
    return hasHealthCircuitProblem(row);
  }
  return row.summary.phase === LIFECYCLE_SUMMARY_PHASE.LOCAL_ONLY;
}

function compareAccountRows(
  left: PartnerLlmAccountLifecycleView,
  right: PartnerLlmAccountLifecycleView,
  sort: AccountSort
) {
  if (sort === "name") {
    return left.displayName.localeCompare(right.displayName);
  }
  if (sort === "quota") {
    const quotaDifference = accountQuotaRemaining(left) - accountQuotaRemaining(right);
    return quotaDifference || left.displayName.localeCompare(right.displayName);
  }
  if (sort === "updated") {
    const updatedDifference = accountUpdatedAt(right) - accountUpdatedAt(left);
    return updatedDifference || left.displayName.localeCompare(right.displayName);
  }
  const attentionDifference = Number(accountNeedsAttention(right)) - Number(accountNeedsAttention(left));
  if (attentionDifference) {
    return attentionDifference;
  }
  const routingDifference = Number(Boolean(right.remote?.routingPolicyEnabled)) - Number(Boolean(left.remote?.routingPolicyEnabled));
  return routingDifference || left.displayName.localeCompare(right.displayName);
}

function accountNeedsAttention(row: PartnerLlmAccountLifecycleView) {
  return matchesIssueFilter(row, "attention");
}

function accountQuotaRemaining(row: PartnerLlmAccountLifecycleView) {
  if (isApiKeyLifecycleAccount(row)) return Number.POSITIVE_INFINITY;
  const values = row.remote?.statusSnapshot.quotaWindows
    .filter((window) => window.remainingPercent != null)
    .map((window) => Number(window.remainingPercent))
    .filter(Number.isFinite) ?? [];
  return values.length ? Math.min(...values) : Number.POSITIVE_INFINITY;
}

function accountUpdatedAt(row: PartnerLlmAccountLifecycleView) {
  const remoteTimestamp = row.remote?.updatedAt ? Date.parse(row.remote.updatedAt) : Number.NaN;
  if (Number.isFinite(remoteTimestamp)) {
    return remoteTimestamp;
  }
  return row.local?.updatedAtUnix ? row.local.updatedAtUnix * 1000 : 0;
}

export function selectedAccountRowsForKeys(
  accountRows: PartnerLlmAccountLifecycleView[],
  selectedLifecycleKeySet: Set<string>
) {
  return accountRows.filter((row) => selectedLifecycleKeySet.has(row.lifecycleKey));
}

export function areAllFilteredRowsSelected(
  filteredAccountRows: PartnerLlmAccountLifecycleView[],
  selectedLifecycleKeySet: Set<string>
) {
  return filteredAccountRows.length > 0 &&
    filteredAccountRows.every((row) => selectedLifecycleKeySet.has(row.lifecycleKey));
}

export function summarizeSelectedAccountRows(selectedAccountRows: PartnerLlmAccountLifecycleView[]) {
  return {
    total: selectedAccountRows.length,
    exportable: selectedAccountRows.filter((row) => row.local).length,
    uploadable: selectedAccountRows.filter(isAccountUploadEligible).length,
    routingEditable: selectedAccountRows.filter((row) => row.actions.updateRouting).length,
    privateSpaceConfigurable: selectedAccountRows.filter(
      (row) => row.actions.configurePrivateSpaces
    ).length,
    egressConfigurable: selectedAccountRows.filter((row) => row.actions.configureEgress).length,
    recheckable: selectedAccountRows.filter((row) => row.actions.recheck).length,
    deletable: selectedAccountRows.filter((row) => row.actions.delete).length
  };
}
