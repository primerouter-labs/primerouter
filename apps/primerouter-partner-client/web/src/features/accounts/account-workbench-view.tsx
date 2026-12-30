import type { ReactNode } from "react";
import { AlertTriangle } from "lucide-react";
import { Alert, AlertDescription } from "../../components/ui/alert";
import type {
  OAuthAccountView,
  PartnerLlmAccountLifecycleView,
  LlmProviderChannelTreeView,
  PartnerPrivateSpaceView,
  PartnerProxyView
} from "../../api";
import type {
  AccountBulkCounts,
  AccountCounts,
  AccountIssueFilter,
  AccountRoutingFilter,
  AccountScopeFilter,
  AccountSort
} from "../../domain/account-workbench";
import { CREDENTIAL_SOURCE_TYPE, PROVIDER_CODE } from "../../constants/domain";
import { sourceTypesForChannel, type LlmProviderFilter, type Translate } from "../../domain/llm-provider";
import { AccountBulkActionBar } from "./account-bulk-action-bar";
import { AccountFilterBar } from "./account-filter-bar";
import { AccountLifecycleList } from "./account-lifecycle-list";
import { AccountWorkbenchHeader } from "./account-workbench-header";

type AccountWorkbenchViewProps = {
  enterpriseMode?: boolean;
  localLoginOpen?: boolean;
  onLocalLoginOpenChange?: (open: boolean) => void;
  visibleRows: PartnerLlmAccountLifecycleView[];
  allRows: PartnerLlmAccountLifecycleView[];
  providerChannels: LlmProviderChannelTreeView[];
  privateSpaces: PartnerPrivateSpaceView[];
  proxies: PartnerProxyView[];
  accountCounts: AccountCounts;
  selectedBulkCounts: AccountBulkCounts;
  lifecycleError: string | null;
  usageRefreshingAccountIds: Set<string>;
  accountActionIds: Set<string>;
  busy: boolean;
  loading?: boolean;
  authenticated: boolean;
  moderationAccountProvisioning: boolean;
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
  selectedLifecycleKeySet: Set<string>;
  allFilteredSelected: boolean;
  composerDialog: ReactNode;
  t: Translate;
  onAddAccount: (provider?: typeof PROVIDER_CODE.ANTIGRAVITY) => void;
  onLocalLoginChanged: () => Promise<void>;
  onImportFile: () => void;
  onExportAll: () => void;
  onExportSelected: () => void;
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
  onBulkUpload: () => void;
  onBulkEnableRouting: () => void;
  onBulkDisableRouting: () => void;
  onBulkRecheck: () => void;
  onBulkEdit: () => void;
  onBulkDelete: () => void;
  onClearSelection: () => void;
  onToggleVisibleSelection: (selected: boolean) => void;
  onToggleAccountSelection: (lifecycleKey: string, selected: boolean) => void;
  onUploadSaved: (accountKey: string) => void;
  onRefreshToken: (accountKey: string) => void;
  onRecheckRemoteAccount: (row: PartnerLlmAccountLifecycleView, requestId: string) => Promise<PartnerLlmAccountLifecycleView | null>;
  onRefreshUsage: (credentialRegistrationId: string) => void;
  onCapabilitiesChanged: () => Promise<void>;
  onUnloadAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onRoutingEnabledChange: (row: PartnerLlmAccountLifecycleView, enabled: boolean) => void;
  onPublicRouteEnabledChange: (row: PartnerLlmAccountLifecycleView, enabled: boolean) => void;
  onEditAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onConfigurePrivateSpaces: (row: PartnerLlmAccountLifecycleView) => void;
  onReplaceCredential: (row: PartnerLlmAccountLifecycleView) => void;
  onDeleteLocal: (account: OAuthAccountView) => void;
  onDeleteRemote: (row: PartnerLlmAccountLifecycleView) => void;
};

export function AccountWorkbenchView({
  enterpriseMode = false,
  localLoginOpen,
  onLocalLoginOpenChange,
  visibleRows,
  allRows,
  providerChannels,
  privateSpaces,
  proxies,
  accountCounts,
  selectedBulkCounts,
  lifecycleError,
  usageRefreshingAccountIds,
  accountActionIds,
  busy,
  loading = false,
  authenticated,
  moderationAccountProvisioning,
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
  selectedLifecycleKeySet,
  allFilteredSelected,
  composerDialog,
  t,
  onAddAccount,
  onLocalLoginChanged,
  onImportFile,
  onExportAll,
  onExportSelected,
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
  onClearFilters,
  onBulkUpload,
  onBulkEnableRouting,
  onBulkDisableRouting,
  onBulkRecheck,
  onBulkEdit,
  onBulkDelete,
  onClearSelection,
  onToggleVisibleSelection,
  onToggleAccountSelection,
  onUploadSaved,
  onRefreshToken,
  onRecheckRemoteAccount,
  onRefreshUsage,
  onCapabilitiesChanged,
  onUnloadAccount,
  onRoutingEnabledChange,
  onPublicRouteEnabledChange,
  onEditAccount,
  onConfigurePrivateSpaces,
  onReplaceCredential,
  onDeleteLocal,
  onDeleteRemote
}: AccountWorkbenchViewProps) {
  return (
    <div className="dashboard-page">
      <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border/70 bg-card shadow-sm">
        <div className="partner-list-controls shrink-0">
        <AccountWorkbenchHeader
          enterpriseMode={enterpriseMode}
          localLoginOpen={localLoginOpen}
          onLocalLoginOpenChange={onLocalLoginOpenChange}
          accounts={lifecycleError ? null : allRows}
          providerChannels={providerChannels}
          authenticated={authenticated}
          busy={busy}
          t={t}
          onAddAccount={() => onAddAccount()}
          onAddAntigravity={providerChannels.some(provider => provider.llmProviderCode === PROVIDER_CODE.ANTIGRAVITY &&
            provider.channels.some(channel => sourceTypesForChannel(channel).includes(CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH)))
            ? () => onAddAccount(PROVIDER_CODE.ANTIGRAVITY) : undefined}
          onLocalLoginChanged={onLocalLoginChanged}
          onImportFile={onImportFile}
          onExport={onExportAll}
        />

        {lifecycleError ? (
          <Alert variant="destructive" className="m-2">
            <AlertTriangle />
            <AlertDescription>{lifecycleError}</AlertDescription>
          </Alert>
        ) : null}

        <AccountFilterBar
          enterpriseMode={enterpriseMode}
          rows={allRows}
          providerChannels={providerChannels}
          privateSpaces={privateSpaces}
          search={search}
          localClientOnly={localClientOnly}
          providerFilter={providerFilter}
          channelFilter={channelFilter}
          tierFilter={tierFilter}
          routingFilter={routingFilter}
          scopeFilter={scopeFilter}
          privateSpaceFilter={privateSpaceFilter}
          issueFilter={issueFilter}
          sort={sort}
          counts={accountCounts}
          t={t}
          onSearchChange={onSearchChange}
          onLocalClientOnlyChange={onLocalClientOnlyChange}
          onProviderFilterChange={onProviderFilterChange}
          onChannelFilterChange={onChannelFilterChange}
          onTierFilterChange={onTierFilterChange}
          onRoutingFilterChange={onRoutingFilterChange}
          onScopeFilterChange={onScopeFilterChange}
          onPrivateSpaceFilterChange={onPrivateSpaceFilterChange}
          onIssueFilterChange={onIssueFilterChange}
          onSortChange={onSortChange}
          onClearFilters={onClearFilters}
        />

        <AccountBulkActionBar
          enterpriseMode={enterpriseMode}
          counts={selectedBulkCounts}
          busy={busy || allRows.some((row) => selectedLifecycleKeySet.has(row.lifecycleKey)
            && Boolean(row.remote && accountActionIds.has(row.remote.credentialRegistrationId)))}
          authenticated={authenticated}
          t={t}
          onUpload={onBulkUpload}
          onExport={onExportSelected}
          onEnableRouting={onBulkEnableRouting}
          onDisableRouting={onBulkDisableRouting}
          onRecheck={onBulkRecheck}
          onEdit={onBulkEdit}
          onDelete={onBulkDelete}
          onClearSelection={onClearSelection}
        />

        </div>

        <AccountLifecycleList
          enterpriseMode={enterpriseMode}
          items={visibleRows}
          allItems={allRows}
          providerChannels={providerChannels}
          privateSpaces={privateSpaces}
          proxies={proxies}
          t={t}
          busy={busy}
          loading={loading}
          authenticated={authenticated}
          showAccountRole={moderationAccountProvisioning || enterpriseMode}
          usageRefreshingAccountIds={usageRefreshingAccountIds}
          accountActionIds={accountActionIds}
          selectedLifecycleKeySet={selectedLifecycleKeySet}
          allFilteredSelected={allFilteredSelected}
          onAddAccount={() => onAddAccount()}
          onToggleVisibleSelection={onToggleVisibleSelection}
          onToggleAccountSelection={onToggleAccountSelection}
          onUploadSaved={onUploadSaved}
          onRefreshToken={onRefreshToken}
          onRecheckRemoteAccount={onRecheckRemoteAccount}
          onRefreshUsage={onRefreshUsage}
          onCapabilitiesChanged={onCapabilitiesChanged}
          onUnloadAccount={onUnloadAccount}
          onRoutingEnabledChange={onRoutingEnabledChange}
          onPublicRouteEnabledChange={onPublicRouteEnabledChange}
          onEditAccount={onEditAccount}
          onConfigurePrivateSpaces={onConfigurePrivateSpaces}
          onReplaceCredential={onReplaceCredential}
          onDeleteLocal={onDeleteLocal}
          onDeleteRemote={onDeleteRemote}
        />
      </section>
      {composerDialog}
    </div>
  );
}
