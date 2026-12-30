import { BizCodes } from "../../i18n/generated/biz-codes";
import { ApiErrorCode } from "../../constants/error-codes";
import {
  ACCOUNT_COMMAND_PHASE,
  ACCOUNT_COMMAND_TYPE,
  ACCOUNT_EGRESS_SOURCE,
  ACCOUNT_MAINTENANCE_PROBE_STATUS,
  ACCOUNT_PURPOSE,
  ACCOUNT_RECOVERY,
  ACCOUNT_TIER,
  AUTHORIZATION_STATE,
  CLIENT_CLEANUP_STATUS,
  CONCURRENCY_STATE,
  CREDENTIAL_AUTH_MODE,
  CREDENTIAL_STATE,
  EFFECTIVE_PROXY_KIND,
  LOCAL_LOGIN_BINDING_STATUS,
  LOCAL_LOGIN_PROVIDER,
  MAINTENANCE_OWNER,
  MODEL_CAPABILITY_STATUS,
  NETWORK_ROUTE_CIRCUIT_STATE,
  PARTNER_ACCOUNT_CIRCUIT_STATE,
  PROVIDER_CODE,
  QUOTA_STATE,
  QUOTA_WINDOW_OBSERVATION_STATUS,
  QUOTA_WINDOW_SCOPE_TYPE,
  RATE_LIMIT_STATE,
  REFRESH_OWNER,
  SERVING_REASON_DIMENSION,
  SERVING_REASON_EFFECT,
  SERVING_STATE,
  WORKER_CREDENTIAL_LOAD_STATE,
  WORKER_RUNTIME_STATE,
} from "../../constants/domain";
import { type FailureRecord, failureMessage } from "../../i18n/generated/resolve-error";
import i18n from "../../i18n";
import { OperationFailureHistory } from "../operations/operation-failure-history";
import { memo, useEffect, useRef, useState, type ReactNode } from "react";
import { AccountConnectionMetrics } from "./account-connection-metrics";
import {
  Activity,
  AlertCircle,
  Boxes,
  CheckCircle2,
  ChevronDown,
  CircleMinus,
  CircleHelp,
  Clock3,
  DoorOpen,
  HardDrive,
  History,
  Info,
  KeyRound,
  Laptop,
  MoreHorizontal,
  Pencil,
  Play,
  RotateCw,
  ServerOff,
  TriangleAlert,
  Trash2,
  UploadCloud,
  X
} from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import { CopyTextButton } from "../../components/ui/copy-text-button";
import { ModelIdCopy } from "../../components/ui/model-id-copy";
import { Popover, PopoverClose, PopoverContent, PopoverTrigger } from "../../components/ui/popover";
import { Progress } from "../../components/ui/progress";
import { OverflowTooltip } from "../../components/ui/overflow-tooltip";
import { Switch } from "../../components/ui/switch";
import { useRoutingHold } from "./use-routing-hold";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger
} from "../../components/ui/dropdown-menu";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "../../components/ui/table";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger
} from "../../components/ui/tooltip";
import {
  accountTierLabel,
  accountActionRecommendation,
  deploymentSynchronizationLabel,
  lifecyclePhaseLabel,
  lifecycleTone,
  accountStatusValueLabel,
  authorizationErrorCode,
  canRecheckRemoteAccount,
  effectiveAuthStatus,
  estimatedOAuthRefreshAt,
  formatPercentValue,
  hasAuthProblem,
  servingLabel,
  servingTone,
  isAwaitingInitialStatusCheck,
  isApiKeyLifecycleAccount,
  latestAccountCallAt,
  percentNumber,
  quotaCreditsBreakdown,
  quotaCreditsSummary,
  quotaWindowLabel,
  quotaWindowsWithRemaining,
  statusValueTone,
  workerCredentialLoadStatus,
  workerRuntimeStatus
} from "../../domain/account-lifecycle";
import {
  accountProviderGroupCode,
  channelDisplayNameFromCatalog,
  channelTypeLabelFromCatalog,
  providerDisplayNameFromCatalog
} from "../../domain/llm-provider-channel-catalog";
import {
  effortLevelLabel,
  groupModelsByEffortVariant,
  type EffortModelGroup
} from "../../domain/model-effort-variants";
import { type Translate } from "../../domain/llm-provider";
import { displayErrorCode } from "../../domain/partner-web-errors";
import { formatLocaleDateTime } from "../../i18n/format";
import { cn } from "../../lib/utils";
import { proxyExitLocation, resolveEffectiveProxy } from "../../domain/proxy-runtime";
import { getUploadAvailability } from "../../api";
import type {
  OAuthAccountView,
  AccountCommandView,
  PartnerLlmAccountLifecycleView,
  PartnerLlmAccountModelCapabilityView,
  PartnerLlmAccountProblem,
  PartnerLlmAccountServingReason,
  PartnerLlmAccountStatusSnapshotView,
  LlmProviderChannelTreeView,
  PartnerPrivateSpaceView,
  PartnerProxyView
} from "../../api";
import {
  cleanText,
  dedupeServingReasons,
  findMatchingProblemForModels,
  formatServingReasonsForCopy,
  isAccountAccessBlockReason,
  isIdentityVerificationReason,
  isSameText,
  isTosViolationReason,
  isUnclassifiedReason,
  resolveModelErrorPresentation,
  resolveServingReasonPresentation
} from "./account-error-presentation";
import { AccountConnectionTestDialog } from "./account-connection-test-dialog";
import { AccountCommandDetails } from "./account-command-details";
import { AccountBenefitsCell } from "./account-benefits-cell";
import { AccountErrorHistoryDialog, formatTime, operationLabel } from "./account-error-history-dialog";
import { AccountModelCapabilitiesDialog } from "./account-model-capabilities-dialog";
import { AccountRecheckDialog } from "./account-recheck-dialog";

function formatSubscriptionDateTime(value: number): string {
  return formatLocaleDateTime(value * 1_000, {
    year: "numeric",
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit"
  });
}

type AccountLifecycleListProps = {
  enterpriseMode?: boolean;
  items: PartnerLlmAccountLifecycleView[];
  allItems: PartnerLlmAccountLifecycleView[];
  providerChannels: LlmProviderChannelTreeView[];
  privateSpaces: PartnerPrivateSpaceView[];
  proxies: PartnerProxyView[];
  t: Translate;
  busy: boolean;
  loading?: boolean;
  authenticated: boolean;
  showAccountRole: boolean;
  usageRefreshingAccountIds: Set<string>;
  accountActionIds: Set<string>;
  selectedLifecycleKeySet: Set<string>;
  allFilteredSelected: boolean;
  onAddAccount: () => void;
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

export function AccountLifecycleList({
  enterpriseMode = false,
  items,
  allItems,
  providerChannels,
  privateSpaces,
  proxies,
  t,
  busy,
  loading = false,
  authenticated,
  showAccountRole,
  usageRefreshingAccountIds,
  accountActionIds,
  selectedLifecycleKeySet,
  allFilteredSelected,
  onAddAccount,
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
}: AccountLifecycleListProps) {
  const showQuota = !enterpriseMode && items.some(row => !isApiKeyLifecycleAccount(row));
  const [uploadAvailability, setUploadAvailability] = useState<boolean | null>(null);
  const hasStandardDeploymentActions = authenticated && items.some(
    (row) => row.local && row.actions.upload && (row.local.accountPurpose ?? row.remote?.accountPurpose) !== ACCOUNT_PURPOSE.MODERATION
  );
  const loadUploadAvailabilityRef = useRef<(() => Promise<void>) | null>(null);
  useEffect(() => {
    if (!hasStandardDeploymentActions) {
      loadUploadAvailabilityRef.current = null;
      setUploadAvailability(null);
      return;
    }
    let active = true;
    let pending = false;
    const load = async () => {
      if (pending || document.visibilityState === "hidden") return;
      pending = true;
      try {
        const available = await getUploadAvailability();
        if (active) setUploadAvailability(available);
      } catch (error) {
        if (active) setUploadAvailability(null);
        console.error("Worker deployment availability check failed", error);
      } finally {
        pending = false;
      }
    };
    loadUploadAvailabilityRef.current = load;
    const interval = window.setInterval(load, 30_000);
    document.addEventListener("visibilitychange", load);
    return () => {
      active = false;
      if (loadUploadAvailabilityRef.current === load) loadUploadAvailabilityRef.current = null;
      window.clearInterval(interval);
      document.removeEventListener("visibilitychange", load);
    };
  }, [hasStandardDeploymentActions]);
  useEffect(() => {
    if (!hasStandardDeploymentActions) return;
    void loadUploadAvailabilityRef.current?.();
  }, [hasStandardDeploymentActions, items]);
  const tableScrollRef = useRef<HTMLDivElement>(null);
  const [scrollEdges, setScrollEdges] = useState({ left: false, right: false });
  const [connectionTestLifecycleKey, setConnectionTestLifecycleKey] = useState<string | null>(null);
  const [errorHistoryLifecycleKey, setErrorHistoryLifecycleKey] = useState<string | null>(null);
  const [modelCapabilitiesLifecycleKey, setModelCapabilitiesLifecycleKey] = useState<string | null>(null);
  const [recheckLifecycleKey, setRecheckLifecycleKey] = useState<string | null>(null);

  useEffect(() => {
    const element = tableScrollRef.current;
    if (!element) {
      return;
    }
    const updateScrollEdges = () => {
      const maxScrollLeft = Math.max(0, element.scrollWidth - element.clientWidth);
      setScrollEdges({
        left: element.scrollLeft > 1,
        right: element.scrollLeft < maxScrollLeft - 1
      });
    };
    updateScrollEdges();
    element.addEventListener("scroll", updateScrollEdges, { passive: true });
    const resizeObserver = new ResizeObserver(updateScrollEdges);
    resizeObserver.observe(element);
    return () => {
      element.removeEventListener("scroll", updateScrollEdges);
      resizeObserver.disconnect();
    };
  }, [items.length]);

  const loadingState = (
    <div className="grid gap-3 p-4" role="status" aria-busy="true">
      <div className="h-10 animate-pulse rounded-md bg-muted/70" />
      <div className="h-14 animate-pulse rounded-md bg-muted/50" />
      <div className="h-14 animate-pulse rounded-md bg-muted/50" />
      <div className="h-14 animate-pulse rounded-md bg-muted/40" />
    </div>
  );

  const emptyState = (
    <div className="flex min-h-0 flex-1 items-center justify-center p-8">
      <div className="max-w-sm text-center">
        <div className="mx-auto mb-3 flex size-10 items-center justify-center rounded-md border bg-secondary text-secondary-foreground">
          <HardDrive className="size-5" />
        </div>
        <div className="text-sm font-medium text-foreground">{t("accounts:noMatchingTitle")}</div>
        <div className="mt-1 text-xs text-muted-foreground">
          {t(enterpriseMode ? "byok:emptyDescription" : "accounts:noMatchingDescription")}
        </div>
        <Button className="mt-4" size="sm" onClick={onAddAccount}>
          <UploadCloud className="size-4" />
          {t("accounts:addAccount")}
        </Button>
      </div>
    </div>
  );

  const privateSpaceNameById = new Map(privateSpaces.map((space) => [space.id, space.name]));
  const connectionTestRow = allItems.find((row) => row.lifecycleKey === connectionTestLifecycleKey) ?? null;
  const errorHistoryRow = allItems.find((row) => row.lifecycleKey === errorHistoryLifecycleKey) ?? null;
  const recheckRow = allItems.find((row) => row.lifecycleKey === recheckLifecycleKey) ?? null;
  const modelCapabilitiesRow = allItems.find((row) => row.lifecycleKey === modelCapabilitiesLifecycleKey) ?? null;

  return (
    <div
      ref={tableScrollRef}
      className={cn(
        "dashboard-table-scroll account-table-scroll bg-card",
        scrollEdges.left && "account-table-has-left-overflow",
        scrollEdges.right && "account-table-has-right-overflow"
      )}
    >
      {items.length ? <Table className="account-lifecycle-table">
        <TableHeader>
          <TableRow>
            <TableHead className="account-sticky-column account-sticky-select account-select-column">
              <Checkbox
                aria-label={t("accounts:selectVisible")}
                checked={allFilteredSelected}
                onCheckedChange={(checked) => onToggleVisibleSelection(checked === true)}
              />
            </TableHead>
            <TableHead className="account-sticky-column account-sticky-name account-name-column">
              {t("accounts:tableAccountName")}
            </TableHead>
            <TableHead className="account-provider-column">{t("accounts:tableProvider")}</TableHead>
            <TableHead className="account-channel-column">{t("accounts:tableChannel")}</TableHead>
            {showAccountRole ? (
              <TableHead className="account-purpose-column">{t("accounts:tableAccountPurpose")}</TableHead>
            ) : null}
            <TableHead className="account-proxy-column">{t("accounts:tableProxy")}</TableHead>
            <TableHead className="account-proxy-exit-column">{t("accounts:tableProxyExit")}</TableHead>
            <TableHead className="account-connection-column">{t("accounts:tableEgressConnect")}</TableHead>
            <TableHead className="account-routing-column">{t("accounts:routingEnabled")}</TableHead>
            {!enterpriseMode ? <>
            <TableHead className="account-public-route-column">{t("accounts:officialMarket")}</TableHead>
            <TableHead className="account-scope-column">{t("accounts:deliveryScope")}</TableHead>
            </> : null}
            <TableHead className="account-time-column">{t("accounts:tableLastCall")}</TableHead>
            <TableHead className="account-time-column">{t("accounts:createdAt")}</TableHead>
            <TableHead className="account-serving-column">
              <span className="inline-flex items-center gap-1">
                {t("accounts:tableRoutingStatus")}
                <TooltipProvider delayDuration={250}>
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <button
                        type="button"
                        aria-label={t("accounts:routingStatusHelp")}
                        className="inline-flex size-4 shrink-0 items-center justify-center text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                      >
                        <Info className="size-3.5" />
                      </button>
                    </TooltipTrigger>
                    <TooltipContent
                      side="top"
                      className="w-[28rem] max-w-[calc(100vw-2rem)] whitespace-normal break-words text-left normal-case"
                    >
                      <div className="grid gap-3">
                        <div>
                          <div className="font-semibold text-popover-foreground">
                            {t("accounts:routingStatusTooltipTitle")}
                          </div>
                          <p className="mt-1 text-muted-foreground">
                            {t("accounts:routingStatusTooltipIntro")}
                          </p>
                        </div>
                        <dl className="grid gap-2">
                          <StatusHelpRow
                            label={t("accounts:routingReady")}
                            description={t("accounts:routingReadyDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:routingPending")}
                            description={t("accounts:routingPendingDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:routingBlocked")}
                            description={t("accounts:routingBlockedDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:routingUnregistered")}
                            description={t("accounts:routingUnregisteredDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:routingRegistrationRequired")}
                            description={t("accounts:routingRegistrationRequiredDescription")}
                          />
                        </dl>
                        <p className="border-t border-border/70 pt-2 text-muted-foreground">
                          {t("accounts:routingStatusScopeNote")}
                        </p>
                      </div>
                    </TooltipContent>
                  </Tooltip>
                </TooltipProvider>
              </span>
            </TableHead>
            <TableHead className="account-concurrency-column">{t("accounts:tableConcurrency")}</TableHead>
            {showQuota && <TableHead className="account-quota-column">{t("accounts:tableQuotaStatus")}</TableHead>}
            <TableHead className="w-24">{t("accounts:tableAuthStatus")}</TableHead>
            <TableHead className="min-w-36">{t("accounts:tableWorkerRuntimeStatus")}</TableHead>
            <TableHead className="account-worker-load-column">
              <span className="inline-flex items-center gap-1">
                {t("accounts:tableWorkerCredentialStatus")}
                <TooltipProvider delayDuration={250}>
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <button
                        type="button"
                        aria-label={t("accounts:workerCredentialStatusHelp")}
                        className="inline-flex size-4 shrink-0 items-center justify-center text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                      >
                        <Info className="size-3.5" />
                      </button>
                    </TooltipTrigger>
                    <TooltipContent
                      side="top"
                      className="w-[28rem] max-w-[calc(100vw-2rem)] whitespace-normal break-words text-left normal-case"
                    >
                      <div className="grid gap-3">
                        <div>
                          <div className="font-semibold text-popover-foreground">
                            {t("accounts:workerCredentialStatusTooltipTitle")}
                          </div>
                          <p className="mt-1 text-muted-foreground">
                            {t("accounts:workerCredentialStatusTooltipIntro")}
                          </p>
                        </div>
                        <dl className="grid gap-2">
                          <StatusHelpRow
                            label={t("accounts:workerLoadLoaded")}
                            description={t("accounts:workerCredentialLoadedDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:workerLoadUnconfirmed")}
                            description={t("accounts:workerCredentialUnconfirmedDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:workerLoadMissing")}
                            description={t("accounts:workerCredentialMissingDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:workerLoadPending")}
                            description={t("accounts:workerCredentialPendingDescription")}
                          />
                          <StatusHelpRow
                            label={t("accounts:workerLoadSuperseded")}
                            description={t("accounts:workerCredentialSupersededDescription")}
                          />
                        </dl>
                        <p className="border-t border-border/70 pt-2 text-muted-foreground">
                          {t("accounts:workerCredentialStatusTooltipSecurity")}
                        </p>
                      </div>
                    </TooltipContent>
                  </Tooltip>
                </TooltipProvider>
              </span>
            </TableHead>
            <TableHead className="account-command-column">
              {t("accounts:tableAccountCommand")}
            </TableHead>
            <TableHead className="account-restricted-models-column">
              {t("accounts:tableRestrictedModels")}
            </TableHead>
            <TableHead className="account-sticky-column account-sticky-actions text-right">
              {t("accounts:tableActions")}
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {items.map((row) => (
            <AccountLifecycleTableRow
              key={row.lifecycleKey}
              row={row}
              enterpriseMode={enterpriseMode}
              providerChannels={providerChannels}
              privateSpaceNameById={privateSpaceNameById}
              proxies={proxies}
              t={t}
              busy={busy}
              rowBusy={Boolean(row.remote && accountActionIds.has(row.remote.credentialRegistrationId))}
              authenticated={authenticated}
              uploadAvailability={uploadAvailability}
              showAccountRole={showAccountRole}
              showQuota={showQuota}
              egressRechecking={Boolean(
                row.remote?.configuredEgressSource === ACCOUNT_EGRESS_SOURCE.PROXY
                  && !row.remote.egressVerifiedAt
                  && row.remote.maintenance?.probeStatus === ACCOUNT_MAINTENANCE_PROBE_STATUS.RUNNING
              )}
              usageRefreshing={Boolean(
                row.remote && usageRefreshingAccountIds.has(row.remote.credentialRegistrationId)
              )}
              selected={selectedLifecycleKeySet.has(row.lifecycleKey)}
              onToggleAccountSelection={onToggleAccountSelection}
              onUploadSaved={onUploadSaved}
              onRefreshToken={onRefreshToken}
              onRecheckRemoteAccount={(row) => setRecheckLifecycleKey(row.lifecycleKey)}
              onRefreshUsage={onRefreshUsage}
              onTestConnection={(row) => setConnectionTestLifecycleKey(row.lifecycleKey)}
              onViewModelCapabilities={(row) => setModelCapabilitiesLifecycleKey(row.lifecycleKey)}
              onViewErrors={(row) => setErrorHistoryLifecycleKey(row.lifecycleKey)}
              onUnloadAccount={onUnloadAccount}
              onRoutingEnabledChange={onRoutingEnabledChange}
              onPublicRouteEnabledChange={onPublicRouteEnabledChange}
              onEditAccount={onEditAccount}
              onConfigurePrivateSpaces={onConfigurePrivateSpaces}
              onReplaceCredential={onReplaceCredential}
              onDeleteLocal={onDeleteLocal}
              onDeleteRemote={onDeleteRemote}
            />
          ))}
        </TableBody>
      </Table> : loading ? loadingState : emptyState}
      <AccountConnectionTestDialog
        key={connectionTestLifecycleKey ?? "connection-test-closed"}
        providerChannels={providerChannels}
        row={connectionTestRow}
        t={t}
        onUpdated={onCapabilitiesChanged}
        onClose={() => setConnectionTestLifecycleKey(null)}
      />
      <AccountErrorHistoryDialog
        key={errorHistoryLifecycleKey ?? "error-history-closed"}
        row={errorHistoryRow}
        t={t}
        onClose={() => setErrorHistoryLifecycleKey(null)}
      />
      <AccountModelCapabilitiesDialog
        accountName={modelCapabilitiesRow?.displayName ?? ""}
        capability={modelCapabilitiesRow?.remote?.capability ?? null}
        currentProblems={modelCapabilitiesRow?.remote?.statusSnapshot.currentProblems ?? []}
        credentialRegistrationId={modelCapabilitiesRow?.remote?.credentialRegistrationId ?? ""}
        open={Boolean(modelCapabilitiesRow)}
        t={t}
        onCapabilitiesChanged={onCapabilitiesChanged}
        onClose={() => setModelCapabilitiesLifecycleKey(null)}
      />
      <AccountRecheckDialog
        key={recheckLifecycleKey ?? "recheck-closed"}
        row={recheckRow}
        t={t}
        onClose={() => setRecheckLifecycleKey(null)}
        onRecheck={onRecheckRemoteAccount}
      />
    </div>
  );
}

function AccountLifecycleTableRow({
  enterpriseMode,
  showQuota,
  row,
  providerChannels,
  privateSpaceNameById,
  proxies,
  t,
  busy,
  rowBusy,
  authenticated,
  uploadAvailability,
  showAccountRole,
  egressRechecking,
  usageRefreshing,
  selected,
  onToggleAccountSelection,
  onUploadSaved,
  onRefreshToken,
  onRecheckRemoteAccount,
  onRefreshUsage,
  onTestConnection,
  onViewModelCapabilities,
  onViewErrors,
  onUnloadAccount,
  onRoutingEnabledChange,
  onPublicRouteEnabledChange,
  onEditAccount,
  onConfigurePrivateSpaces,
  onReplaceCredential,
  onDeleteLocal,
  onDeleteRemote
}: {
  enterpriseMode: boolean;
  showQuota: boolean;
  row: PartnerLlmAccountLifecycleView;
  providerChannels: LlmProviderChannelTreeView[];
  privateSpaceNameById: Map<string, string>;
  proxies: PartnerProxyView[];
  t: Translate;
  busy: boolean;
  rowBusy: boolean;
  authenticated: boolean;
  uploadAvailability: boolean | null;
  showAccountRole: boolean;
  egressRechecking: boolean;
  usageRefreshing: boolean;
  selected: boolean;
  onToggleAccountSelection: (lifecycleKey: string, selected: boolean) => void;
  onUploadSaved: (accountKey: string) => void;
  onRefreshToken: (accountKey: string) => void;
  onRecheckRemoteAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onRefreshUsage: (credentialRegistrationId: string) => void;
  onTestConnection: (row: PartnerLlmAccountLifecycleView) => void;
  onViewModelCapabilities: (row: PartnerLlmAccountLifecycleView) => void;
  onViewErrors: (row: PartnerLlmAccountLifecycleView) => void;
  onUnloadAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onRoutingEnabledChange: (row: PartnerLlmAccountLifecycleView, enabled: boolean) => void;
  onPublicRouteEnabledChange: (row: PartnerLlmAccountLifecycleView, enabled: boolean) => void;
  onEditAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onConfigurePrivateSpaces: (row: PartnerLlmAccountLifecycleView) => void;
  onReplaceCredential: (row: PartnerLlmAccountLifecycleView) => void;
  onDeleteLocal: (account: OAuthAccountView) => void;
  onDeleteRemote: (row: PartnerLlmAccountLifecycleView) => void;
}) {
  const providerName = providerDisplayNameFromCatalog(accountProviderGroupCode(row), providerChannels, t, row.remote?.llmProviderName);
  const channelName = channelDisplayNameFromCatalog(row, providerChannels);
  const channelTypeLabel = channelTypeLabelFromCatalog(row, providerChannels, t);
  const localProxy = row.local?.proxy ? proxies.find((proxy) => proxy.proxyId === row.local?.proxy?.proxyId) : null;
  const effectiveProxy = resolveEffectiveProxy(row.local?.proxy?.proxyId, proxies);
  const configuredProxyExpired = Boolean(
    localProxy?.expiresAtUnix && localProxy.expiresAtUnix <= Date.now() / 1_000
  );
  const usingFallbackProxy = Boolean(
    configuredProxyExpired
    && effectiveProxy.kind === EFFECTIVE_PROXY_KIND.PROXY
    && effectiveProxy.proxy.proxyId !== row.local?.proxy?.proxyId
  );
  const displayedEgressSource = row.local?.egressSource ?? row.remote?.configuredEgressSource;
  const currentRemoteEgress = Boolean(row.remote?.egressVerifiedAt
    && row.remoteFactsCurrent
    && displayedEgressSource === row.remote.configuredEgressSource
    && !row.remote.serving.blockers.some((reason) => reason.dimension === SERVING_REASON_DIMENSION.EGRESS));
  const previousRemoteEgress = Boolean(row.remote
    && displayedEgressSource === row.remote.egressSource
    && (row.remote.observedExitIp || row.remote.observedExitCountry || row.remote.observedExitTimezone));
  const egressRefreshLabel = t(row.remote?.maintenance?.probeStatus === ACCOUNT_MAINTENANCE_PROBE_STATUS.RUNNING
    ? "accounts:egressRechecking" : "accounts:egressRecheckQueued");
  const authStatus = effectiveAuthStatus(row);
  const refreshEstimate = estimatedOAuthRefreshAt(row);
  const refreshEstimateOwner = row.remote ? row.remote.refreshOwner : row.local?.refreshOwner;
  const accountTier = !isApiKeyLifecycleAccount(row) && row.remote?.accountTier?.trim()
    ? accountTierLabel(row.remote.accountTier, row.remote.planName)
    : null;
  const hasSubscriptionObservation = Boolean(row.remote?.subscriptionObservedAt);
  const subscriptionExpiry = row.remote
    && row.remote.llmProviderCode.trim().toLowerCase() === PROVIDER_CODE.OPENAI
    && channelTypeLabel === t("accounts:channelTypeSubscription")
    && accountTier
    && row.remote.accountTier?.trim().toLowerCase() !== ACCOUNT_TIER.FREE
    ? !hasSubscriptionObservation
      ? t("accounts:subscriptionUnknown")
      : row.remote.subscriptionActive === false
        ? t("accounts:subscriptionEnded")
        : row.remote.subscriptionWillRenew && row.remote.subscriptionRenewalAtUnix
          && row.remote.subscriptionRenewalAtUnix * 1_000 > Date.now()
          ? t("accounts:subscriptionRenewsAt", { time: formatSubscriptionDateTime(row.remote.subscriptionRenewalAtUnix) })
          : row.remote.subscriptionExpiresAtUnix && row.remote.subscriptionExpiresAtUnix * 1_000 > Date.now()
            ? t("accounts:subscriptionExpiresAt", { time: formatSubscriptionDateTime(row.remote.subscriptionExpiresAtUnix) })
            : row.remote.subscriptionExpiresAtUnix && !row.remote.subscriptionWillRenew
              ? t("accounts:subscriptionEnded")
              : t("accounts:subscriptionActive")
    : null;
  const routingEnabled = Boolean(row.remote?.routingPolicyEnabled);
  const routingHeld = useRoutingHold(row.remote);
  const publicRouteEnabled = Boolean(row.remote?.publicRouteEnabled);
  const accountPurpose = row.local?.accountPurpose ?? row.remote?.accountPurpose ?? ACCOUNT_PURPOSE.STANDARD;
  const moderationAccount = accountPurpose === ACCOUNT_PURPOSE.MODERATION;
  const privateSpaceNames = row.remote?.privateSpaceIds.map(
    (privateSpaceId) => privateSpaceNameById.get(privateSpaceId) ?? t("accounts:privateSpaceUnavailable")
  ) ?? [];
  const visiblePrivateSpaceNames = privateSpaceNames.slice(0, 2);
  const remainingPrivateSpaceNames = privateSpaceNames.slice(2);
  const lastCallAt = latestAccountCallAt(row);
  const createdAt = row.local?.createdAtUnix
    ? new Date(row.local.createdAtUnix * 1_000).toISOString()
    : row.remote?.createdAt ?? null;
  const accountIdentity = accountIdentityLabel(row);
  const localLoginSource = row.local?.localLogin;
  const localLoginClientName = localLoginSource
    ? localLoginSource.provider === LOCAL_LOGIN_PROVIDER.CODEX
      ? "Codex"
      : localLoginSource.provider === LOCAL_LOGIN_PROVIDER.CLAUDE
        ? "Claude Code"
        : localLoginSource.provider === LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP
          ? "Claude Code Desktop"
          : localLoginSource.provider === LOCAL_LOGIN_PROVIDER.ANTIGRAVITY
            ? "Antigravity"
            : "Kiro"
    : null;
  const localLoginSourceLabel = localLoginSource
    ? t(
        localLoginSource.provider === LOCAL_LOGIN_PROVIDER.CODEX
          ? "accounts:localLogin.accountCodexSource"
          : localLoginSource.provider === LOCAL_LOGIN_PROVIDER.CLAUDE
            ? "accounts:localLogin.accountClaudeSource"
            : localLoginSource.provider === LOCAL_LOGIN_PROVIDER.CLAUDE_DESKTOP
              ? "accounts:localLogin.accountClaudeDesktopSource"
              : localLoginSource.provider === LOCAL_LOGIN_PROVIDER.ANTIGRAVITY
                ? "accounts:localLogin.accountAntigravitySource"
                : "accounts:localLogin.accountKiroSource"
      )
    : null;
  const workerCredentialStatus = workerCredentialLoadStatus(row, t);
  const loadedWorkerAccount = workerCredentialStatus.state === "loaded" ? row.remote : null;
  const workerStatus = workerRuntimeStatus(row, t);
  const authProblem = hasAuthProblem(row);
  const provisionOperation = row.accountCommand;
  const operationShowsError = provisionOperation
    && (provisionOperation.phase === ACCOUNT_COMMAND_PHASE.WAITING
      || provisionOperation.phase === ACCOUNT_COMMAND_PHASE.TERMINAL);
  const deploymentCommand = provisionOperation?.commandType === ACCOUNT_COMMAND_TYPE.ENSURE_DEPLOYED
    || provisionOperation?.commandType === ACCOUNT_COMMAND_TYPE.TEE_ROLLOUT;
  const uploadFailure = operationShowsError && provisionOperation.operationHistory.currentFailureAttemptId
    ? accountCommandFailure(provisionOperation)
    : undefined;
  const previousProofExpired = deploymentCommand && uploadFailure?.identity.bizCode === BizCodes.TRUST_ATTESTATION_STALE;
  const uploadError = uploadFailure && !previousProofExpired
    ? [failureMessage(i18n.resolvedLanguage, uploadFailure), uploadFailure.identity.protocolCode].filter(Boolean).join(" · ")
    : null;
  const uploadNextRetry = provisionOperation?.phase === ACCOUNT_COMMAND_PHASE.WAITING
    && provisionOperation.recovery === ACCOUNT_RECOVERY.TIMER
    && provisionOperation.nextAttemptAt != null
    ? t("accounts:operationNextRetry", {
        time: formatOperationRetryTime(provisionOperation.nextAttemptAt)
      })
    : null;
  const rowDisabled = busy || rowBusy;
  const syncingConfiguration = rowBusy
    || (provisionOperation?.commandType === ACCOUNT_COMMAND_TYPE.SYNC_CONFIGURATION
      && provisionOperation.phase === ACCOUNT_COMMAND_PHASE.RUNNING);
  const canRequestDeployment = Boolean(row.local && row.actions.upload);
  const waitingForWorker = !moderationAccount && canRequestDeployment && uploadAvailability === false;
  const readyToRedeploy = !moderationAccount && canRequestDeployment && uploadAvailability === true
    && (row.remote?.boundWorkerRetired || previousProofExpired);
  const manuallyOffline = row.remote?.workerDeploymentEnabled === false;
  const retryUpload = !manuallyOffline && deploymentCommand && operationShowsError;
  const showUnloadAction = row.actions.unload;
  const deploymentStatus = uploadError
    ? null
    : waitingForWorker
      ? { label: t("accounts:workerDeploymentWaiting"), detail: t("accounts:noDeployableWorkerDescription") }
      : readyToRedeploy
        ? { label: t("accounts:workerDeploymentPending"), detail: t("accounts:redeployAccountDescription") }
        : null;
  const showWaitingForWorkerBadge = waitingForWorker && !uploadError && row.workerRuntime?.state !== WORKER_RUNTIME_STATE.ONLINE;
  const authUnavailable = authStatus === AUTHORIZATION_STATE.AUTH_ERROR
    || authStatus === AUTHORIZATION_STATE.ACCESS_BLOCKED
    || authStatus === AUTHORIZATION_STATE.REFRESHING;
  const quotaPending = row.quota.state === QUOTA_STATE.PENDING_CHECK;
  const awaitingInitialStatusCheck = isAwaitingInitialStatusCheck(row);
  const authErrorCode = authProblem
    ? authorizationErrorCode(row)
    : null;
  const authIdentityVerificationRequired = row.authorization.reasons.some((reason) =>
    isIdentityVerificationReason(reason)
  );
  const authTosViolation = row.authorization.reasons.some((reason) =>
    isTosViolationReason(reason)
  );
  const authAccountAccessBlocked = authStatus === AUTHORIZATION_STATE.ACCESS_BLOCKED
    || row.authorization.reasons.some((reason) => isAccountAccessBlockReason(reason));
  const authPrimaryPresentation = row.authorization.reasons[0]
    ? resolveServingReasonPresentation(row.authorization.reasons[0], t)
    : null;
  const authStatusLabel = authErrorCode === ApiErrorCode.PARTNER_CLIENT_OAUTH_REFRESH_TOKEN_MISSING
    ? t("accounts:statusRefreshTokenMissing")
    : authIdentityVerificationRequired
      ? t("accounts:statusIdentityVerificationRequired")
      : authTosViolation
        ? t("accounts:statusTosViolation")
        : accountStatusValueLabel(authStatus, t, awaitingInitialStatusCheck);
  const authDetail = authIdentityVerificationRequired
    ? t("accounts:actionRecoverIdentityVerification")
    : authTosViolation
      ? t("accounts:actionRecoverTosViolation")
      : authAccountAccessBlocked
        ? t("accounts:actionRecoverAccountAccess")
        : authPrimaryPresentation
          ? authPrimaryPresentation.headline
          : authErrorCode
            ? displayErrorCode(authErrorCode)
            : authUnavailable
              ? t("accounts:authorizationUnavailableDescription")
              : null;
  const localCredentialDetail = row.credential.state === CREDENTIAL_STATE.REAUTHORIZATION_REQUIRED
    ? t(row.local?.refreshOwner === REFRESH_OWNER.OFFICIAL_CLIENT ? "accounts:localLogin.states.expired" : "accounts:localCredentialReauthorizationRequired")
    : null;
  const quotaStatus = row.quota.state;
  const quotaWindows = loadedWorkerAccount && !quotaPending
    ? quotaWindowsWithRemaining(loadedWorkerAccount.statusSnapshot, loadedWorkerAccount.credentialAuthMode)
    : [];
  const canRefreshUsage = Boolean(
    row.actions.refreshUsage
    && loadedWorkerAccount
    && authenticated
    && !rowDisabled
    && !usageRefreshing
  );
  return (
    <TableRow className={cn("group", selected && "bg-primary/10")}>
      <TableCell
        className={cn(
          "account-sticky-column account-sticky-select account-select-column transition-colors",
          selected && "account-sticky-selected"
        )}
      >
        <Checkbox
          aria-label={t("accounts:selectAccount", { account: row.displayName })}
          checked={selected}
          onCheckedChange={(checked) => onToggleAccountSelection(row.lifecycleKey, checked === true)}
        />
      </TableCell>
      <TableCell
        className={cn(
          "account-sticky-column account-sticky-name account-name-column transition-colors",
          selected && "account-sticky-selected"
        )}
      >
        <div className="min-w-0">
          <div className="whitespace-nowrap font-medium text-foreground">{row.displayName}</div>
          {localLoginSource && localLoginSourceLabel ? (
            <CellTooltip content={t("accounts:localLogin.accountSourceDescription", {
              client: localLoginClientName ?? localLoginSource.provider,
              status: t(`accounts:localLogin.labels.${localLoginSource.status}`)
            })}>
              <div className="mt-1 flex max-w-full flex-wrap items-center gap-x-1 gap-y-0.5 text-xs text-muted-foreground" tabIndex={0}>
                <Laptop className="size-3 shrink-0" aria-hidden="true" />
                <span className="min-w-0 break-words">{localLoginSourceLabel}</span>
                {!localLoginSource.enabled ? <span>· {t("accounts:localLogin.accountSyncStopped")}</span> : null}
              </div>
            </CellTooltip>
          ) : (row.local?.refreshOwner ?? row.remote?.refreshOwner) === REFRESH_OWNER.OFFICIAL_CLIENT ? (
            <div className="mt-1 text-xs text-muted-foreground">{t("accounts:localLogin.officialClientRenewal")}</div>
          ) : null}
          {localLoginSource?.enabled && (
            [
              LOCAL_LOGIN_BINDING_STATUS.AUTHORIZATION_REQUIRED,
              LOCAL_LOGIN_BINDING_STATUS.INVALID,
              LOCAL_LOGIN_BINDING_STATUS.UNAVAILABLE
            ] as readonly string[]
          ).includes(localLoginSource.status) ? (
            <CellTooltip content={t(`accounts:localLogin.states.${localLoginSource.status}`)}>
              <div className="mt-1 inline-flex items-center gap-1 text-xs text-amber-700 dark:text-amber-400" tabIndex={0}>
                <AlertCircle className="size-3 shrink-0" aria-hidden="true" />
                {t(`accounts:localLogin.labels.${localLoginSource.status}`)}
              </div>
            </CellTooltip>
          ) : null}
          {accountIdentity ? (
            <OverflowTooltip
              value={accountIdentity}
              className="mt-1 max-w-72 font-mono text-xs text-muted-foreground"
            />
          ) : null}
          {row.credential.state === CREDENTIAL_STATE.ABSENT ? (
            <CellTooltip content={[
              t("accounts:clientCredentialMissingDescription"),
              row.maintenanceOwner === MAINTENANCE_OWNER.OTHER_CLIENT ? t("accounts:clientCredentialMaintainedElsewhereDescription") : null
            ].filter(Boolean).join(" ")}>
              <div className="mt-1 text-xs text-muted-foreground">{t("accounts:clientCredentialMissing")}</div>
            </CellTooltip>
          ) : null}
          {!loadedWorkerAccount && localCredentialDetail ? (
            <CellTooltip content={localCredentialDetail}>
              <div className="mt-1 max-w-40 truncate text-xs font-medium text-destructive">
                {localCredentialDetail}
              </div>
            </CellTooltip>
          ) : null}
          {row.local && row.maintenanceOwner === MAINTENANCE_OWNER.OTHER_CLIENT ? (
            <CellTooltip content={t("accounts:clientCredentialMaintainedElsewhereDescription")}>
              <div className="mt-1 text-xs text-muted-foreground">{t("accounts:clientCredentialMaintainedElsewhere")}</div>
            </CellTooltip>
          ) : null}
        </div>
      </TableCell>
      <TableCell className="account-provider-column">
        <OverflowTooltip value={providerName} className="text-sm text-foreground" />
      </TableCell>
      <TableCell className="account-channel-column">
        <div className="min-w-0">
          <OverflowTooltip value={channelName} className="text-sm font-medium text-foreground" />
          {channelTypeLabel || accountTier ? (
            <div className="mt-1 flex min-w-0 flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
              {channelTypeLabel ? <span>{channelTypeLabel}</span> : null}
              {accountTier ? <span>{channelTypeLabel ? `· ${accountTier}` : accountTier}</span> : null}
            </div>
          ) : null}
          {subscriptionExpiry ? (
            <div className="mt-1 truncate text-xs text-muted-foreground">
              {subscriptionExpiry}
            </div>
          ) : null}
        </div>
      </TableCell>
      {showAccountRole ? (
        <TableCell className="account-purpose-column">
          {enterpriseMode ? <Badge tone="neutral">{t("nav:byok")}</Badge> : moderationAccount ? (
            <Badge tone="warning">{t("accounts:moderationAccount")}</Badge>
          ) : (
            <span className="text-sm text-muted-foreground">{t("accounts:standardAccount")}</span>
          )}
        </TableCell>
      ) : null}
      <TableCell className="account-proxy-column">
        {row.local?.proxy ? (
          <div className="grid min-w-0 gap-1.5">
            <div className="min-w-0">
              <div className="text-[11px] text-muted-foreground">{t("accounts:configuredProxy")}</div>
              <OverflowTooltip
                value={row.local.proxy.displayName}
                className="text-sm font-medium text-foreground"
              />
              {localProxy?.expiresAtUnix ? (
                <div className={configuredProxyExpired ? "mt-0.5 text-xs text-destructive" : "mt-0.5 text-xs text-muted-foreground"}>
                  {configuredProxyExpired
                    ? t("proxies:expired")
                    : t("accounts:proxyExpires", {
                        time: formatLocaleDateTime(localProxy.expiresAtUnix * 1_000)
                      })}
                </div>
              ) : null}
            </div>
            <div className="min-w-0 border-t border-border/60 pt-1.5">
              <div className="text-[11px] text-muted-foreground">{t("accounts:effectiveProxy")}</div>
              {effectiveProxy.kind === EFFECTIVE_PROXY_KIND.PROXY ? (
                <>
                  <OverflowTooltip
                    value={effectiveProxy.proxy.displayName}
                    className={usingFallbackProxy
                      ? "text-sm font-medium text-amber-700 dark:text-amber-400"
                      : "text-sm font-medium text-foreground"}
                  />
                  {usingFallbackProxy && effectiveProxy.proxy.expiresAtUnix ? (
                    <div className="mt-0.5 text-xs text-muted-foreground">
                      {t("accounts:proxyExpires", {
                        time: formatLocaleDateTime(effectiveProxy.proxy.expiresAtUnix * 1_000)
                      })}
                    </div>
                  ) : null}
                </>
              ) : effectiveProxy.kind === EFFECTIVE_PROXY_KIND.DIRECT ? (
                <span className="text-sm font-medium text-amber-700 dark:text-amber-400">
                  {t("accounts:directEgress")}
                </span>
              ) : (
                <span className="text-sm font-medium text-destructive">
                  {t("accounts:proxyUnavailable")}
                </span>
              )}
            </div>
          </div>
        ) : displayedEgressSource === ACCOUNT_EGRESS_SOURCE.PROXY || displayedEgressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY ? (
          <div className="min-w-0">
            <OverflowTooltip value={currentRemoteEgress && row.remote?.proxyDisplayName ? row.remote.proxyDisplayName : t("accounts:egressProxy")} className="text-sm font-medium text-foreground" />
          </div>
        ) : displayedEgressSource ? (
          <div>
          <span className="text-sm font-medium text-foreground">
            {displayedEgressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT
              ? t("accounts:partnerClientEgress")
              : t("accounts:workerEgress")}
          </span>
          {!currentRemoteEgress ? <div className="mt-0.5 text-xs text-muted-foreground">{egressRechecking ? egressRefreshLabel : t("accounts:egressUnknown")}</div> : null}
          </div>
        ) : egressRechecking ? (
          <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground">
            {row.remote?.maintenance?.probeStatus === ACCOUNT_MAINTENANCE_PROBE_STATUS.RUNNING && <RotateCw className="size-3.5 animate-spin" />}
            {egressRefreshLabel}
          </span>
        ) : (
          <span className="text-sm text-muted-foreground">{t("accounts:egressUnknown")}</span>
        )}
      </TableCell>
      <TableCell className="account-proxy-exit-column">
        {effectiveProxy.kind === EFFECTIVE_PROXY_KIND.PROXY ? (
          <div className="min-w-0 whitespace-nowrap">
            <div className="font-mono text-xs text-foreground">
              {effectiveProxy.proxy.observedExitIp ?? `${effectiveProxy.proxy.host}:${effectiveProxy.proxy.port}`}
            </div>
            <div className="mt-1 text-xs text-muted-foreground">
              {proxyExitLocation(effectiveProxy.proxy) || t("proxies:notObserved")}
            </div>
          </div>
        ) : (currentRemoteEgress || previousRemoteEgress) && row.remote && (row.remote.observedExitIp
          || row.remote?.observedExitCountry
          || row.remote?.observedExitRegion
          || row.remote?.observedExitTimezone) ? (
          <div className="min-w-0 whitespace-nowrap">
            <AccountObservedEgress
              ip={row.remote.observedExitIp}
              location={[row.remote.observedExitCountry, row.remote.observedExitRegion].filter(Boolean).join(" · ") || t("proxies:notObserved")}
              timezone={row.remote.observedExitTimezone}
              showClientEgressWarning={displayedEgressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT
                && row.remote.egressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT
                && row.remote.observedExitCountry === "CN"}
              t={t}
            />
            {!currentRemoteEgress && <div className="mt-1 text-xs text-muted-foreground">{t("accounts:egressPreviousObservation")}</div>}
          </div>
        ) : egressRechecking ? (
          <span className="text-sm text-muted-foreground">{egressRefreshLabel}</span>
        ) : (
          <span className="text-sm text-muted-foreground">-</span>
        )}
      </TableCell>
      <TableCell className="account-connection-column">
        <AccountConnectionMetrics row={row} t={t} />
      </TableCell>
      <TableCell className="account-routing-column">
        {moderationAccount ? (
          <span className="text-sm text-muted-foreground">-</span>
        ) : <div className="flex flex-col items-start gap-1">
          <Switch
            checked={routingEnabled}
            aria-busy={syncingConfiguration}
            disabled={rowDisabled || !authenticated || !row.actions.updateRouting || routingHeld}
            aria-label={t("accounts:routingEnabledFor", { account: row.displayName })}
            onCheckedChange={(enabled) => onRoutingEnabledChange(row, enabled)}
          />
          {syncingConfiguration ? <span className="text-xs text-muted-foreground">{t("accounts:operationRunning", { operation: t("accounts:operationSyncConfiguration") })}</span> : null}
          {routingHeld ? <span className="max-w-40 text-xs text-muted-foreground">
            {t("accounts:routingDisableAllowedAt", { time: new Date(row.remote!.routingDisableAllowedAt!).toLocaleString() })}
          </span> : null}
        </div>}
      </TableCell>
      {!enterpriseMode ? <>
      <TableCell className="account-public-route-column">
        {moderationAccount ? (
          <span className="text-sm text-muted-foreground">-</span>
        ) : <div className="flex flex-col items-start gap-1">
          <Switch
            checked={publicRouteEnabled}
            aria-busy={syncingConfiguration}
            disabled={rowDisabled || !authenticated || !row.actions.updateRouting || (publicRouteEnabled && routingHeld)}
            aria-label={t("accounts:officialMarketFor", { account: row.displayName })}
            onCheckedChange={(enabled) => onPublicRouteEnabledChange(row, enabled)}
          />
          {syncingConfiguration ? <span className="text-xs text-muted-foreground">{t("accounts:operationRunning", { operation: t("accounts:operationSyncConfiguration") })}</span> : null}
        </div>}
      </TableCell>
      <TableCell className="account-scope-column">
        {moderationAccount ? (
          <span className="text-sm text-muted-foreground">-</span>
        ) : <div className="min-w-0 text-xs">
          <div className="font-medium text-foreground">
            {privateSpaceNames.length ? t("accounts:privateSpaces") : t("accounts:noPrivateSpaces")}
          </div>
          {visiblePrivateSpaceNames.length ? (
            <div className="mt-1 grid gap-0.5 text-muted-foreground">
              {visiblePrivateSpaceNames.map((name, index) => (
                <div key={`${name}-${index}`} className="truncate">{name}</div>
              ))}
              {remainingPrivateSpaceNames.length ? (
                <TooltipProvider delayDuration={250}>
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="h-auto w-fit p-0 text-xs font-normal text-muted-foreground underline-offset-4 hover:bg-transparent hover:underline"
                      >
                        {t("accounts:privateSpaceMore", { count: remainingPrivateSpaceNames.length })}
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent
                      side="right"
                      align="start"
                      className="w-64 max-w-[calc(100vw-2rem)] whitespace-normal break-words text-left"
                    >
                      <div className="grid gap-1.5">
                        {remainingPrivateSpaceNames.map((name, index) => (
                          <div key={`${name}-${index}`}>{name}</div>
                        ))}
                      </div>
                    </TooltipContent>
                  </Tooltip>
                </TooltipProvider>
              ) : null}
            </div>
          ) : null}
        </div>}
      </TableCell>
      </> : null}
      <TableCell className="account-time-column">
        <AccountTime value={lastCallAt} empty={t("accounts:neverCalled")} />
      </TableCell>
      <TableCell className="account-time-column">
        <AccountTime value={createdAt} empty="-" />
      </TableCell>
      <TableCell className="account-serving-column">
        <AccountRoutingCell row={row} t={t} />
        <StatusObservation observedAt={row.remote?.statusSnapshot.lastObservedAt ?? null} remote={Boolean(row.remote)} t={t} />
        {row.remote?.networkRoutes?.some((route) => route.state === NETWORK_ROUTE_CIRCUIT_STATE.OPEN) ? (
          <span className="text-xs text-amber-600">{t("accounts:networkRouteOPEN")}</span>
        ) : null}
      </TableCell>
      <TableCell className="account-concurrency-column">
        {loadedWorkerAccount ? (
          <ConcurrencyGuardrailCell
            status={loadedWorkerAccount.statusSnapshot}
            concurrency={row.concurrency}
            rateLimit={row.rateLimit}
            t={t}
          />
        ) : (
          <span className="text-sm text-muted-foreground">-</span>
        )}
      </TableCell>
      {showQuota && <TableCell className="account-quota-column">
        {!loadedWorkerAccount || isApiKeyLifecycleAccount(row) ? <span className="text-sm text-muted-foreground">—</span> : <div className="min-w-0">
          <div className="flex items-center gap-2">
            <Badge tone={statusValueTone(quotaStatus)}>
              {accountStatusValueLabel(quotaStatus, t, awaitingInitialStatusCheck)}
            </Badge>
            <StatusReasonsButton reasons={row.quota.reasons} t={t} />
            <TooltipProvider delayDuration={250}>
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    type="button"
                    size="icon"
                    variant="outline"
                    className="size-7 shrink-0"
                    aria-label={t("accounts:refreshQuota")}
                    disabled={!canRefreshUsage}
                    onClick={() => onRefreshUsage(loadedWorkerAccount.credentialRegistrationId)}
                  >
                    <RotateCw className={cn("size-3.5", usageRefreshing && "animate-spin")} />
                  </Button>
                </TooltipTrigger>
                <TooltipContent side="top">
                  {usageRefreshing
                    ? t("accounts:refreshingQuota")
                    : canRefreshUsage
                      ? t("accounts:refreshQuotaDescription")
                        : authProblem || authUnavailable || quotaPending
                        ? t("accounts:quotaUnavailableDescription")
                        : t("accounts:refreshQuotaUnavailable")}
                </TooltipContent>
              </Tooltip>
            </TooltipProvider>
          </div>
          {row.remote?.accountPurpose === ACCOUNT_PURPOSE.STANDARD && [
            CREDENTIAL_AUTH_MODE.CODEX.toLowerCase(),
            CREDENTIAL_AUTH_MODE.CLAUDE_OAUTH.toLowerCase()
          ].includes(row.remote.credentialAuthMode.toLowerCase()) ? (
            <AccountBenefitsCell key={`${row.remote.credentialRegistrationId}:${row.remote.activeBindingId}:${row.remote.runtimeConfigRevision}`}
              accountId={row.remote.credentialRegistrationId} codex={row.remote.credentialAuthMode.toLowerCase() === CREDENTIAL_AUTH_MODE.CODEX.toLowerCase()}
              enabled={canRefreshUsage}
              canReadResult={authenticated && !rowDisabled}
              t={t} onUpdated={() => row.remote && onRefreshUsage(row.remote.credentialRegistrationId)} />
          ) : null}
          {quotaWindows.length ? (
            <div className="mt-1.5 space-y-1 text-xs text-muted-foreground">
              {quotaWindows.map((window, index) => {
                const sharedQuota = window.scopeType === QUOTA_WINDOW_SCOPE_TYPE.MODEL_GROUP;
                const group = window.upstreamLimitGroup;
                const startsGroup = sharedQuota && group && group !== quotaWindows[index - 1]?.upstreamLimitGroup;
                const remainingPercent = percentNumber(window.remainingPercent);
                const reservePercent = sharedQuota ? null : percentNumber(window.reservePercent);
                const usedPercent = percentNumber(window.usedPercent);
                const consumedPercent = usedPercent
                  ?? (remainingPercent == null ? 0 : 100 - remainingPercent);
                const distancePercent = remainingPercent == null || reservePercent == null
                  ? null
                  : Math.max(0, remainingPercent - reservePercent);
                const reached = reservePercent != null
                  && remainingPercent != null
                  && remainingPercent <= reservePercent;
                const creditsNotice = row.remote
                  && [
                    CREDENTIAL_AUTH_MODE.CODEX.toLowerCase(),
                    CREDENTIAL_AUTH_MODE.CODEX_PAT.toLowerCase()
                  ].includes(row.remote.credentialAuthMode.toLowerCase())
                  && quotaStatus === QUOTA_STATE.OK
                  && row.remote.statusSnapshot.quotaStatus === QUOTA_STATE.OK
                  && reservePercent == null
                  && (window.status === QUOTA_WINDOW_OBSERVATION_STATUS.EXHAUSTED || (remainingPercent != null && remainingPercent <= 0))
                  ? t("accounts:codexQuotaCreditsNotice")
                  : null;
                const windowName = quotaWindowLabel(window, t);
                const label = t("accounts:quotaWindowRemaining", {
                  window: windowName,
                  percent: formatPercentValue(window.remainingPercent)
                });
                const creditsSummary = quotaCreditsSummary(window.quotaDetail, t);
                const creditsBreakdown = quotaCreditsBreakdown(window.quotaDetail, t);
                const guardrailText = sharedQuota ? null : reservePercent == null
                  ? t("accounts:quotaGuardrailNotConfigured")
                  : reached
                    ? t("accounts:quotaGuardrailReached")
                    : t("accounts:quotaGuardrailDistance", {
                        reserve: formatPercentValue(reservePercent),
                        distance: formatPercentValue(distancePercent ?? 0)
                      });
                const detailHeader = [
                  label,
                  creditsSummary,
                  reservePercent == null
                    ? null
                    : t("accounts:quotaGuardrailReserve", { percent: formatPercentValue(reservePercent) }),
                  guardrailText,
                  creditsNotice
                ].filter(Boolean).join(" · ");
                const detail = creditsBreakdown.length
                  ? [detailHeader, ...creditsBreakdown].join("\n")
                  : detailHeader;
                const resetAtMillis = window.resetAt ? Date.parse(window.resetAt) : Number.NaN;
                return (
                  <div
                    key={`${window.windowId}:${window.scopeType}:${window.upstreamLimitGroup ?? ""}:${window.scopeModelId || window.scopeModelName || "account"}:${window.scopeSurface || "all"}`}
                    className="w-48"
                  >
                    {startsGroup ? <div className="pb-1 pt-2 font-medium text-foreground">{group}</div> : null}
                    <CellTooltip content={detail}>
                      <div className="whitespace-nowrap">{label}</div>
                    </CellTooltip>
                      <div className="relative isolate mt-1">
                        <Progress
                          aria-label={label}
                          className={cn(
                            "h-1.5",
                            reached && "bg-destructive/15 [&_[data-slot=progress-indicator]]:bg-destructive"
                          )}
                          value={Math.min(100, Math.max(0, consumedPercent))}
                        />
                        {reservePercent != null ? (
                          <GuardrailMarker
                            position={100 - reservePercent}
                            label={t("accounts:quotaGuardrailMarker", {
                              percent: formatPercentValue(reservePercent)
                            })}
                            reached={reached}
                          />
                        ) : null}
                      </div>
                      {creditsSummary ? (
                        <CellTooltip content={creditsBreakdown.length ? creditsBreakdown.join("\n") : detail}>
                          <div className="mt-1 truncate text-[11px] font-medium text-foreground/85 tabular-nums">
                            {creditsSummary}
                          </div>
                        </CellTooltip>
                      ) : null}
                      {guardrailText ? (
                        <div className={cn(
                          "mt-1 truncate text-[11px]",
                          reached ? "font-medium text-destructive" : "text-muted-foreground"
                        )}>
                          {guardrailText}
                        </div>
                      ) : null}
                      {creditsNotice ? (
                        <div className="mt-1 whitespace-normal break-words text-[11px] text-muted-foreground">
                          {creditsNotice}
                        </div>
                      ) : null}
                      {Number.isFinite(resetAtMillis) ? (
                        <div className="mt-1 truncate text-[11px] text-muted-foreground/80 tabular-nums">
                          {t("accounts:resetAt", {
                            time: formatLocaleDateTime(resetAtMillis, {
                              dateStyle: "short",
                              timeStyle: "medium"
                            })
                          })}
                        </div>
                      ) : null}
                  </div>
                );
              })}
            </div>
          ) : null}
        </div>}
      </TableCell>}
      <TableCell>
        {!loadedWorkerAccount ? <span className="text-sm text-muted-foreground">-</span> : <div className="min-w-0 max-w-full space-y-1">
          <div className="flex items-center gap-1.5">
            <Badge tone={statusValueTone(authStatus)}>
              {authStatusLabel}
            </Badge>
            <StatusReasonsButton reasons={row.authorization.reasons} fallback={authDetail} t={t} />
          </div>
          {refreshEstimate !== null ? (
            <CellTooltip content={t(
              refreshEstimateOwner === REFRESH_OWNER.OFFICIAL_CLIENT
                ? "accounts:estimatedRefreshOfficialHint"
                : row.remote ? "accounts:estimatedRefreshWorkerHint" : "accounts:estimatedRefreshLocalHint"
            )}>
              <div className="max-w-48 whitespace-normal text-xs leading-tight text-muted-foreground tabular-nums">
                {t("accounts:estimatedRefreshAt", {
                  time: formatLocaleDateTime(refreshEstimate, { dateStyle: "short", timeStyle: "short" })
                })}
              </div>
            </CellTooltip>
          ) : null}
          {authDetail && authDetail !== localCredentialDetail ? (
            <CellTooltip content={authDetail}>
              <div className="max-w-40 truncate text-xs text-muted-foreground">{authDetail}</div>
            </CellTooltip>
          ) : null}
          {localCredentialDetail ? (
            <CellTooltip content={localCredentialDetail}>
              <div className="max-w-40 truncate text-xs font-medium text-destructive">
                {localCredentialDetail}
              </div>
            </CellTooltip>
          ) : null}
        </div>}
      </TableCell>
      <TableCell className="min-w-36">
        <div className="grid justify-items-start gap-1">
          <div className="flex items-center gap-1.5">
            <Badge tone={showWaitingForWorkerBadge ? "warning" : workerStatus.tone}>
              {showWaitingForWorkerBadge ? t("accounts:noDeployableWorker") : workerStatus.label}
            </Badge>
            <StatusReasonsButton reasons={row.workerRuntime.reasons} t={t} detail={
              <>
                <p>{t("accounts:workerRuntimeOnlineHint")}</p>
                {row.workerRuntime.generation != null ? <p>{t("accounts:workerCurrentGeneration", { generation: row.workerRuntime.generation })}</p> : null}
                {row.remote?.attestedWorkerGeneration != null ? <p>{t("accounts:workerBindingGeneration", { generation: row.remote.attestedWorkerGeneration })}</p> : null}
              </>
            } />
          </div>
          {workerStatus.detail ? <span className="text-xs text-amber-600 dark:text-amber-400">{workerStatus.detail}</span> : null}
        </div>
      </TableCell>
      <TableCell className="account-worker-load-column">
        <WorkerCredentialState
          status={workerCredentialStatus}
          row={row}
          t={t}
        />
      </TableCell>
      <TableCell className="account-command-column overflow-hidden">
        <AccountCommandState
          command={provisionOperation}
          labelOverride={deploymentStatus?.label}
          detail={uploadError ?? deploymentStatus?.detail ?? uploadNextRetry}
          t={t}
        />
      </TableCell>
      <TableCell
        className="account-restricted-models-column"
      >
        <RestrictedModelsCell row={row} t={t} />
      </TableCell>
      <TableCell
        className={cn(
          "account-sticky-column account-sticky-actions transition-colors",
          selected && "account-sticky-selected"
        )}
      >
        <div className="flex items-center justify-end gap-1">
          {canRequestDeployment ? (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              className="h-8 grow gap-1.5 bg-secondary/60 px-2.5 hover:bg-secondary hover:text-foreground"
              disabled={!authenticated || rowDisabled || waitingForWorker}
              onClick={() => onUploadSaved(row.local!.accountKey)}
            >
              <UploadCloud className="size-4" />
              {t(retryUpload ? "common:retryUpload" : "common:upload")}
            </Button>
          ) : showUnloadAction ? (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              className="h-8 grow gap-1.5 bg-secondary/60 px-2.5 hover:bg-secondary hover:text-foreground"
              disabled={!authenticated || rowDisabled || routingHeld}
              title={routingHeld
                ? t("accounts:routingDisableAllowedAt", { time: new Date(row.remote!.routingDisableAllowedAt!).toLocaleString() })
                : undefined}
              onClick={() => onUnloadAccount(row)}
            >
              <ServerOff className="size-4" />
              {t("accounts:unloadWorkerAction")}
            </Button>
          ) : null}
          <AccountRowActions
            row={row}
            t={t}
            busy={rowDisabled}
            authenticated={authenticated}
            showUnloadAction={canRequestDeployment && showUnloadAction}
            onUnloadAccount={onUnloadAccount}
            onRecheckRemoteAccount={onRecheckRemoteAccount}
            onTestConnection={onTestConnection}
            onViewModelCapabilities={onViewModelCapabilities}
            onViewErrors={onViewErrors}
            onEditAccount={onEditAccount}
            onConfigurePrivateSpaces={onConfigurePrivateSpaces}
            onReplaceCredential={onReplaceCredential}
            onRefreshToken={onRefreshToken}
            onDeleteLocal={onDeleteLocal}
            onDeleteRemote={onDeleteRemote}
          />
        </div>
      </TableCell>
    </TableRow>
  );
}

function ConcurrencyGuardrailCell({
  status,
  concurrency,
  rateLimit,
  t
}: {
  status: PartnerLlmAccountStatusSnapshotView;
  concurrency: PartnerLlmAccountLifecycleView["concurrency"];
  rateLimit: PartnerLlmAccountLifecycleView["rateLimit"];
  t: Translate;
}) {
  const current = Math.max(0, status.currentConcurrency);
  const effectiveLimit = status.effectiveMaxConcurrency
    ?? status.configuredMaxConcurrency
    ?? status.maxConcurrency;
  const configuredLimit = status.configuredMaxConcurrency;
  const scaleLimit = Math.max(status.maxConcurrency ?? 0, configuredLimit ?? 0, effectiveLimit ?? 0);
  const atLimit = concurrency.state === CONCURRENCY_STATE.LIMITED
    || (effectiveLimit != null && effectiveLimit > 0 && current >= effectiveLimit);
  const rateLimited = rateLimit.state === RATE_LIMIT_STATE.RATE_LIMITED;
  const reasons = [...rateLimit.reasons, ...concurrency.reasons];
  const progress = scaleLimit > 0
    ? Math.min(100, Math.max(0, current / scaleLimit * 100))
    : null;
  const guardrailPosition = configuredLimit != null && configuredLimit > 0 && scaleLimit > 0
    ? configuredLimit / scaleLimit * 100
    : null;
  const limitLabel = configuredLimit != null
    ? t("accounts:concurrencyGuardrailLimit", { value: configuredLimit })
    : status.maxConcurrency != null
      ? t("accounts:concurrencyUpstreamCapacity", { value: status.maxConcurrency })
      : t("accounts:concurrencyNoGuardrail");
  const detail = [
    t("accounts:currentConcurrencyValue", { value: current }),
    status.maxConcurrency != null
      ? t("accounts:concurrencyUpstreamCapacity", { value: status.maxConcurrency })
      : null,
    configuredLimit != null
      ? t("accounts:concurrencyGuardrailLimit", { value: configuredLimit })
      : null,
    effectiveLimit != null
      ? t("accounts:concurrencyEffectiveLimit", { value: effectiveLimit })
      : null
  ].filter(Boolean).join(" · ");

  return (
    <div className="w-max min-w-0 cursor-default space-y-1.5">
      <div className="flex items-center gap-1.5">
        <CellTooltip content={detail}>
          <div className="flex items-center gap-2">
            <span className="inline-flex items-center gap-1.5 font-semibold tabular-nums text-foreground">
              <Activity className={atLimit ? "size-3.5 text-destructive" : "size-3.5 text-emerald-600 dark:text-emerald-400"} />
              {effectiveLimit != null ? `${current} / ${effectiveLimit}` : current}
            </span>
            <span className="inline-flex items-center gap-1">
              {rateLimited ? <Badge tone="danger">{t("accounts:statusRateLimited")}</Badge> : null}
              {atLimit ? <Badge tone="danger">{t("accounts:concurrencyFull")}</Badge> : null}
            </span>
          </div>
        </CellTooltip>
        <StatusReasonsButton reasons={reasons} t={t} />
      </div>
      {progress != null ? (
        <div className="relative isolate">
          <Progress
            value={progress}
            className={atLimit
              ? "h-1.5 bg-destructive/15 [&_[data-slot=progress-indicator]]:bg-destructive"
              : "h-1.5 bg-muted [&_[data-slot=progress-indicator]]:bg-emerald-600 dark:[&_[data-slot=progress-indicator]]:bg-emerald-400"}
          />
          {guardrailPosition != null ? (
            <GuardrailMarker
              position={guardrailPosition}
              label={t("accounts:concurrencyGuardrailMarker", { value: configuredLimit })}
              reached={atLimit}
            />
          ) : null}
        </div>
      ) : null}
      <div className="truncate text-[11px] text-muted-foreground">{limitLabel}</div>
    </div>
  );
}

function AccountObservedEgress({ ip, location, timezone, showClientEgressWarning, t }: {
  ip: string | null;
  location: string;
  timezone: string | null;
  showClientEgressWarning: boolean;
  t: Translate;
}) {
  const address = (
    <>
      {ip && <span className="block font-mono text-xs text-foreground">{ip}</span>}
      <span className={ip ? "mt-1 block text-xs text-muted-foreground" : "block text-xs text-foreground"}>
        {location}
      </span>
    </>
  );

  if (!timezone && !showClientEgressWarning) return address;

  return (
    <details className="group/egress w-fit">
      <summary className="flex cursor-pointer list-none items-start gap-1 rounded-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
        <span>{address}</span>
        {showClientEgressWarning && (
          <>
            <TriangleAlert aria-hidden="true" className="size-3.5 shrink-0 text-amber-700 dark:text-amber-400" />
            <span className="sr-only">{t("common:networkMainlandChinaExit")}</span>
          </>
        )}
        <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground group-open/egress:rotate-180" />
      </summary>
      {timezone && (
        <div className="mt-1 text-xs text-muted-foreground">
          {t("accounts:observedExitTimezone")} <span className="font-mono">{timezone}</span>
        </div>
      )}
      {showClientEgressWarning && (
        <p className="mt-1 max-w-44 whitespace-normal text-xs text-amber-700 dark:text-amber-400">
          {t("common:networkMainlandChinaExitHelp")}
        </p>
      )}
    </details>
  );
}

function AccountRowActions({
  row,
  t,
  busy,
  loading = false,
  authenticated,
  showUnloadAction,
  onUnloadAccount,
  onRecheckRemoteAccount,
  onTestConnection,
  onViewModelCapabilities,
  onViewErrors,
  onEditAccount,
  onConfigurePrivateSpaces,
  onReplaceCredential,
  onRefreshToken,
  onDeleteLocal,
  onDeleteRemote
}: {
  row: PartnerLlmAccountLifecycleView;
  t: Translate;
  busy: boolean;
  loading?: boolean;
  authenticated: boolean;
  showUnloadAction: boolean;
  onUnloadAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onRecheckRemoteAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onTestConnection: (row: PartnerLlmAccountLifecycleView) => void;
  onViewModelCapabilities: (row: PartnerLlmAccountLifecycleView) => void;
  onViewErrors: (row: PartnerLlmAccountLifecycleView) => void;
  onEditAccount: (row: PartnerLlmAccountLifecycleView) => void;
  onConfigurePrivateSpaces: (row: PartnerLlmAccountLifecycleView) => void;
  onReplaceCredential: (row: PartnerLlmAccountLifecycleView) => void;
  onRefreshToken: (accountKey: string) => void;
  onDeleteLocal: (account: OAuthAccountView) => void;
  onDeleteRemote: (row: PartnerLlmAccountLifecycleView) => void;
}) {
  const canRecheck = canRecheckRemoteAccount(row, authenticated, busy);
  const canTestConnection = row.actions.testConnection && authenticated && !busy;
  const routingHeld = useRoutingHold(row.remote);
  const routingHoldReason = routingHeld && row.remote?.routingDisableAllowedAt
    ? t("accounts:routingDisableAllowedAt", { time: new Date(row.remote.routingDisableAllowedAt).toLocaleString() })
    : undefined;
  const canDelete = row.actions.delete && !busy && !routingHeld;

  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button size="sm" variant="ghost" className="h-8 gap-1.5 px-2.5 text-muted-foreground">
          <MoreHorizontal className="size-4" />
          {t("accounts:tableActions")}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-max min-w-44 max-w-[calc(100vw-2rem)]">
        <DropdownMenuItem
          disabled={(!row.actions.edit && !row.actions.configureEgress) || busy || !authenticated}
          onSelect={() => window.requestAnimationFrame(() => onEditAccount(row))}
        >
          <Pencil className="size-4" />
          {t("accounts:editAccount")}
        </DropdownMenuItem>
        {row.remote?.accountPurpose !== ACCOUNT_PURPOSE.BYOK ? <>
        <DropdownMenuItem
          disabled={!row.actions.configurePrivateSpaces || busy || !authenticated}
          onSelect={() => {
            window.requestAnimationFrame(() => onConfigurePrivateSpaces(row));
          }}
        >
          <DoorOpen className="size-4" />
          {t("accounts:configurePrivateSpaces")}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem
          disabled={!row.actions.replaceCredential || busy}
          onSelect={() => onReplaceCredential(row)}
        >
          <KeyRound className="size-4" />
          {!row.local || row.maintenanceOwner === MAINTENANCE_OWNER.OTHER_CLIENT ? t("accounts:takeoverTitle") : t("accounts:updateCredential")}
        </DropdownMenuItem>
        </> : null}
        {row.actions.refreshToken && row.local ? (
          <DropdownMenuItem disabled={busy || !authenticated}
            onSelect={() => onRefreshToken(row.local!.accountKey)}>
            <RotateCw className="size-4" />
            {t("accounts:refreshTokenAndRecover")}
          </DropdownMenuItem>
        ) : null}
        {showUnloadAction ? (
          <CellTooltip content={routingHoldReason}>
            <span className="block">
              <DropdownMenuItem
                disabled={!authenticated || busy || routingHeld}
                onSelect={() => onUnloadAccount(row)}
              >
                <ServerOff className="size-4" />
                {t("accounts:unloadWorkerAction")}
              </DropdownMenuItem>
            </span>
          </CellTooltip>
        ) : null}
        <DropdownMenuSeparator />
        <DropdownMenuItem
          disabled={!canTestConnection}
          onSelect={() => window.requestAnimationFrame(() => onTestConnection(row))}
        >
          <Play className="size-4" />
          {t("accounts:connectionTest")}
        </DropdownMenuItem>
        <DropdownMenuItem
          disabled={!canRecheck}
          onSelect={() => onRecheckRemoteAccount(row)}
        >
          <Activity className="size-4" />
          {t("accounts:recheck")}
        </DropdownMenuItem>
        <DropdownMenuItem
          disabled={!row.actions.viewModelCapabilities || !authenticated}
          onSelect={() => window.requestAnimationFrame(() => onViewModelCapabilities(row))}
        >
          <Boxes className="size-4" />
          {t("accounts:modelCapabilitiesOpen")}
        </DropdownMenuItem>
        <DropdownMenuItem
          disabled={!row.actions.viewErrors || !authenticated}
          onSelect={() => window.requestAnimationFrame(() => onViewErrors(row))}
        >
          <History className="size-4" />
          {t("accounts:errorHistory")}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <CellTooltip content={row.actions.delete ? routingHoldReason : undefined}>
          <span className="block">
            <DropdownMenuItem
              disabled={!canDelete}
              onSelect={() => row.local ? onDeleteLocal(row.local) : onDeleteRemote(row)}
              className="text-destructive focus:text-destructive"
            >
              <Trash2 className="size-4" />
              {t("accounts:deleteAccount")}
            </DropdownMenuItem>
          </span>
        </CellTooltip>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function accountIdentityLabel(row: PartnerLlmAccountLifecycleView) {
  if (isApiKeyLifecycleAccount(row)) {
    return row.local?.credentialHint?.trim() || row.remote?.credentialHint?.trim() || null;
  }
  return row.local?.email?.trim() || row.remote?.accountEmail?.trim() || null;
}

function StatusHelpRow({
  label,
  description
}: {
  label: string;
  description: string;
}) {
  return (
    <div className="grid grid-cols-[6.5rem_minmax(0,1fr)] gap-2">
      <dt className="font-medium text-popover-foreground">{label}</dt>
      <dd className="text-muted-foreground">{description}</dd>
    </div>
  );
}

function CellTooltip({ content, children }: { content?: string; children: ReactNode }) {
  if (!content) {
    return children;
  }
  return (
    <TooltipProvider delayDuration={250}>
      <Tooltip>
        <TooltipTrigger asChild>{children}</TooltipTrigger>
        <TooltipContent className="whitespace-pre-wrap break-words">{content}</TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}

function GuardrailMarker({
  position,
  label,
  reached = false
}: {
  position: number;
  label: string;
  reached?: boolean;
}) {
  return (
    <TooltipProvider delayDuration={120}>
      <Tooltip>
        <TooltipTrigger asChild>
          <button
            type="button"
            aria-label={label}
            className="absolute top-1/2 h-5 w-3 -translate-x-1/2 -translate-y-1/2 cursor-help rounded-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            style={{ left: `${Math.min(100, Math.max(0, position))}%` }}
          >
            <span
              aria-hidden="true"
              className={cn(
                "absolute left-1/2 top-1/2 h-3.5 w-0.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-amber-600 ring-1 ring-background dark:bg-amber-400",
                reached && "bg-destructive dark:bg-destructive"
              )}
            />
          </button>
        </TooltipTrigger>
        <TooltipContent side="top" className="font-medium">
          {label}
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}

function StatusObservation({ observedAt, remote, t }: { observedAt: string | null; remote: boolean; t: Translate }) {
  return (
    <div className="mt-1 text-xs text-muted-foreground">
      <CellTooltip content={observedAt ? `${t("accounts:lastObservedAt", { time: formatTime(observedAt) })} · ${t("accounts:statusObservationHelp")}` : undefined}>
        <span className="block truncate">{observedAt ? t("accounts:lastObservedAt", { time: formatTime(observedAt) }) : t(remote ? "accounts:remoteNotObserved" : "accounts:notObserved")}</span>
      </CellTooltip>
    </div>
  );
}

function AccountTime({ value, empty }: { value: string | null; empty: string }) {
  if (!value) {
    return <span className="whitespace-nowrap text-xs text-muted-foreground">{empty}</span>;
  }
  const millis = Date.parse(value);
  if (!Number.isFinite(millis)) {
    return <span className="text-xs text-foreground">{value}</span>;
  }
  const date = new Date(millis);
  return (
    <CellTooltip content={date.toLocaleString()}>
      <div className="whitespace-nowrap text-xs">
      <div className="text-foreground">{date.toLocaleDateString()}</div>
      <div className="mt-0.5 text-muted-foreground">
        {date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
      </div>
      </div>
    </CellTooltip>
  );
}

function StatusReasonsButton({
  reasons,
  fallback,
  circuitLastReason,
  detail,
  t
}: {
  reasons: PartnerLlmAccountServingReason[];
  fallback?: string | null;
  circuitLastReason?: string | null;
  detail?: ReactNode;
  t: Translate;
}) {
  const cleanedCircuitReason = cleanText(circuitLastReason);
  const cleanedFallback = cleanText(fallback);
  const dedupedReasons = dedupeServingReasons(reasons, t, cleanedCircuitReason);

  if (!dedupedReasons.length && !cleanedFallback && !cleanedCircuitReason && !detail) {
    return null;
  }

  const blocking = dedupedReasons.some((reason) => reason.effect === SERVING_REASON_EFFECT.BLOCK);
  const attention = !blocking && dedupedReasons.some((reason) =>
    reason.effect === SERVING_REASON_EFFECT.WARNING || isUnclassifiedReason(reason)
  );
  const presentations = dedupedReasons.map((reason) => ({
    reason,
    presented: resolveServingReasonPresentation(reason, t, cleanedCircuitReason)
  }));

  const textAlreadyShown = (candidate: string | null) => {
    if (!candidate) return true;
    return presentations.some(({ presented }) =>
      isSameText(candidate, presented.headline)
      || isSameText(candidate, presented.contextNote)
      || isSameText(candidate, presented.rawMessage)
      || isSameText(candidate, presented.circuitReason)
    );
  };

  const extraCircuitReason = cleanedCircuitReason && !textAlreadyShown(cleanedCircuitReason)
    ? cleanedCircuitReason
    : null;
  const extraFallback = cleanedFallback
    && !isSameText(cleanedFallback, extraCircuitReason)
    && (!dedupedReasons.length || !textAlreadyShown(cleanedFallback))
    ? cleanedFallback
    : null;
  const copyText = formatServingReasonsForCopy(dedupedReasons, t, {
    fallback: extraFallback ?? cleanedFallback,
    circuitLastReason: extraCircuitReason ?? cleanedCircuitReason
  });
  const headerTitle = dedupedReasons.some((reason) => reason.evidence)
    ? t("accounts:statusUnresolvedProblems")
    : t("accounts:statusDetails");

  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          title={t("accounts:statusDetails")}
          aria-label={t("accounts:statusDetails")}
          className={cn(
            "inline-flex size-6 shrink-0 items-center justify-center rounded-full transition-colors",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            blocking
              ? "text-destructive hover:bg-destructive/10"
              : attention
                ? "text-amber-700 hover:bg-amber-500/10 dark:text-amber-400"
                : "text-muted-foreground hover:bg-muted hover:text-foreground"
          )}
        >
          <Info className="size-4" />
        </button>
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align="start"
        className="flex max-h-[min(32rem,calc(100vh-2rem))] w-[min(26rem,calc(100vw-2rem))] flex-col overflow-hidden p-0 text-left"
      >
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border/70 px-3 py-2">
          <span className="min-w-0 truncate text-xs font-semibold text-popover-foreground">
            {headerTitle}
          </span>
          <div className="flex shrink-0 items-center gap-1">
            {copyText ? (
              <CopyTextButton
                text={copyText}
                copyLabel={t("common:copy")}
                copiedLabel={t("common:copied")}
                showLabel
              />
            ) : null}
            <PopoverClose
              aria-label={t("common:close")}
              title={t("common:close")}
              className="inline-flex size-6 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <X className="size-3.5" />
            </PopoverClose>
          </div>
        </div>
        <div className="min-h-0 flex-1 select-text space-y-2.5 overflow-y-auto break-words px-3 py-2.5 text-xs leading-5">
          {presentations.map(({ reason, presented }, index) => {
            const evidence = reason.evidence;
            return (
              <div
                key={`${reason.dimension}:${reason.code}:${evidence?.eventId ?? index}`}
                className={cn("space-y-1.5", index > 0 && "border-t border-border/70 pt-2.5")}
              >
                <div className="flex flex-wrap items-start gap-1.5">
                  {presentations.length > 1 && index === 0 ? (
                    <Badge
                      tone={reason.effect === SERVING_REASON_EFFECT.BLOCK ? "danger" : "warning"}
                      className="mt-0.5 px-1.5 py-0 text-[10px]"
                    >
                      {t("accounts:primaryReasonBadge")}
                    </Badge>
                  ) : null}
                  {presented.unclassified ? (
                    <Badge
                      tone="warning"
                      className="mt-0.5 px-1.5 py-0 text-[10px]"
                    >
                      {t("accounts:problemKindUnclassified")}
                    </Badge>
                  ) : null}
                  {presented.identityVerificationRequired ? (
                    <Badge
                      tone="danger"
                      className="mt-0.5 px-1.5 py-0 text-[10px]"
                    >
                      {t("accounts:problemKindIdentityVerification")}
                    </Badge>
                  ) : null}
                  {presented.tosViolation ? (
                    <Badge
                      tone="danger"
                      className="mt-0.5 px-1.5 py-0 text-[10px]"
                    >
                      {t("accounts:problemKindTosViolation")}
                    </Badge>
                  ) : null}
                  <p className="min-w-0 flex-1 whitespace-pre-wrap break-words font-medium text-popover-foreground">
                    {presented.headline}
                  </p>
                </div>
                {presented.contextNote ? (
                  <p className="whitespace-pre-wrap break-words text-[11px] text-muted-foreground">
                    {presented.contextNote}
                  </p>
                ) : null}
                {presented.guidance ? (
                  <div className="rounded-md border border-amber-500/30 bg-amber-500/10 px-2.5 py-2 text-[11px] leading-4 text-amber-800 dark:text-amber-200">
                    {presented.guidance}
                  </div>
                ) : null}
                {presented.rawMessage ? (
                  <pre className="max-h-36 select-text overflow-y-auto whitespace-pre-wrap break-words rounded bg-muted/60 px-2 py-1.5 font-mono text-[11px] leading-4 text-popover-foreground">
                    {presented.rawMessage}
                  </pre>
                ) : null}
                {presented.circuitReason ? (
                  <pre className="max-h-36 select-text overflow-y-auto whitespace-pre-wrap break-words rounded bg-muted/60 px-2 py-1.5 font-mono text-[11px] leading-4 text-popover-foreground">
                    {presented.circuitReason}
                  </pre>
                ) : null}
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-muted-foreground">
                  {presented.codes.map((code) => (
                    <code key={code} className="break-all rounded bg-muted/50 px-1 py-px font-mono">
                      {code}
                    </code>
                  ))}
                  {presented.bizCode != null ? (
                    <span className="font-mono">#{presented.bizCode}</span>
                  ) : null}
                  {presented.upstreamStatusCode != null ? (
                    <Badge
                      tone={presented.upstreamStatusCode >= 400 ? "danger" : "neutral"}
                      className="px-1.5 py-0 font-mono text-[10px]"
                    >
                      HTTP {presented.upstreamStatusCode}
                    </Badge>
                  ) : null}
                  {presented.upstreamErrorCode ? (
                    <span className="inline-flex min-w-0 items-center gap-1">
                      <span>{t("accounts:upstreamErrorCode")}:</span>
                      <code className="break-all rounded bg-muted/50 px-1 py-px font-mono text-popover-foreground">
                        {presented.upstreamErrorCode}
                      </code>
                    </span>
                  ) : null}
                </div>
                {evidence ? (
                  <div className="space-y-0.5 text-[11px] text-muted-foreground">
                    <p>{t("accounts:errorOperation")}: {operationLabel(evidence.operationType, t)}</p>
                    <p>{t("accounts:errorOccurredAt")}: <time dateTime={evidence.occurredAt}>{formatTime(evidence.occurredAt)}</time></p>
                  </div>
                ) : null}
                {presented.upstreamBody != null ? (
                  <div className="min-w-0 pt-0.5">
                    <div className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                      <span>{t("accounts:upstreamBody")}</span>
                      <CopyTextButton
                        text={presented.upstreamBody}
                        copyLabel={t("common:copy")}
                        copiedLabel={t("common:copied")}
                        showLabel
                      />
                    </div>
                    <pre className="mt-1 max-h-52 select-text overflow-y-auto whitespace-pre-wrap break-all rounded-md bg-muted/70 p-2 font-mono text-[11px] leading-5 [overflow-wrap:anywhere]">
                      {presented.upstreamBody || t("accounts:noUpstreamBody")}
                    </pre>
                  </div>
                ) : null}
              </div>
            );
          })}
          {extraCircuitReason ? (
            <div className={cn("space-y-1", presentations.length > 0 && "border-t border-border/70 pt-2")}>
              <div className="text-[11px] font-medium text-muted-foreground">{t("accounts:healthLastReason")}</div>
              <pre className="max-h-36 select-text overflow-y-auto whitespace-pre-wrap break-words rounded bg-muted/60 px-2 py-1.5 font-mono text-[11px] leading-4 text-popover-foreground">
                {extraCircuitReason}
              </pre>
            </div>
          ) : null}
          {extraFallback ? (
            <div className={cn(
              "whitespace-pre-wrap break-words text-popover-foreground",
              (presentations.length > 0 || extraCircuitReason) && "border-t border-border/70 pt-2"
            )}>
              {extraFallback}
            </div>
          ) : null}
          {detail}
        </div>
      </PopoverContent>
    </Popover>
  );
}

function AccountRoutingCell({
  row,
  t
}: {
  row: PartnerLlmAccountLifecycleView;
  t: Translate;
}) {
  const deletion = row.remote?.deletion;
  if (deletion) {
    const detail = deletion.clientCleanupStatus === CLIENT_CLEANUP_STATUS.REJECTED
      ? t("accounts:deletionRejected")
      : deletion.workerCleanupPending && deletion.clientCleanupStatus === CLIENT_CLEANUP_STATUS.PENDING
        ? t("accounts:deletionWaitingBoth")
        : deletion.workerCleanupPending
          ? t("accounts:deletionWaitingWorker")
          : deletion.clientCleanupStatus === CLIENT_CLEANUP_STATUS.PENDING
            ? t("accounts:deletionWaitingClient")
            : t("accounts:deletionFinalizing");
    return (
      <div className="min-w-0 max-w-48 space-y-1.5">
        <Badge tone={deletion.clientCleanupStatus === CLIENT_CLEANUP_STATUS.REJECTED ? "danger" : "warning"}>
          {t("accounts:deletionInProgress")}
        </Badge>
        <div className="line-clamp-2 text-xs leading-4 text-muted-foreground" title={detail}>{detail}</div>
        <OperationFailureHistory history={deletion.operationHistory} />
        {deletion.workerCleanupOperations.map((history, index) => <OperationFailureHistory key={history.attempts[0]?.operationId ?? index} history={history} />)}
      </div>
    );
  }
  const tone = servingTone(row);
  const label = servingLabel(row, t);

  const primaryReason = row.remote?.serving.primaryReason;
  const rawReasons: PartnerLlmAccountServingReason[] = [
    ...(primaryReason ? [primaryReason] : []),
    ...(row.remote?.serving.blockers ?? []),
    ...(row.remote?.serving.warnings ?? [])
  ];
  const circuit = row.remote?.circuit;
  const activeCircuitLastReason = circuit && (
    !circuit.available
    || circuit.state !== PARTNER_ACCOUNT_CIRCUIT_STATE.CLOSED
    || rawReasons.some((reason) => reason.dimension === SERVING_REASON_DIMENSION.CIRCUIT)
  )
    ? cleanText(circuit.lastReason)
    : null;

  const reasons = dedupeServingReasons(rawReasons, t, activeCircuitLastReason);
  const primaryPresentation = reasons[0]
    ? resolveServingReasonPresentation(reasons[0], t, activeCircuitLastReason)
    : null;
  const maintenance = row.remote?.maintenance;
  const activeMaintenanceMessage = maintenance && (
    row.remote?.serving.state !== SERVING_STATE.READY
    || rawReasons.some((reason) => reason.dimension === SERVING_REASON_DIMENSION.PROBE)
  )
    ? cleanText(maintenance.message)
    : null;
  const fallbackDetail = cleanText(row.summary.message)
    ?? activeMaintenanceMessage
    ?? activeCircuitLastReason;
  const phaseLabel = lifecyclePhaseLabel(row, t);
  const showPhaseLine = !primaryPresentation && !isSameText(phaseLabel, label);

  const inlineHeadline = primaryPresentation && !isSameText(primaryPresentation.headline, label)
    ? primaryPresentation.headline
    : !primaryPresentation && fallbackDetail && !isSameText(fallbackDetail, label) && !isSameText(fallbackDetail, phaseLabel)
      ? fallbackDetail
      : null;

  const inlineRawHint = primaryPresentation
    ? [
        primaryPresentation.upstreamStatusCode != null ? `HTTP ${primaryPresentation.upstreamStatusCode}` : null,
        primaryPresentation.upstreamErrorCode,
        primaryPresentation.rawMessage ?? primaryPresentation.circuitReason
      ]
        .filter((part): part is string => Boolean(part))
        .join(" · ") || null
    : null;
  const showRawHint = Boolean(inlineRawHint && !isSameText(inlineRawHint, inlineHeadline));

  const identityVerificationBlocked = reasons.some((reason) => isIdentityVerificationReason(reason));
  const tosViolationBlocked = reasons.some((reason) => isTosViolationReason(reason));
  const accountAccessBlocked = row.authorization.state === AUTHORIZATION_STATE.ACCESS_BLOCKED
    || reasons.some((reason) => isAccountAccessBlockReason(reason));
  const unclassifiedProblem = Boolean(primaryPresentation?.unclassified)
    || reasons.some((reason) => isUnclassifiedReason(reason));
  const recommendation = accountActionRecommendation(row, t);
  const recoveryText = row.summary.recovery !== ACCOUNT_RECOVERY.NONE
    ? (row.summary.userActionRequired
      ? recommendation.description
      : t(`accounts:accountCommandRecovery.${row.summary.recovery}`))
    : identityVerificationBlocked
      ? t("accounts:actionRecoverIdentityVerification")
      : tosViolationBlocked
        ? t("accounts:actionRecoverTosViolation")
        : accountAccessBlocked
          ? t("accounts:actionRecoverAccountAccess")
          : null;
  const showRecoveryLine = Boolean(
    recoveryText
    && !isSameText(recoveryText, label)
    && !isSameText(recoveryText, phaseLabel)
    && !isSameText(recoveryText, inlineHeadline)
    && !isSameText(recoveryText, inlineRawHint)
    && !isSameText(recoveryText, primaryPresentation?.rawMessage)
    && !isSameText(recoveryText, primaryPresentation?.circuitReason)
    && !isSameText(recoveryText, fallbackDetail)
  );

  return (
    <div className="min-w-0 max-w-56 space-y-1.5">
      <div className="flex flex-wrap items-center gap-1.5">
        <Badge tone={tone}>{label}</Badge>
        {unclassifiedProblem ? (
          <Badge tone="warning" className="px-1.5 py-0 text-[10px]">
            {t("accounts:problemKindUnclassified")}
          </Badge>
        ) : null}
        <StatusReasonsButton
          reasons={reasons}
          fallback={fallbackDetail}
          circuitLastReason={activeCircuitLastReason}
          t={t}
        />
      </div>
      {showPhaseLine ? (
        <div className="text-xs font-medium" title={row.summary.code}>
          {t("accounts:lifecyclePhase", { phase: phaseLabel })}
        </div>
      ) : null}
      {inlineHeadline ? (
        <div className="line-clamp-2 break-words text-xs leading-4 text-muted-foreground" title={inlineHeadline}>
          {inlineHeadline}
        </div>
      ) : null}
      {showRawHint ? (
        <div className="line-clamp-2 break-words font-mono text-[11px] leading-4 text-muted-foreground/90" title={inlineRawHint ?? undefined}>
          {inlineRawHint}
        </div>
      ) : null}
      {showRecoveryLine ? (
        <div
          className={cn(
            "break-words text-xs leading-4",
            identityVerificationBlocked
              ? "whitespace-normal font-medium text-amber-700 dark:text-amber-400"
              : lifecycleTone(row) === "danger"
                ? "line-clamp-2 text-destructive"
                : "line-clamp-2 text-muted-foreground"
          )}
          title={recoveryText ?? undefined}
        >
          {recoveryText}
        </div>
      ) : null}
    </div>
  );
}

const MAX_TIMEOUT_MILLIS = 2_147_483_647;
const cooldownClockListeners = new Set<() => void>();
let cooldownClockTimer: number | null = null;
let cooldownClockNowMillis = Date.now();

function subscribeCooldownSecondClock(listener: () => void) {
  cooldownClockListeners.add(listener);
  if (cooldownClockTimer === null) {
    cooldownClockNowMillis = Date.now();
    cooldownClockTimer = window.setInterval(() => {
      cooldownClockNowMillis = Date.now();
      for (const notify of cooldownClockListeners) {
        notify();
      }
    }, 1_000);
  }
  return () => {
    cooldownClockListeners.delete(listener);
    if (cooldownClockListeners.size === 0 && cooldownClockTimer !== null) {
      window.clearInterval(cooldownClockTimer);
      cooldownClockTimer = null;
    }
  };
}

const ModelCircuitCooldownLabel = memo(function ModelCircuitCooldownLabel({
  openedUntilMillis,
  t
}: {
  openedUntilMillis: number;
  t: Translate;
}) {
  const [nowMillis, setNowMillis] = useState(() => Date.now());
  const remainingMillis = Number.isFinite(openedUntilMillis) ? openedUntilMillis - nowMillis : 0;
  const remainingSeconds = remainingMillis > 0 ? Math.ceil(remainingMillis / 1_000) : 0;
  const needsSecondTick = remainingSeconds > 0 && remainingSeconds <= 3_600;
  const coarseBucket = remainingSeconds > 3_600
    ? (remainingSeconds >= 86_400 ? Math.floor(remainingSeconds / 3_600) : Math.floor(remainingSeconds / 60))
    : 0;

  useEffect(() => {
    setNowMillis(Date.now());
  }, [openedUntilMillis]);

  useEffect(() => {
    if (!needsSecondTick) return;
    return subscribeCooldownSecondClock(() => setNowMillis(cooldownClockNowMillis));
  }, [needsSecondTick]);

  useEffect(() => {
    if (!Number.isFinite(openedUntilMillis) || coarseBucket === 0) return;
    const currentNow = Date.now();
    const currentRemainingMillis = openedUntilMillis - currentNow;
    if (currentRemainingMillis <= 0) {
      setNowMillis(currentNow);
      return;
    }
    const currentRemainingSeconds = Math.ceil(currentRemainingMillis / 1_000);
    if (currentRemainingSeconds <= 3_600) {
      setNowMillis(currentNow);
      return;
    }
    const nextBoundarySeconds = currentRemainingSeconds >= 86_400
      ? Math.floor(currentRemainingSeconds / 3_600) * 3_600 - 1
      : Math.floor(currentRemainingSeconds / 60) * 60 - 1;
    const delayMillis = Math.min(
      Math.max(50, currentRemainingMillis - nextBoundarySeconds * 1_000),
      MAX_TIMEOUT_MILLIS
    );
    const timer = window.setTimeout(() => setNowMillis(Date.now()), delayMillis);
    return () => window.clearTimeout(timer);
  }, [openedUntilMillis, coarseBucket]);

  const cooldownActive = remainingSeconds > 0;
  const cooldownLabel = cooldownActive
    ? t("accounts:modelCircuitRemaining", {
        remaining: formatCooldownRemaining(remainingSeconds, t)
      })
    : t("accounts:modelCircuitReadyToRetry");

  return (
    <div className={cn(
      "mt-0.5 truncate pl-3 text-[11px]",
      cooldownActive ? "text-amber-700 dark:text-amber-400" : "text-muted-foreground"
    )}>
      {cooldownLabel}
    </div>
  );
});

const ModelRestrictionTooltipTiming = memo(function ModelRestrictionTooltipTiming({
  openedUntilMillis,
  t
}: {
  openedUntilMillis: number;
  t: Translate;
}) {
  const [nowMillis, setNowMillis] = useState(() => Date.now());
  const cooldownActive = Number.isFinite(openedUntilMillis) && openedUntilMillis > nowMillis;

  useEffect(() => {
    setNowMillis(Date.now());
  }, [openedUntilMillis]);

  useEffect(() => {
    if (!Number.isFinite(openedUntilMillis)) return;
    const remainingMillis = openedUntilMillis - Date.now();
    if (remainingMillis <= 0) return;
    const delayMillis = Math.min(remainingMillis + 50, MAX_TIMEOUT_MILLIS);
    const timer = window.setTimeout(() => setNowMillis(Date.now()), delayMillis);
    return () => window.clearTimeout(timer);
  }, [openedUntilMillis, nowMillis]);

  const timingLabel = cooldownActive
    ? t("accounts:modelCircuitUntil", {
        time: formatLocaleDateTime(openedUntilMillis, {
          dateStyle: "medium",
          timeStyle: "medium"
        })
      })
    : t("accounts:modelCircuitReadyToRetry");

  return (
    <div className="flex items-center gap-2 border-t border-border/70 bg-muted/40 px-3 py-2 text-[11px] text-muted-foreground">
      {cooldownActive
        ? <Clock3 className="size-3.5 shrink-0" />
        : <RotateCw className="size-3.5 shrink-0" />}
      <span className="min-w-0 leading-4">{timingLabel}</span>
    </div>
  );
});

const RestrictedModelsCell = memo(function RestrictedModelsCell({
  row,
  t
}: {
  row: PartnerLlmAccountLifecycleView;
  t: Translate;
}) {
  const renderNowMillis = Date.now();
  const restrictedOrCircuitModels = row.remote?.capability?.models.filter((model) => {
    const openedUntilMillis = model.openedUntil ? Date.parse(model.openedUntil) : Number.NaN;
    return model.status === MODEL_CAPABILITY_STATUS.RESTRICTED
      || model.status === MODEL_CAPABILITY_STATUS.UNAVAILABLE
      || (Number.isFinite(openedUntilMillis) && openedUntilMillis > renderNowMillis);
  }) ?? [];

  if (!restrictedOrCircuitModels.length) {
    return <span className="text-sm text-muted-foreground">-</span>;
  }

  const currentProblems = row.remote?.statusSnapshot.currentProblems ?? [];
  const restrictedGroups = groupModelsByEffortVariant(restrictedOrCircuitModels);
  const visibleGroups = restrictedGroups.slice(0, 2);
  const remainingGroups = restrictedGroups.slice(2);
  return (
    <div className="min-w-0 space-y-1.5">
      {visibleGroups.map((group) => {
        const openedUntilMillis = group.variants
          .map((model) => (model.openedUntil ? Date.parse(model.openedUntil) : Number.NaN))
          .filter((millis) => Number.isFinite(millis))
          .sort((left, right) => right - left)[0] ?? Number.NaN;
        const hasUnavailable = group.variants.some((model) => model.status === MODEL_CAPABILITY_STATUS.UNAVAILABLE);
        return (
          <ModelRestrictionTooltip
            key={group.key}
            group={group}
            currentProblems={currentProblems}
            openedUntilMillis={openedUntilMillis}
            t={t}
          >
            <div
              role="button"
              tabIndex={0}
              onKeyDown={(event) => {
                if ((event.key === "Enter" || event.key === " ") && event.target === event.currentTarget) {
                  event.preventDefault();
                  event.currentTarget.click();
                }
              }}
              className="-mx-1.5 min-w-0 cursor-pointer rounded px-1.5 py-1 transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <div className="flex min-w-0 items-center gap-1.5">
                <span
                  className={cn(
                    "size-1.5 shrink-0 rounded-full",
                    hasUnavailable ? "bg-red-500" : "bg-amber-500"
                  )}
                />
                <span className="truncate text-xs font-medium text-foreground">
                  {group.displayName}
                </span>
              </div>
              <ModelIdCopy
                modelId={group.modelId}
                copyLabel={t("common:copyModelId")}
                copiedLabel={t("common:copied")}
                className="mt-0.5 pl-3"
              />
              {group.aggregated ? (
                <div className="mt-0.5 flex flex-wrap gap-1 pl-3">
                  {group.variants.map((variant) => (
                    <span
                      key={variant.model}
                      className="rounded border border-border/70 bg-muted/40 px-1 py-px text-[10px] font-medium text-muted-foreground"
                    >
                      {effortLevelLabel(variant.effortVariant?.effort ?? "")}
                    </span>
                  ))}
                </div>
              ) : null}
              <ModelCircuitCooldownLabel openedUntilMillis={openedUntilMillis} t={t} />
            </div>
          </ModelRestrictionTooltip>
        );
      })}
      {remainingGroups.length ? (
        <CellTooltip
          content={remainingGroups
            .map((group) => {
              const tiers = group.aggregated
                ? ` (${group.variants.map((variant) => effortLevelLabel(variant.effortVariant?.effort ?? "")).join(" · ")})`
                : "";
              return `${group.displayName}${tiers} · ${group.modelId}`;
            })
            .join("\n")}
        >
          <div className="w-fit cursor-default text-[11px] text-muted-foreground">
            {t("accounts:restrictedModelsMore", { count: remainingGroups.length })}
          </div>
        </CellTooltip>
      ) : null}
    </div>
  );
});

function ModelRestrictionTooltip({
  group,
  currentProblems,
  openedUntilMillis,
  t,
  children
}: {
  group: EffortModelGroup<PartnerLlmAccountModelCapabilityView>;
  currentProblems: PartnerLlmAccountProblem[];
  openedUntilMillis: number;
  t: Translate;
  children: ReactNode;
}) {
  const hasUnavailable = group.variants.some((model) => model.status === MODEL_CAPABILITY_STATUS.UNAVAILABLE);
  const primaryModel = group.variants.find((model) => model.errorCode || model.reason) ?? group.defaultVariant;
  const matchedProblem = findMatchingProblemForModels(
    currentProblems,
    group.variants.map((variant) => variant.model),
    group.modelId,
    group.variants.map((variant) => variant.errorCode)
  );
  const presentation = resolveModelErrorPresentation(primaryModel, matchedProblem, t);
  const variantPresentations = group.aggregated
    ? group.variants.map((variant) => {
        const variantProblem = findMatchingProblemForModels(
          currentProblems,
          [variant.model],
          variant.effortVariant?.baseModel ?? group.modelId,
          [variant.errorCode]
        );
        return {
          variant,
          presented: resolveModelErrorPresentation(variant, variantProblem, t)
        };
      })
    : [];
  const hasDistinctVariantReasons = group.aggregated
    && new Set(
      variantPresentations.map(({ presented }) =>
        `${presented.headline}|${presented.rawReason ?? ""}|${presented.errorCode ?? ""}`
      )
    ).size > 1;
  const statusLabel = hasUnavailable
    ? t("accounts:modelCapabilityStatusUnavailable")
    : t("accounts:modelCapabilityStatusRestricted");
  const statusTone = hasUnavailable ? "danger" : "warning";

  return (
    <Popover>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent
        side="left"
        align="center"
        className="flex max-h-[min(32rem,calc(100vh-2rem))] w-[min(24rem,calc(100vw-2rem))] flex-col overflow-hidden p-0 text-left"
      >
        <div className="flex shrink-0 items-start justify-between gap-2 border-b border-border/70 px-3 py-2.5">
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-semibold leading-5 text-popover-foreground">
              {group.displayName}
            </div>
            <div className="mt-0.5 truncate font-mono text-[11px] leading-4 text-muted-foreground">
              {group.modelId}
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-1">
            <Badge tone={statusTone}>{statusLabel}</Badge>
            <CopyTextButton
              text={presentation.copyText}
              copyLabel={t("common:copy")}
              copiedLabel={t("common:copied")}
            />
            <PopoverClose
              aria-label={t("common:close")}
              title={t("common:close")}
              className="inline-flex size-6 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <X className="size-3.5" />
            </PopoverClose>
          </div>
        </div>
        <div className="min-h-0 flex-1 select-text overflow-y-auto">
          {group.aggregated ? (
            <div className="space-y-1.5 border-b border-border/70 px-3 py-2">
              {variantPresentations.map(({ variant, presented }) => (
                <div key={variant.model} className="space-y-0.5 text-[11px]">
                  <div className="flex items-center justify-between gap-2">
                    <span className="min-w-0 truncate font-mono text-popover-foreground">
                      {variant.model}
                    </span>
                    <Badge
                      tone={variant.status === MODEL_CAPABILITY_STATUS.UNAVAILABLE ? "danger" : "warning"}
                      className="px-1.5 py-0 text-[10px]"
                    >
                      {effortLevelLabel(variant.effortVariant?.effort ?? "")}
                    </Badge>
                  </div>
                  {hasDistinctVariantReasons ? (
                    <div className="whitespace-pre-wrap break-words text-[11px] leading-4 text-muted-foreground">
                      {[presented.headline, presented.rawReason].filter(Boolean).join(" · ")}
                    </div>
                  ) : null}
                </div>
              ))}
            </div>
          ) : null}
          <div className="space-y-2 px-3 py-2.5">
            <div className="text-[11px] font-medium text-muted-foreground">
              {t("accounts:healthLastReason")}
            </div>
            <p className="whitespace-pre-wrap break-words text-xs font-medium leading-5 text-popover-foreground">
              {presentation.headline}
            </p>
            {presentation.rawReason ? (
              <pre className="max-h-36 select-text overflow-y-auto whitespace-pre-wrap break-words rounded bg-muted/60 px-2 py-1.5 font-mono text-[11px] leading-4 text-popover-foreground">
                {presentation.rawReason}
              </pre>
            ) : null}
            {presentation.problemMessage ? (
              <pre className="max-h-36 select-text overflow-y-auto whitespace-pre-wrap break-words rounded bg-muted/60 px-2 py-1.5 font-mono text-[11px] leading-4 text-popover-foreground">
                {presentation.problemMessage}
              </pre>
            ) : null}
            {presentation.errorCode || presentation.upstreamStatusCode != null || presentation.upstreamErrorCode ? (
              <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
                {presentation.errorCode ? (
                  <code className="break-all rounded bg-muted/50 px-1 py-px font-mono">
                    {presentation.errorCode}
                  </code>
                ) : null}
                {presentation.upstreamStatusCode != null ? (
                  <Badge
                    tone={presentation.upstreamStatusCode >= 400 ? "danger" : "neutral"}
                    className="px-1.5 py-0 font-mono text-[10px]"
                  >
                    HTTP {presentation.upstreamStatusCode}
                  </Badge>
                ) : null}
                {presentation.upstreamErrorCode ? (
                  <span className="inline-flex min-w-0 items-center gap-1">
                    <span>{t("accounts:upstreamErrorCode")}:</span>
                    <code className="break-all rounded bg-muted/50 px-1 py-px font-mono text-popover-foreground">
                      {presentation.upstreamErrorCode}
                    </code>
                  </span>
                ) : null}
              </div>
            ) : null}
            {presentation.upstreamBody != null ? (
              <div className="min-w-0 pt-0.5">
                <div className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                  <span>{t("accounts:upstreamBody")}</span>
                  <CopyTextButton
                    text={presentation.upstreamBody}
                    copyLabel={t("common:copy")}
                    copiedLabel={t("common:copied")}
                    showLabel
                  />
                </div>
                <pre className="mt-1 max-h-48 select-text overflow-y-auto whitespace-pre-wrap break-all rounded-md bg-muted/70 p-2 font-mono text-[11px] leading-5 [overflow-wrap:anywhere]">
                  {presentation.upstreamBody || t("accounts:noUpstreamBody")}
                </pre>
              </div>
            ) : null}
          </div>
        </div>
        <ModelRestrictionTooltipTiming openedUntilMillis={openedUntilMillis} t={t} />
      </PopoverContent>
    </Popover>
  );
}

function formatCooldownRemaining(totalSeconds: number, t: Translate) {
  if (totalSeconds < 60) {
    return t("accounts:healthCooldownRemainingSeconds", { seconds: totalSeconds });
  }
  if (totalSeconds < 3_600) {
    return t("accounts:healthCooldownRemainingMinutes", {
      minutes: Math.floor(totalSeconds / 60),
      seconds: totalSeconds % 60
    });
  }
  if (totalSeconds < 86_400) {
    return t("accounts:healthCooldownRemainingHours", {
      hours: Math.floor(totalSeconds / 3_600),
      minutes: Math.floor((totalSeconds % 3_600) / 60)
    });
  }
  return t("accounts:healthCooldownRemainingDays", {
    days: Math.floor(totalSeconds / 86_400),
    hours: Math.floor((totalSeconds % 86_400) / 3_600)
  });
}

function formatOperationRetryTime(unixSeconds: number) {
  return new Date(unixSeconds * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit"
  });
}

function accountCommandFailure(operation: NonNullable<PartnerLlmAccountLifecycleView["accountCommand"]>) {
  let failure: FailureRecord | null | undefined = operation.operationHistory.attempts.find(attempt => attempt.attemptId === operation.operationHistory.currentFailureAttemptId)?.failure;
  while (failure?.causes?.length) failure = failure.causes[failure.causes.length - 1];
  return failure;
}

function WorkerCredentialState({
  status,
  row,
  t
}: {
  status: ReturnType<typeof workerCredentialLoadStatus>;
  row: PartnerLlmAccountLifecycleView;
  t: Translate;
}) {
  const iconClassName = cn(
    "size-4 shrink-0",
    status.tone === "success"
      ? "text-emerald-600 dark:text-emerald-400"
      : status.tone === "warning"
        ? "text-amber-600 dark:text-amber-400"
        : status.tone === "danger"
          ? "text-destructive"
          : "text-muted-foreground"
  );
  const icon = status.state === WORKER_CREDENTIAL_LOAD_STATE.LOADED
    ? <CheckCircle2 className={iconClassName} />
    : status.state === WORKER_CREDENTIAL_LOAD_STATE.UNCONFIRMED
      ? <CircleHelp className={iconClassName} />
      : status.state === WORKER_CREDENTIAL_LOAD_STATE.DELETING
        ? <RotateCw className={cn(iconClassName, "animate-spin")} />
        : status.state === WORKER_CREDENTIAL_LOAD_STATE.REMOVED
          ? <CircleMinus className={iconClassName} />
          : status.state === WORKER_CREDENTIAL_LOAD_STATE.MISSING || status.state === WORKER_CREDENTIAL_LOAD_STATE.NOT_DEPLOYED
            ? <ServerOff className={iconClassName} />
            : status.state === WORKER_CREDENTIAL_LOAD_STATE.PENDING || status.state === WORKER_CREDENTIAL_LOAD_STATE.SUPERSEDED
              ? <Clock3 className={iconClassName} />
              : <HardDrive className={iconClassName} />;
  return (
    <div className="min-w-0 space-y-1.5">
      <div className="flex min-w-0 items-center gap-2">
        {icon}
        <span className="min-w-0 flex-1 whitespace-normal break-words text-sm font-medium text-foreground">{status.label}</span>
      </div>
      <div className="flex items-center gap-1 text-xs text-muted-foreground">
        <span>{t("accounts:deploymentSynchronization", { state: deploymentSynchronizationLabel(row, t) })}</span>
        <StatusReasonsButton reasons={row.deployment.reasons} t={t} detail={row.remote || row.local ? (
          <>
            <p className="font-medium">{deploymentSynchronizationLabel(row, t)}</p>
            <p className="text-muted-foreground">{t(`accounts:deploymentDescriptions.${row.deployment.state}`)}</p>
          </>
        ) : null} />
      </div>
    </div>
  );
}

function AccountCommandState({
  command,
  labelOverride,
  detail,
  t
}: {
  command: AccountCommandView | null;
  labelOverride?: string;
  detail: string | null;
  t: Translate;
}) {
  if (!command && !labelOverride) {
    return <span className="text-xs text-muted-foreground">{t("accounts:accountCommandIdle")}</span>;
  }

  const label = labelOverride ?? (command && accountCommandStatusLabel(command, t));
  return (
    <div className="min-h-20 min-w-0 space-y-1">
      <div className="flex min-w-0 items-center gap-1.5 text-sm text-foreground">
        {labelOverride ? (
          <Clock3 className="size-4 shrink-0 text-amber-600 dark:text-amber-400" />
        ) : command?.phase === ACCOUNT_COMMAND_PHASE.RUNNING ? (
          <RotateCw className="size-4 shrink-0 animate-spin text-amber-600 dark:text-amber-400" />
        ) : command?.phase === ACCOUNT_COMMAND_PHASE.SUCCEEDED ? (
          <CheckCircle2 className="size-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
        ) : command?.phase === ACCOUNT_COMMAND_PHASE.TERMINAL ? (
          <TriangleAlert className="size-4 shrink-0 text-destructive" />
        ) : (
          <Clock3 className="size-4 shrink-0 text-muted-foreground" />
        )}
        <span className="min-w-0 font-medium leading-5">{label}</span>
        {command ? <AccountCommandDetails command={command} label={accountCommandStatusLabel(command, t)} t={t} /> : null}
      </div>

      {detail ? (
        <CellTooltip content={detail}>
          <div className="mt-1 line-clamp-2 break-words text-xs text-muted-foreground">{detail}</div>
        </CellTooltip>
      ) : null}
    </div>
  );
}

function accountCommandStatusLabel(command: AccountCommandView, t: Translate) {
  const operation = operationName(command.commandType, t);
  switch (command.phase) {
    case ACCOUNT_COMMAND_PHASE.QUEUED:
      return t("accounts:operationPending", { operation });
    case ACCOUNT_COMMAND_PHASE.RUNNING:
      return t("accounts:operationRunning", { operation });
    case ACCOUNT_COMMAND_PHASE.WAITING:
      return command.recovery === ACCOUNT_RECOVERY.TIMER
        ? t("accounts:operationRetryWaitWithAction", { operation, count: command.attemptCount })
        : t(`accounts:accountCommandRecovery.${command.recovery}`);
    case ACCOUNT_COMMAND_PHASE.TERMINAL:
      return t("accounts:operationFailedWithAction", { operation });
    case ACCOUNT_COMMAND_PHASE.SUCCEEDED:
      return t("accounts:operationSucceeded", { operation });
    case ACCOUNT_COMMAND_PHASE.SUPERSEDED:
      return t("accounts:operationSuperseded", { operation });
    case ACCOUNT_COMMAND_PHASE.CANCELLED:
      return t("accounts:operationCancelled", { operation });
  }
}

function operationName(commandType: AccountCommandView["commandType"], t: Translate) {
  switch (commandType) {
    case ACCOUNT_COMMAND_TYPE.DELETE_ACCOUNT:
      return t("accounts:operationDeleteAccount");
    case ACCOUNT_COMMAND_TYPE.SYNC_CONFIGURATION:
      return t("accounts:operationSyncConfiguration");
    case ACCOUNT_COMMAND_TYPE.TEE_ROLLOUT:
      return t("accounts:operationRestoreWorkerBinding");
    case ACCOUNT_COMMAND_TYPE.ENSURE_DEPLOYED:
      return t("accounts:operationRestoreAccount");
  }
}
