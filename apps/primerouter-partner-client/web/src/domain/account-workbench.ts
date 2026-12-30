import type { LlmProviderChannelTreeView, PartnerLlmAccountLifecycleView } from "../api";
import { requireLlmProviderCode, type LlmProviderFilter } from "./llm-provider";
import {
  accountProviderGroupCode,
  channelDisplayNameFromCatalog,
  providerDisplayNameFromCatalog
} from "./llm-provider-channel-catalog";
import {
  ACCOUNT_ISSUE_FILTER,
  ACCOUNT_ROUTING_FILTER,
  ACCOUNT_SCOPE_FILTER,
  ACCOUNT_SORT,
  AVAILABILITY_STATE,
  CONCURRENCY_STATE,
  FILTER_ALL,
  LIFECYCLE_ROW_INTENT,
  LIFECYCLE_SUMMARY_PHASE,
  QUOTA_STATE,
  RATE_LIMIT_STATE,
  type AccountIssueFilter,
  type AccountRoutingFilter,
  type AccountScopeFilter,
  type AccountSort,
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

export {
  ACCOUNT_ISSUE_FILTER,
  ACCOUNT_ROUTING_FILTER,
  ACCOUNT_SCOPE_FILTER,
  ACCOUNT_SORT,
  type AccountIssueFilter,
  type AccountRoutingFilter,
  type AccountScopeFilter,
  type AccountSort,
};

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
    if (providerFilter !== FILTER_ALL && llmProviderCode !== providerFilter) {
      return false;
    }
    if (channelFilter !== FILTER_ALL && accountChannelFilterValue(row) !== channelFilter) {
      return false;
    }
    if (
      tierFilter !== FILTER_ALL &&
      (row.remote?.accountTier?.trim().toLowerCase() || "") !== tierFilter
    ) {
      return false;
    }
    if (routingFilter === ACCOUNT_ROUTING_FILTER.ENABLED && !row.remote?.routingPolicyEnabled) {
      return false;
    }
    if (routingFilter === ACCOUNT_ROUTING_FILTER.DISABLED && (!row.remote || row.remote.routingPolicyEnabled)) {
      return false;
    }
    if (!matchesScopeFilter(row, scopeFilter)) {
      return false;
    }
    if (
      privateSpaceFilter !== FILTER_ALL &&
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
  if (scopeFilter === ACCOUNT_SCOPE_FILTER.ALL) {
    return true;
  }
  if (!row.remote) {
    return scopeFilter === ACCOUNT_SCOPE_FILTER.UNASSIGNED;
  }
  const official = row.remote.publicRouteEnabled;
  const privateSpace = row.remote.privateSpaceIds.length > 0;
  if (scopeFilter === ACCOUNT_SCOPE_FILTER.OFFICIAL) {
    return official && !privateSpace;
  }
  if (scopeFilter === ACCOUNT_SCOPE_FILTER.PRIVATE) {
    return !official && privateSpace;
  }
  if (scopeFilter === ACCOUNT_SCOPE_FILTER.BOTH) {
    return official && privateSpace;
  }
  return !official && !privateSpace;
}

function matchesIssueFilter(
  row: PartnerLlmAccountLifecycleView,
  issueFilter: AccountIssueFilter
) {
  if (issueFilter === ACCOUNT_ISSUE_FILTER.ALL) {
    return true;
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.HEALTHY) {
    return Boolean(
      row.availability.state === AVAILABILITY_STATE.READY &&
      !hasAuthProblem(row) &&
      !hasPendingProbe(row) &&
      !hasHealthCircuitProblem(row) &&
      !hasQualityStatusProblem(row)
    );
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.ATTENTION) {
    return Boolean(
      row.summary.phase === LIFECYCLE_SUMMARY_PHASE.ACTION_REQUIRED ||
      row.summary.phase === LIFECYCLE_SUMMARY_PHASE.BLOCKED ||
      hasAuthProblem(row) ||
      hasPendingProbe(row) ||
      hasQualityStatusProblem(row) ||
      hasHealthCircuitProblem(row)
    );
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.AUTH) {
    return hasAuthProblem(row);
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.QUOTA) {
    return row.quota.state === QUOTA_STATE.EXHAUSTED;
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.RATE_LIMIT) {
    return row.rateLimit.state === RATE_LIMIT_STATE.RATE_LIMITED;
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.CONCURRENCY) {
    return row.concurrency.state === CONCURRENCY_STATE.LIMITED;
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.PROBE) {
    return hasProbeFailure(row);
  }
  if (issueFilter === ACCOUNT_ISSUE_FILTER.HEALTH) {
    return hasHealthCircuitProblem(row);
  }
  return row.summary.phase === LIFECYCLE_SUMMARY_PHASE.LOCAL_ONLY;
}

function compareAccountRows(
  left: PartnerLlmAccountLifecycleView,
  right: PartnerLlmAccountLifecycleView,
  sort: AccountSort
) {
  if (sort === ACCOUNT_SORT.NAME) {
    return left.displayName.localeCompare(right.displayName);
  }
  if (sort === ACCOUNT_SORT.QUOTA) {
    const quotaDifference = accountQuotaRemaining(left) - accountQuotaRemaining(right);
    return quotaDifference || left.displayName.localeCompare(right.displayName);
  }
  if (sort === ACCOUNT_SORT.UPDATED) {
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
  return matchesIssueFilter(row, ACCOUNT_ISSUE_FILTER.ATTENTION);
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
