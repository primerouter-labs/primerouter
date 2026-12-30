import { RotateCcw, Search, X } from "lucide-react";
import type {
  LlmProviderChannelTreeView,
  PartnerLlmAccountLifecycleView,
  PartnerPrivateSpaceView
} from "../../api";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { Switch } from "../../components/ui/switch";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "../../components/ui/select";
import {
  ACCOUNT_ISSUE_FILTER,
  ACCOUNT_ROUTING_FILTER,
  ACCOUNT_SCOPE_FILTER,
  ACCOUNT_SORT,
  FILTER_ALL,
  type AccountIssueFilter,
  type AccountRoutingFilter,
  type AccountScopeFilter,
  type AccountSort,
} from "../../constants/domain";
import { accountTierLabel, formatInteger, isApiKeyLifecycleAccount } from "../../domain/account-lifecycle";
import {
  accountChannelFilterValue,
  type AccountCounts,
} from "../../domain/account-workbench";
import {
  accountProviderGroupCode,
  channelDisplayNameFromCatalog,
  providerDisplayNameFromCatalog
} from "../../domain/llm-provider-channel-catalog";
import {
  llmProviderLabel,
  providerOptionsFromCatalog,
  type LlmProviderFilter,
  type Translate
} from "../../domain/llm-provider";

type AccountFilterBarProps = {
  enterpriseMode?: boolean;
  rows: PartnerLlmAccountLifecycleView[];
  providerChannels: LlmProviderChannelTreeView[];
  privateSpaces: PartnerPrivateSpaceView[];
  search: string;
  localClientOnly: boolean;
  providerFilter: LlmProviderFilter;
  channelFilter: string;
  tierFilter: string;
  routingFilter: AccountRoutingFilter;
  scopeFilter: AccountScopeFilter;
  privateSpaceFilter: string;
  issueFilter: AccountIssueFilter;
  sort: AccountSort;
  counts: AccountCounts;
  t: Translate;
  onSearchChange: (value: string) => void;
  onLocalClientOnlyChange: (value: boolean) => void;
  onProviderFilterChange: (value: LlmProviderFilter) => void;
  onChannelFilterChange: (value: string) => void;
  onTierFilterChange: (value: string) => void;
  onRoutingFilterChange: (value: AccountRoutingFilter) => void;
  onScopeFilterChange: (value: AccountScopeFilter) => void;
  onPrivateSpaceFilterChange: (value: string) => void;
  onIssueFilterChange: (value: AccountIssueFilter) => void;
  onSortChange: (value: AccountSort) => void;
  onClearFilters: () => void;
};

type FilterOption = {
  value: string;
  label: string;
  count?: number;
};

export function AccountFilterBar({
  enterpriseMode = false,
  rows,
  providerChannels,
  privateSpaces,
  search,
  localClientOnly,
  providerFilter,
  channelFilter,
  tierFilter,
  routingFilter,
  scopeFilter,
  privateSpaceFilter,
  issueFilter,
  sort,
  counts,
  t,
  onSearchChange,
  onLocalClientOnlyChange,
  onProviderFilterChange,
  onChannelFilterChange,
  onTierFilterChange,
  onRoutingFilterChange,
  onScopeFilterChange,
  onPrivateSpaceFilterChange,
  onIssueFilterChange,
  onSortChange,
  onClearFilters
}: AccountFilterBarProps) {
  const channelOptions = accountChannelOptions(rows, providerChannels, providerFilter);
  const tierOptions = accountTierOptions(rows, providerFilter, channelFilter);
  const routingOptions: FilterOption[] = [
    { value: ACCOUNT_ROUTING_FILTER.ALL, label: t("accounts:allRoutingStates") },
    { value: ACCOUNT_ROUTING_FILTER.ENABLED, label: t("accounts:routingFilterEnabled") },
    { value: ACCOUNT_ROUTING_FILTER.DISABLED, label: t("accounts:routingFilterDisabled") }
  ];
  const scopeOptions: FilterOption[] = [
    { value: ACCOUNT_SCOPE_FILTER.ALL, label: t("accounts:allDeliveryScopes") },
    { value: ACCOUNT_SCOPE_FILTER.OFFICIAL, label: t("accounts:scopeOfficialOnly") },
    { value: ACCOUNT_SCOPE_FILTER.PRIVATE, label: t("accounts:scopePrivateOnly") },
    { value: ACCOUNT_SCOPE_FILTER.BOTH, label: t("accounts:scopeOfficialAndPrivate") },
    { value: ACCOUNT_SCOPE_FILTER.UNASSIGNED, label: t("accounts:scopeUnassigned") }
  ];
  const privateSpaceOptions: FilterOption[] = privateSpaces
    .map((space) => ({ value: space.id, label: space.name }))
    .sort((left, right) => left.label.localeCompare(right.label));
  const issueOptions: FilterOption[] = [
    { value: ACCOUNT_ISSUE_FILTER.ALL, label: t("accounts:allIssues"), count: counts.total },
    { value: ACCOUNT_ISSUE_FILTER.HEALTHY, label: t("accounts:issueHealthy"), count: counts.healthy },
    { value: ACCOUNT_ISSUE_FILTER.ATTENTION, label: t("accounts:needsAttention"), count: counts.attention },
    { value: ACCOUNT_ISSUE_FILTER.AUTH, label: t("accounts:issueAuth"), count: counts.authIssues },
    { value: ACCOUNT_ISSUE_FILTER.QUOTA, label: t("accounts:issueQuota"), count: counts.quotaIssues },
    { value: ACCOUNT_ISSUE_FILTER.RATE_LIMIT, label: t("accounts:issueRateLimit"), count: counts.rateLimitIssues },
    { value: ACCOUNT_ISSUE_FILTER.CONCURRENCY, label: t("accounts:issueConcurrency"), count: counts.concurrencyIssues },
    { value: ACCOUNT_ISSUE_FILTER.PROBE, label: t("accounts:issueProbe"), count: counts.probeIssues },
    { value: ACCOUNT_ISSUE_FILTER.HEALTH, label: t("accounts:issueHealth"), count: counts.healthIssues },
    { value: ACCOUNT_ISSUE_FILTER.LOCAL_ONLY, label: t("accounts:localOnly"), count: counts.localOnly }
  ];
  const sortOptions: FilterOption[] = [
    { value: ACCOUNT_SORT.ATTENTION, label: t("accounts:sortAttention") },
    { value: ACCOUNT_SORT.NAME, label: t("accounts:sortName") },
    ...(!enterpriseMode && rows.some(row => !isApiKeyLifecycleAccount(row))
      ? [{ value: ACCOUNT_SORT.QUOTA, label: t("accounts:sortQuota") }]
      : []),
    { value: ACCOUNT_SORT.UPDATED, label: t("accounts:sortUpdated") }
  ];
  const activeFilters = [
    localClientOnly
      ? {
          key: "localClientOnly",
          label: t("accounts:localClientOnly"),
          clear: () => onLocalClientOnlyChange(false)
        }
      : null,
    providerFilter !== FILTER_ALL
      ? {
          key: "provider",
          label: llmProviderLabel(providerFilter, t, providerChannels),
          clear: () => onProviderFilterChange(FILTER_ALL)
        }
      : null,
    channelFilter !== FILTER_ALL
      ? {
          key: "channel",
          label: optionLabel(channelOptions, channelFilter),
          clear: () => onChannelFilterChange(FILTER_ALL)
        }
      : null,
    tierFilter !== FILTER_ALL
      ? {
          key: "tier",
          label: optionLabel(tierOptions, tierFilter),
          clear: () => onTierFilterChange(FILTER_ALL)
        }
      : null,
    routingFilter !== ACCOUNT_ROUTING_FILTER.ALL
      ? {
          key: "routing",
          label: optionLabel(routingOptions, routingFilter),
          clear: () => onRoutingFilterChange(ACCOUNT_ROUTING_FILTER.ALL)
        }
      : null,
    scopeFilter !== ACCOUNT_SCOPE_FILTER.ALL
      ? {
          key: "scope",
          label: optionLabel(scopeOptions, scopeFilter),
          clear: () => onScopeFilterChange(ACCOUNT_SCOPE_FILTER.ALL)
        }
      : null,
    privateSpaceFilter !== FILTER_ALL
      ? {
          key: "privateSpace",
          label: privateSpaceOptions.find((option) => option.value === privateSpaceFilter)?.label
            ?? t("accounts:privateSpaceUnavailable"),
          clear: () => onPrivateSpaceFilterChange(FILTER_ALL)
        }
      : null,
    issueFilter !== ACCOUNT_ISSUE_FILTER.ALL
      ? {
          key: "issue",
          label: optionLabel(issueOptions, issueFilter),
          clear: () => onIssueFilterChange(ACCOUNT_ISSUE_FILTER.ALL)
        }
      : null
  ].filter((filter): filter is NonNullable<typeof filter> => Boolean(filter));
  const filtersActive = Boolean(search.trim() || activeFilters.length || sort !== ACCOUNT_SORT.ATTENTION);

  return (
    <div className="border-b border-border bg-card">
      <div className="flex flex-wrap items-center gap-2 px-4 py-3">
        <div className="relative w-full min-w-0 lg:w-64">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            className="pl-8"
            placeholder={t("accounts:searchPlaceholder")}
            value={search}
            onChange={(event) => onSearchChange(event.target.value)}
          />
        </div>

        <FilterSelect
          className="min-w-0 flex-1 lg:w-36 lg:flex-none"
          value={providerFilter}
          options={[
            { value: FILTER_ALL, label: t("accounts:allProviders") },
            ...Array.from(new Map([
              ...providerOptionsFromCatalog(providerChannels, t),
              ...rows.filter((row) => !providerChannels.some((provider) => provider.llmProviderCode === accountProviderGroupCode(row)))
                .map((row) => ({ value: accountProviderGroupCode(row), label: llmProviderLabel(accountProviderGroupCode(row), t, providerChannels) }))
            ].map((option) => [option.value, option])).values()).map((option) => ({
              value: option.value,
              label: option.label
            }))
          ]}
          onValueChange={(value) => onProviderFilterChange(value as LlmProviderFilter)}
        />
        <FilterSelect
          className="min-w-0 flex-1 lg:w-36 lg:flex-none"
          value={channelFilter}
          options={[
            { value: FILTER_ALL, label: t("accounts:allChannels") },
            ...channelOptions
          ]}
          onValueChange={onChannelFilterChange}
        />
        {!enterpriseMode ? <>
        <FilterSelect
          className="w-full lg:w-36"
          value={tierFilter}
          options={[
            { value: FILTER_ALL, label: t("accounts:allAccountTiers") },
            ...tierOptions
          ]}
          onValueChange={onTierFilterChange}
        />
        <label className="ml-auto flex min-h-9 max-w-full cursor-pointer items-center gap-2 text-sm" htmlFor="local-client-only">
          <span>{t("accounts:localClientOnly")}</span>
          <Switch
            id="local-client-only"
            checked={localClientOnly}
            onCheckedChange={onLocalClientOnlyChange}
          />
        </label>        </> : null}
      </div>

      <div className="grid grid-cols-2 items-center gap-2 border-t border-border/60 px-4 py-3 sm:flex sm:flex-wrap">
        <FilterSelect
          className="w-full sm:w-44"
          value={routingFilter}
          options={routingOptions}
          onValueChange={(value) => onRoutingFilterChange(value as AccountRoutingFilter)}
        />
        {!enterpriseMode ? <>
        <FilterSelect
          className="w-full sm:w-48"
          value={scopeFilter}
          options={scopeOptions}
          onValueChange={(value) => onScopeFilterChange(value as AccountScopeFilter)}
        />
        <FilterSelect
          className="w-full sm:w-48"
          value={privateSpaceFilter}
          options={[
            { value: FILTER_ALL, label: t("accounts:allPrivateSpaces") },
            ...privateSpaceOptions
          ]}
          onValueChange={onPrivateSpaceFilterChange}
        />
        </> : null}
        <FilterSelect
          className="w-full sm:w-52"
          value={issueFilter}
          options={issueOptions}
          onValueChange={(value) => onIssueFilterChange(value as AccountIssueFilter)}
        />
        <FilterSelect
          className="w-full sm:ml-auto sm:w-48"
          value={sort}
          options={sortOptions}
          onValueChange={(value) => onSortChange(value as AccountSort)}
        />
        {filtersActive ? (
          <Button className="col-span-2 sm:col-span-1" variant="ghost" size="sm" onClick={onClearFilters}>
            <RotateCcw className="size-4" />
            {t("accounts:clearFilters")}
          </Button>
        ) : null}
      </div>

      {activeFilters.length ? (
        <div className="flex flex-wrap items-center gap-2 border-t border-border/60 px-4 py-2">
          <span className="text-xs text-muted-foreground">{t("accounts:activeFilters")}</span>
          {activeFilters.map((filter) => (
            <Button
              key={filter.key}
              type="button"
              variant="outline"
              size="sm"
              className="h-7 gap-1.5 px-2 text-xs"
              onClick={filter.clear}
            >
              {filter.label}
              <X className="size-3.5" />
            </Button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function FilterSelect({
  value,
  options,
  className = "w-full",
  onValueChange
}: {
  value: string;
  options: FilterOption[];
  className?: string;
  onValueChange: (value: string) => void;
}) {
  return (
    <Select value={value} onValueChange={onValueChange}>
      <SelectTrigger className={className}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {options.map((option) => (
          <SelectItem key={option.value} value={option.value}>
            {option.label}
            {option.count === undefined ? "" : ` · ${formatInteger(option.count)}`}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function accountChannelOptions(
  rows: PartnerLlmAccountLifecycleView[],
  providerChannels: LlmProviderChannelTreeView[],
  providerFilter: LlmProviderFilter
) {
  const options = new Map<string, string>();
  rows.forEach((row) => {
    if (
      providerFilter !== FILTER_ALL &&
      accountProviderGroupCode(row).trim().toLowerCase() !== providerFilter
    ) {
      return;
    }
    const value = accountChannelFilterValue(row);
    const channel = channelDisplayNameFromCatalog(row, providerChannels);
    const provider = providerDisplayNameFromCatalog(accountProviderGroupCode(row), providerChannels, undefined, row.remote?.llmProviderName);
    options.set(value, providerFilter === FILTER_ALL ? `${provider} / ${channel}` : channel);
  });
  return Array.from(options, ([value, label]) => ({ value, label }))
    .sort((left, right) => left.label.localeCompare(right.label));
}

function accountTierOptions(
  rows: PartnerLlmAccountLifecycleView[],
  providerFilter: LlmProviderFilter,
  channelFilter: string
) {
  const values = new Map<string, string>();
  rows.forEach((row) => {
    if (isApiKeyLifecycleAccount(row)) return;
    if (
      providerFilter !== FILTER_ALL &&
      accountProviderGroupCode(row).trim().toLowerCase() !== providerFilter
    ) {
      return;
    }
    if (channelFilter !== FILTER_ALL && accountChannelFilterValue(row) !== channelFilter) {
      return;
    }
    const tier = row.remote?.accountTier?.trim();
    if (tier) {
      values.set(tier.toLowerCase(), accountTierLabel(tier, row.remote?.planName));
    }
  });
  return Array.from(values, ([value, label]) => ({ value, label }))
    .sort((left, right) => left.label.localeCompare(right.label));
}

function optionLabel(options: FilterOption[], value: string) {
  return options.find((option) => option.value === value)?.label || value;
}
