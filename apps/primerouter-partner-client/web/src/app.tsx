import { browserError, desktopLoginCapability, getAntigravityOAuthSession, recheckPartnerInstanceAccess } from "./api";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent
} from "react";
import { Navigate, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { ApiKeyGate } from "./features/access/api-key-gate";
import { InstanceAccessGate, SessionCheckOverlay } from "./features/access/session-check-overlay";
import { AccountComposerDialog } from "./features/accounts/account-composer";
import { UploadTargetDialog } from "./features/accounts/upload-target-dialog";
import { AccountFileImportDialog } from "./features/accounts/account-file-import-dialog";
import { ConfirmOutboundDomainsDialog } from "./features/accounts/confirm-outbound-domains-dialog";
import {
  buildManualApiKeyRequests,
  CredentialSaveStageError,
  exchangeLlmProviderOAuthCredential,
  generateLlmProviderOAuthUrl,
  importCodexCredential,
  importKiroOAuthCredential,
  pollKiroOAuthDeviceFlow,
  queueNewlySavedCredential,
  saveCredentialRequests,
  startKiroOAuthDeviceFlow
} from "./features/accounts/account-commands";
import {
  AccountEditDialog,
  type AccountEditSettings
} from "./features/accounts/account-edit-dialog";
import { AccountPrivateSpacesDialog } from "./features/accounts/account-private-spaces-dialog";
import { isRoutingHeld } from "./features/accounts/use-routing-hold";
import {
  AccountBulkEditDialog,
  type AccountBulkEditSettings
} from "./features/accounts/account-bulk-edit-dialog";
import { AccountWorkbenchView } from "./features/accounts/account-workbench-view";
import { AccountErrorHistoryView } from "./features/accounts/account-error-history-view";
import { ProxyManagementView } from "./features/proxies/proxy-management-view";
import { ProxyDialog } from "./features/proxies/proxy-dialog";
import { ProxyAccountsDialog } from "./features/proxies/proxy-accounts-dialog";
import { ProxyQualityDialog } from "./features/proxies/proxy-quality-dialog";
import { ProxyImportResultDialog } from "./features/proxies/proxy-import-result-dialog";
import { ProxyBatchUpdateDialog } from "./features/proxies/proxy-batch-update-dialog";
import { ProxyDataDialog } from "./features/proxies/proxy-data-dialog";
import { ProxyCopyDialog } from "./features/proxies/proxy-copy-dialog";
import { ClashNodesPage } from "./features/proxies/clash-nodes-page";
import { desktopMihomoAvailable } from "./api/desktop-mihomo";
import { saveJsonFile } from "./api/save-json-file";
import { TeeTrustView } from "./features/trust/tee-trust-view";
import {
  ACCOUNT_CONFIRM_ACTION,
  ACCOUNT_EGRESS_SOURCE,
  ACCOUNT_ISSUE_FILTER,
  ACCOUNT_PURPOSE,
  ACCOUNT_ROUTING_FILTER,
  ACCOUNT_SCOPE_FILTER,
  ACCOUNT_SORT,
  APP_VIEW,
  CREDENTIAL_IMPORT_FORMAT,
  CREDENTIAL_SETUP_METHOD,
  CREDENTIAL_SOURCE_TYPE,
  FILTER_ALL,
  MAINTENANCE_OWNER,
  OAUTH_LOGIN_SESSION_STATUS,
  PARTNER_INSTANCE_ACCESS,
  PROVIDER_CODE,
  REFRESH_OWNER,
  SESSION_CHECK_STATE,
} from "./constants/domain";
import { PartnerWebErrorCode } from "./constants/error-codes";
import { BizCodes } from "./i18n/generated/biz-codes";
import { useAccountComposer } from "./features/accounts/use-account-composer";
import { useAccountSelection } from "./features/accounts/use-account-selection";
import {
  ConfirmAccountActionDialog,
  deleteAccountAction,
  deleteLifecycleAccountAction,
  deleteSelectedAccountsAction,
  type PendingAccountAction
} from "./features/accounts/confirm-account-action-dialog";
import { appViewForPath, appViewPath, type AppView } from "./features/shell/app-route";
import { ClearLocalDataDialog } from "./features/shell/clear-local-data-dialog";
import {
  statusText,
  statusTone
} from "./features/shell/app-shell";
import {
  PartnerShell,
  type ShellNotice
} from "./features/shell/partner-shell";
import {
  deletePartnerLlmAccount,
  provisionPartnerByokAccount,
  setPartnerByokAccountEnabled,
  deletePartnerByokAccount,
  type AccountEgress,
  deleteRemotePartnerLlmAccount,
  clearLocalPartnerData,
  provisionSavedPartnerLlmAccount,
  unloadWorkerCredential,
  refreshPartnerLlmAccountToken,
  loginPartnerSession,
  logoutPartnerSession,
  recheckRemotePartnerLlmAccount,
  refreshRemotePartnerLlmAccountUsage,
  updateRemotePartnerLlmAccountRouting,
  updateRemotePartnerLlmAccountPrivateSpaces,
  updateRemotePartnerLlmAccountSettings,
  savePartnerProxy,
  exportPartnerProxyData,
  exportPartnerAccountData,
  importAntigravityCredential,
  importClaudeCredential,
  importPartnerProxyData,
  partnerProxyUrls,
  deletePartnerProxy,
  partnerProxyAccounts,
  probePartnerProxy,
  checkPartnerProxyQuality,
  setPartnerProxyEnabled,
  batchImportPartnerProxies,
  batchProbePartnerProxies,
  batchUpdatePartnerProxies,
  batchDeletePartnerLlmAccounts,
  batchProvisionPartnerLlmAccounts,
  batchRecheckPartnerLlmAccounts,
  batchUpdatePartnerLlmAccounts,
  type PartnerProxyBatchImportResult,
  type PartnerProxyBatchUpdateRequest,
  type PartnerProxyAccountView,
  configurePartnerAccountEgress,
  type PartnerProxyView,
  type PartnerProxyDataFile,
  type PartnerProxyUrlView,
  type PartnerProxyQualityReport,
  type SavePartnerProxyRequest,
  type AccountCommandView,
  type LlmProviderChannelView,
  type OAuthAccountView,
  type PartnerCredentialRequest,
  type PartnerLlmAccountBatchResult,
  type PartnerLlmAccountLifecycleView
} from "./api";
import { parseCredentialImport, resolveCredentialChannels } from "./domain/credential-parser";
import {
  channelAllowedOutboundDomains,
  extractCandidateDomainsFromError,
  hasNonPresetDomains,
  isOutboundDomainPolicyError,
  presetDomainsForProvider,
  resolveCandidateDomainsForError
} from "./domain/outbound-domains";
import { isAccountUploadEligible, servingLabel } from "./domain/account-lifecycle";
import {
  filterAccountRows,
  summarizeAccountRows,
  type AccountIssueFilter,
  type AccountRoutingFilter,
  type AccountScopeFilter,
  type AccountSort
} from "./domain/account-workbench";
import {
  optional,
  type LlmProviderFilter,
  type Translate
} from "./domain/llm-provider";
import { normalizeLocale } from "./constants/locale";
import {
  displayApiErrorMessage,
  } from "./domain/partner-web-errors";
import { useTranslation } from "react-i18next";
import { usePartnerWebState } from "./features/shell/use-partner-web-state";

export function App() {
  const { t, i18n } = useTranslation();
  const location = useLocation();
  const navigate = useNavigate();
  const activeView = appViewForPath(location.pathname) ?? APP_VIEW.ACCOUNTS;
  const [notice, setNotice] = useState<ShellNotice | null>(null);
  const [busy, setBusy] = useState(false);
  const accountActionLocks = useRef(new Set<string>());
  const [accountActionIds, setAccountActionIds] = useState<Set<string>>(new Set());
  const [accountSearch, setAccountSearch] = useState("");
  const [localClientOnly, setLocalClientOnly] = useState(false);
  const [accountProviderFilter, setAccountProviderFilter] = useState<LlmProviderFilter>(FILTER_ALL);
  const [accountChannelFilter, setAccountChannelFilter] = useState<string>(FILTER_ALL);
  const [accountTierFilter, setAccountTierFilter] = useState<string>(FILTER_ALL);
  const [accountRoutingFilter, setAccountRoutingFilter] = useState<AccountRoutingFilter>(ACCOUNT_ROUTING_FILTER.ALL);
  const [accountScopeFilter, setAccountScopeFilter] = useState<AccountScopeFilter>(ACCOUNT_SCOPE_FILTER.ALL);
  const [accountPrivateSpaceFilter, setAccountPrivateSpaceFilter] = useState<string>(FILTER_ALL);
  const [accountIssueFilter, setAccountIssueFilter] = useState<AccountIssueFilter>(ACCOUNT_ISSUE_FILTER.ALL);
  const [accountSort, setAccountSort] = useState<AccountSort>(ACCOUNT_SORT.ATTENTION);
  const [pendingAction, setPendingAction] = useState<PendingAccountAction | null>(null);
  const [accountBulkEditOpen, setAccountBulkEditOpen] = useState(false);
  const [accountComposerOpen, setAccountComposerOpen] = useState(false);
  const [localLoginOpen, setLocalLoginOpen] = useState(false);
  const [composerWorkerName, setComposerWorkerName] = useState<string | null>(null);
  const [egress, setEgress] = useState<AccountEgress>({egressSource:ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT});
  const [uploadAccountKey, setUploadAccountKey] = useState<string | null>(null);
  const [uploadBatchKeys, setUploadBatchKeys] = useState<string[] | null>(null);
  const [fileImportOpen, setFileImportOpen] = useState(false);
  const [pendingOutboundDomainConfirm, setPendingOutboundDomainConfirm] = useState<{
    domains: string[];
    channelLabel?: string | null;
    onConfirm: (domains: string[]) => Promise<void>;
  } | null>(null);
  const [clearLocalDataOpen, setClearLocalDataOpen] = useState(false);
  const [proxyDialogTarget, setProxyDialogTarget] = useState<PartnerProxyView | null | undefined>(undefined);
  const [proxyAccountsTarget, setProxyAccountsTarget] = useState<PartnerProxyView | null>(null);
  const [proxyAccounts, setProxyAccounts] = useState<PartnerProxyAccountView[]>([]);
  const [proxyAccountsLoading, setProxyAccountsLoading] = useState(false);
  const [proxyQualityTarget, setProxyQualityTarget] = useState<PartnerProxyView | null>(null);
  const [proxyQualityReport, setProxyQualityReport] = useState<PartnerProxyQualityReport | null>(null);
  const [proxyQualityLoading, setProxyQualityLoading] = useState(false);
  const [proxyImportResult, setProxyImportResult] = useState<PartnerProxyBatchImportResult | null>(null);
  const [proxyBatchUpdateIds, setProxyBatchUpdateIds] = useState<string[]>([]);
  const [proxyDataImportOpen, setProxyDataImportOpen] = useState(false);
  const [proxyCopyTarget, setProxyCopyTarget] = useState<PartnerProxyView | null>(null);
  const [proxyCopyUrls, setProxyCopyUrls] = useState<PartnerProxyUrlView | null>(null);
  const [proxyCopiedFormat, setProxyCopiedFormat] = useState<string | null>(null);
  const [credentialReplacementTarget, setCredentialReplacementTarget] =
    useState<PartnerLlmAccountLifecycleView | null>(null);
  const [accountEditLifecycleKey, setAccountEditLifecycleKey] = useState<string | null>(null);
  const [accountPrivateSpacesLifecycleKey, setAccountPrivateSpacesLifecycleKey] = useState<string | null>(null);
  const [usageRefreshingAccountIds, setUsageRefreshingAccountIds] = useState<Set<string>>(new Set());

  const [apiKey, setApiKey] = useState("");
  const {
    status,
    instanceAccess,
    lifecycleRows,
    lifecycleError,
    providerChannels,
    privateSpaces,
    proxies,
    partnerSession,
    sessionCheckState,
    sessionCheckError,
    initialLoading,
    refresh,
    loadInitialStatus,
    refreshPartnerLlmAccountLifecycle,
    refreshPartnerLlmAccountLifecycleRow,
    upsertPartnerLlmAccountLifecycleRows,
    beginSessionCheck,
    validatePartnerSession
  } = usePartnerWebState({
    t,
    onNotice: setNotice,
    onError: showError
  });

  const accountComposer = useAccountComposer(t, providerChannels);
  const enterpriseMode = Boolean(partnerSession?.isOrgPartnerKey);
  useEffect(() => {
    setAccountTierFilter(FILTER_ALL);
    setAccountScopeFilter(ACCOUNT_SCOPE_FILTER.ALL);
    setAccountPrivateSpaceFilter(FILTER_ALL);
    setAccountProviderFilter(FILTER_ALL);
    setAccountChannelFilter(FILTER_ALL);
    setLocalClientOnly(false);
  }, [partnerSession?.userId]);
  const {
    llmProviderCode,
    sourceType,
    label,
    manualSecret,
    jsonText,
    fileName,
    oauthAuth,
    oauthCode,
    antigravitySession,
    claudeCredentialMethod,
    claudeImportContent,
    antigravityCredentialMethod,
    antigravityImportContent,
    codexCredentialMethod,
    codexImportContent,
    kiroCredentialMethod,
    kiroDeviceAuth,
    kiroAuthMethod,
    kiroRegion,
    kiroStartUrl,
    kiroClientId,
    kiroClientSecret,
    kiroImportContent,
    publicRouteEnabled,
    accountPurpose,
    credentialPreview
  } = accountComposer;

  const sessionStatusTone = useMemo(() => statusTone(status, instanceAccess), [status, instanceAccess]);
  const currentLanguage = normalizeLocale(i18n.resolvedLanguage);
  const effectiveLlmProviderCode = llmProviderCode;
  const moderationAccountProvisioning = Boolean(
    partnerSession?.capabilities?.available
    && partnerSession.capabilities.moderationAccountProvisioning
  );
  const accountRows = useMemo(
    () => lifecycleRows.filter(
      (row) => moderationAccountProvisioning
        || (row.local?.accountPurpose ?? row.remote?.accountPurpose) !== ACCOUNT_PURPOSE.MODERATION
    ),
    [lifecycleRows, moderationAccountProvisioning]
  );
  const accountEditTarget = accountRows.find((row) => row.lifecycleKey === accountEditLifecycleKey) ?? null;
  const accountPrivateSpacesTarget = accountRows.find((row) => row.lifecycleKey === accountPrivateSpacesLifecycleKey) ?? null;
  const accountCounts = useMemo(() => summarizeAccountRows(accountRows), [accountRows]);
  const filteredAccountRows = useMemo(
    () => filterAccountRows({
      accountRows,
      providerChannels,
      providerFilter: accountProviderFilter,
      channelFilter: accountChannelFilter,
      tierFilter: accountTierFilter,
      routingFilter: accountRoutingFilter,
      scopeFilter: accountScopeFilter,
      privateSpaceFilter: accountPrivateSpaceFilter,
      issueFilter: accountIssueFilter,
      localClientOnly,
      sort: accountSort,
      search: accountSearch
    }),
    [
      accountChannelFilter,
      accountIssueFilter,
      accountProviderFilter,
      accountPrivateSpaceFilter,
      accountRoutingFilter,
      accountRows,
      accountScopeFilter,
      accountSearch,
      accountSort,
      accountTierFilter,
      localClientOnly,
      providerChannels
    ]
  );
  const accountSelection = useAccountSelection({ accountRows, filteredAccountRows });
  const {
    selectedLifecycleKeySet,
    selectedAccountRows,
    allFilteredSelected,
    selectedBulkCounts
  } = accountSelection;

  async function runAction(action: () => Promise<void>) {
    setBusy(true);
    setNotice(null);
    try {
      await action();
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  async function runAccountAction(accountId: string, action: () => Promise<void>) {
    if (busy || accountActionLocks.current.has(accountId)) return;
    accountActionLocks.current.add(accountId);
    setAccountActionIds(new Set(accountActionLocks.current));
    setNotice(null);
    try {
      await action();
    } catch (error) {
      showError(error);
    } finally {
      accountActionLocks.current.delete(accountId);
      setAccountActionIds(new Set(accountActionLocks.current));
    }
  }

  function navigateToView(view: AppView, replace = false) {
    navigate(appViewPath(view), { replace });
  }

  function showError(error: unknown) {
    setNotice({
      tone: "destructive",
      text: displayApiErrorMessage(error)
    });
  }

  async function saveApiKeyGate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    await runAction(async () => {
      const value = apiKey.trim();
      if (!value) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_API_KEY_REQUIRED);
      }
      await loginPartnerSession(value);
      setApiKey("");
      await loadInitialStatus();
    });
  }

  async function switchPartner() {
    await runAction(async () => {
      await logoutPartnerSession();
      beginSessionCheck(SESSION_CHECK_STATE.MISSING);
      await refresh({ loadRemoteState: false });
      navigateToView(APP_VIEW.ACCOUNTS, true);
      setNotice(null);
    });
  }

  async function clearThisDeviceData() {
    await runAction(async () => {
      await clearLocalPartnerData();
      setClearLocalDataOpen(false);
      setPendingAction(null);
      setAccountEditLifecycleKey(null);
      setAccountPrivateSpacesLifecycleKey(null);
      beginSessionCheck(SESSION_CHECK_STATE.MISSING);
      await refresh({ loadRemoteState: false });
      navigateToView(APP_VIEW.ACCOUNTS, true);
      setNotice(null);
    });
  }

  function findChannelForRequest(request: Pick<PartnerCredentialRequest, "llmProviderCode" | "channelId" | "channelCode">): LlmProviderChannelView | null {
    const provider = providerChannels.find(
      (entry) => entry.llmProviderCode.trim().toLowerCase() === (request.llmProviderCode ?? "").trim().toLowerCase()
    );
    return provider?.channels.find(
      (channel) =>
        (request.channelId && channel.channelId === request.channelId) ||
        (request.channelCode && channel.channelCode === request.channelCode)
    ) ?? null;
  }

  function promptOutboundDomainConfirmation({
    error,
    channel,
    providerCode,
    channelLabel,
    requireNonPresetOrExplicit,
    onConfirm
  }: {
    error: unknown;
    channel?: LlmProviderChannelView | null;
    providerCode: string;
    channelLabel?: string | null;
    requireNonPresetOrExplicit: boolean;
    onConfirm: (domains: string[]) => Promise<void>;
  }): boolean {
    if (!isOutboundDomainPolicyError(error)) return false;
    const fallbackDomains = channel
      ? channelAllowedOutboundDomains(channel, enterpriseMode)
      : presetDomainsForProvider(providerCode);
    const domains = resolveCandidateDomainsForError(error, fallbackDomains);
    if (!domains.length) return false;
    if (
      requireNonPresetOrExplicit &&
      !extractCandidateDomainsFromError(error).length &&
      !hasNonPresetDomains(providerCode, domains)
    ) {
      return false;
    }
    setPendingOutboundDomainConfirm({ domains, channelLabel: channelLabel ?? channel?.displayName ?? null, onConfirm });
    return true;
  }

  async function saveManualCredential(upload: boolean, confirmedDomains?: string[]) {
    await runAction(async () => {
      const selectedChannel = accountComposer.selectedChannel;
      const requests = buildManualApiKeyRequests({
        manualSecret,
        llmProviderCode: effectiveLlmProviderCode,
        channelId: selectedChannel?.channelId ?? "",
        channelCode: selectedChannel?.channelCode ?? "",
        label,
        publicRouteEnabled,
        accountPurpose: enterpriseMode ? ACCOUNT_PURPOSE.BYOK : accountPurpose,
        t,
        egress,
        replacement: credentialReplacement(),
        confirmedAllowedUpstreamDomains: confirmedDomains
      });
      if (enterpriseMode) {
        const channel = selectedChannel!;
        await provisionPartnerByokAccount({ orgId: partnerSession!.orgId!, llmProviderCode: channel.llmProviderCode,
          channelId: channel.channelId, channelCode: channel.channelCode, customChannelId: channel.customChannelId,
          accountDisplayName: label.trim(), apiKey: requests[0].accessToken!, ...egress });
        await refresh();
        accountComposer.resetManualCredential();
        setAccountComposerOpen(false);
        setNotice({ tone: "default", text: t("byok:provisionSuccess") });
        return;
      }
      const targetWorkerName = accountPurpose === ACCOUNT_PURPOSE.MODERATION ? composerWorkerName : null;
      let savedCount = 0;
      let result: { savedAccounts: OAuthAccountView[]; operations: AccountCommandView[] };
      try {
        result = await saveCredentialRequests(requests, upload, targetWorkerName, (saved) => {
          savedCount += 1;
          if (requests.length === 1) {
            finishCredentialReplacement([saved]);
            accountComposer.resetManualCredential();
            setAccountComposerOpen(false);
          }
        });
      } catch (error) {
        if (savedCount > 0) {
          await refresh().catch((refreshError) => console.error("Failed to refresh after saving credential", refreshError));
        }
        if (error instanceof CredentialSaveStageError) {
          if (
            !confirmedDomains?.length &&
            promptOutboundDomainConfirmation({
              error: error.causeError,
              channel: selectedChannel,
              providerCode: effectiveLlmProviderCode,
              requireNonPresetOrExplicit: false,
              onConfirm: (domains) => saveManualCredential(upload, domains)
            })
          ) {
            return;
          }
          throw error.causeError;
        }
        throw error;
      }
      const { savedAccounts, operations } = result;
      finishCredentialReplacement(savedAccounts);
      await refresh();
      accountComposer.resetManualCredential();
      setAccountComposerOpen(false);
      setNotice({
        tone: "default",
        text: upload
          ? credentialQueueNotice(operations, savedAccounts.length, t)
          : t("upload:savedCount", { count: savedAccounts.length })
      });
    });
  }

  async function importCredentials(upload: boolean, retryRequests?: PartnerCredentialRequest[]) {
    await runAction(async () => {
      const replacement = credentialReplacement();
      const requests = retryRequests ?? resolveCredentialChannels(parseCredentialImport(jsonText, t), providerChannels, t).map((request) => ({
        ...request,
        ...egress,
        ...replacement
      }));
      if (!requests.length) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_CREDENTIAL_MISSING);
      }
      const targetWorkerName = accountPurpose === ACCOUNT_PURPOSE.MODERATION ? composerWorkerName : null;
      let savedCount = 0;
      let result: { savedAccounts: OAuthAccountView[]; operations: AccountCommandView[] };
      try {
        result = await saveCredentialRequests(requests, upload, targetWorkerName, (saved) => {
          savedCount += 1;
          if (requests.length === 1) finishCredentialReplacement([saved]);
        });
      } catch (error) {
        if (savedCount > 0) {
          await refresh().catch((refreshError) => console.error("Failed to refresh after importing credentials", refreshError));
        }
        if (error instanceof CredentialSaveStageError) {
          const failedRequest = error.request;
          const failedChannel = findChannelForRequest(failedRequest);
          if (
            !failedRequest.confirmedAllowedUpstreamDomains?.length &&
            promptOutboundDomainConfirmation({
              error: error.causeError,
              channel: failedChannel,
              providerCode: failedRequest.llmProviderCode ?? "",
              channelLabel: failedChannel?.displayName ?? failedRequest.label,
              requireNonPresetOrExplicit: false,
              onConfirm: (domains) => {
                const remaining = requests.slice(error.index).map((item) => {
                  const sameChannel =
                    item.llmProviderCode === failedRequest.llmProviderCode &&
                    item.channelId === failedRequest.channelId &&
                    item.channelCode === failedRequest.channelCode;
                  return sameChannel ? { ...item, confirmedAllowedUpstreamDomains: domains } : item;
                });
                return importCredentials(upload, remaining);
              }
            })
          ) {
            return;
          }
          throw error.causeError;
        }
        throw error;
      }
      const { savedAccounts, operations } = result;
      finishCredentialReplacement(savedAccounts);
      await refresh();
      accountComposer.resetImportedCredentials();
      setFileImportOpen(false);
      setNotice({
        tone: "default",
        text: upload
          ? credentialQueueNotice(operations, savedAccounts.length, t)
          : t("upload:savedCount", { count: savedAccounts.length })
      });
    });
  }

  useEffect(() => {
    if (
      !accountComposerOpen
      || sourceType !== CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH
      || antigravityCredentialMethod !== CREDENTIAL_SETUP_METHOD.OAUTH
      || !oauthAuth?.sessionId
    ) {
      return;
    }
    if (
      antigravitySession?.status === OAUTH_LOGIN_SESSION_STATUS.CALLBACK_RECEIVED
      || antigravitySession?.status === OAUTH_LOGIN_SESSION_STATUS.FAILED
    ) {
      return;
    }
    let cancelled = false;
    const poll = async () => {
      try {
        const session = await getAntigravityOAuthSession(oauthAuth.sessionId);
        if (cancelled) return;
        accountComposer.setAntigravitySession(session);
        if (session.status === OAUTH_LOGIN_SESSION_STATUS.CALLBACK_RECEIVED && session.code) {
          accountComposer.setOauthCode(session.code);
        }
      } catch {
        // Ignore transient session poll errors while waiting for callback.
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 1500);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [accountComposerOpen, sourceType, antigravityCredentialMethod, oauthAuth?.sessionId, antigravitySession?.status, accountComposer]);

  useEffect(() => {
    if (
      !accountComposerOpen ||
      sourceType !== CREDENTIAL_SOURCE_TYPE.KIRO_AUTH ||
      kiroCredentialMethod !== CREDENTIAL_SETUP_METHOD.DEVICE_AUTH ||
      !kiroDeviceAuth?.sessionId
    ) {
      return;
    }
    let cancelled = false;
    const intervalMs = Math.max(kiroDeviceAuth.intervalSeconds || 3, 2) * 1000;
    const timer = window.setInterval(async () => {
      if (cancelled || busy) return;
      try {
        const result = await pollKiroOAuthDeviceFlow(
          kiroDeviceAuth.sessionId,
          label,
          publicRouteEnabled,
          accountPurpose,
          egress,
          credentialReplacement()
        );
        if (cancelled) return;
        if (result.status === OAUTH_LOGIN_SESSION_STATUS.COMPLETED && result.account) {
          window.clearInterval(timer);
          await completeSavedOAuthAccount(result.account, Boolean(status?.authenticated));
        }
      } catch {
        // Leave device auth open on transient poll errors; user can retry explicitly.
      }
    }, intervalMs);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [accountComposerOpen, sourceType, kiroCredentialMethod, kiroDeviceAuth?.sessionId, kiroDeviceAuth?.intervalSeconds, busy, egress, label, publicRouteEnabled, accountPurpose, status?.authenticated]);

  async function completeSavedOAuthAccount(saved: OAuthAccountView, upload: boolean) {
    accountComposer.resetOAuthCredential();
    finishCredentialReplacement([saved]);
    setAccountComposerOpen(false);
    let operation: AccountCommandView | null = null;
    try {
      operation = await queueNewlySavedCredential(
        saved,
        upload,
        accountPurpose === ACCOUNT_PURPOSE.MODERATION ? composerWorkerName : null
      );
    } catch (error) {
      await refresh().catch((refreshError) => console.error("Failed to refresh after saving OAuth credential", refreshError));
      throw error;
    }
    await refresh();
    setNotice({
      tone: "default",
      text: upload
        ? credentialQueueNotice(operation ? [operation] : [], 1, t)
        : t("upload:savedCount", { count: 1 })
    });
  }

  async function generateOAuthUrl() {
    await runAction(async () => {
      const auth = await generateLlmProviderOAuthUrl(
        sourceType,
        claudeCredentialMethod === CREDENTIAL_SETUP_METHOD.SETUP_TOKEN
          ? CREDENTIAL_SETUP_METHOD.SETUP_TOKEN
          : CREDENTIAL_SETUP_METHOD.OAUTH,
        t
      );
      accountComposer.setOauthAuth(auth);
      accountComposer.setOauthCode("");
      accountComposer.setAntigravitySession(
        sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH
          ? { status: OAUTH_LOGIN_SESSION_STATUS.PENDING, code: null, state: auth.state, email: null, error: null }
          : null
      );
      setNotice({ tone: "default", text: t("upload:oauthUrlReady") });
    });
  }

  async function startKiroDeviceAuthorization() {
    await runAction(async () => {
      const started = await startKiroOAuthDeviceFlow(egress, kiroRegion, kiroStartUrl);
      accountComposer.setKiroDeviceAuth(started);
      setNotice({ tone: "default", text: t("upload:oauthUrlReady") });
    });
  }

  async function saveOAuthCredential(upload: boolean, confirmedDomains?: string[]) {
    await runAction(async () => {
      if (!oauthAuth) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_OAUTH_SESSION_REQUIRED);
      }
      try {
        const saved = await exchangeLlmProviderOAuthCredential(
          sourceType,
          oauthAuth,
          oauthCode,
          label,
          publicRouteEnabled,
          accountPurpose,
          egress,
          credentialReplacement(),
          confirmedDomains
        );
        await completeSavedOAuthAccount(saved, upload);
      } catch (error) {
        if (
          !confirmedDomains?.length &&
          promptOutboundDomainConfirmation({
            error,
            channel: accountComposer.selectedChannel,
            providerCode: effectiveLlmProviderCode,
            requireNonPresetOrExplicit: true,
            onConfirm: (domains) => saveOAuthCredential(upload, domains)
          })
        ) {
          return;
        }
        throw error;
      }
    });
  }

  async function saveKiroCredential(upload: boolean, confirmedDomains?: string[]) {
    await runAction(async () => {
      try {
        if (kiroCredentialMethod === CREDENTIAL_SETUP_METHOD.DEVICE_AUTH) {
          if (!kiroDeviceAuth?.sessionId) {
            throw browserError(PartnerWebErrorCode.PARTNER_WEB_OAUTH_SESSION_REQUIRED);
          }
          const result = await pollKiroOAuthDeviceFlow(
            kiroDeviceAuth.sessionId,
            label,
            publicRouteEnabled,
            accountPurpose,
            egress,
            credentialReplacement(),
            confirmedDomains
          );
          if (result.status !== OAUTH_LOGIN_SESSION_STATUS.COMPLETED || !result.account) {
            setNotice({ tone: "default", text: t("upload:kiroDeviceConfirmHint") });
            return;
          }
          await completeSavedOAuthAccount(result.account, upload);
          return;
        }
        const saved = await importKiroOAuthCredential({
          format: kiroCredentialMethod,
          content: kiroImportContent,
          region: kiroRegion,
          startUrl: kiroStartUrl,
          clientId: kiroClientId,
          clientSecret: kiroClientSecret,
          authMethod: kiroAuthMethod,
          label,
          publicRouteEnabled,
          accountPurpose,
          egress,
          replacement: credentialReplacement(),
          confirmedAllowedUpstreamDomains: confirmedDomains
        });
        await completeSavedOAuthAccount(saved, upload);
      } catch (error) {
        if (
          !confirmedDomains?.length &&
          promptOutboundDomainConfirmation({
            error,
            channel: accountComposer.selectedChannel,
            providerCode: effectiveLlmProviderCode,
            requireNonPresetOrExplicit: true,
            onConfirm: (domains) => saveKiroCredential(upload, domains)
          })
        ) {
          return;
        }
        throw error;
      }
    });
  }

  async function saveClaudeImportedCredential(upload: boolean, confirmedDomains?: string[]) {
    if (claudeCredentialMethod !== CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN) {
      return;
    }
    await runAction(async () => {
      const replacement = credentialReplacement();
      try {
        const saved = await importClaudeCredential({
          format: CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN,
          content: claudeImportContent.trim(),
          label: optional(label),
          initialPublicRouteEnabled: replacement
            ? undefined
            : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
          moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
          ...(confirmedDomains?.length ? { confirmedAllowedUpstreamDomains: confirmedDomains } : {}),
          ...egress,
          ...replacement
        });
        await completeSavedOAuthAccount(saved, upload);
      } catch (error) {
        if (
          !confirmedDomains?.length &&
          promptOutboundDomainConfirmation({
            error,
            channel: accountComposer.selectedChannel,
            providerCode: effectiveLlmProviderCode,
            requireNonPresetOrExplicit: true,
            onConfirm: (domains) => saveClaudeImportedCredential(upload, domains)
          })
        ) {
          return;
        }
        throw error;
      }
    });
  }

  async function saveAntigravityImportedCredential(upload: boolean, confirmedDomains?: string[]) {
    if (antigravityCredentialMethod !== CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN) {
      return;
    }
    await runAction(async () => {
      const replacement = credentialReplacement();
      try {
        const saved = await importAntigravityCredential({
          format: CREDENTIAL_IMPORT_FORMAT.REFRESH_TOKEN,
          content: antigravityImportContent.trim(),
          label: optional(label),
          initialPublicRouteEnabled: replacement
            ? undefined
            : accountPurpose === ACCOUNT_PURPOSE.MODERATION ? false : publicRouteEnabled,
          moderation: accountPurpose === ACCOUNT_PURPOSE.MODERATION,
          ...(confirmedDomains?.length ? { confirmedAllowedUpstreamDomains: confirmedDomains } : {}),
          ...egress,
          ...replacement
        });
        await completeSavedOAuthAccount(saved, upload);
      } catch (error) {
        if (
          !confirmedDomains?.length &&
          promptOutboundDomainConfirmation({
            error,
            channel: accountComposer.selectedChannel,
            providerCode: effectiveLlmProviderCode,
            requireNonPresetOrExplicit: true,
            onConfirm: (domains) => saveAntigravityImportedCredential(upload, domains)
          })
        ) {
          return;
        }
        throw error;
      }
    });
  }

  async function saveCodexImportedCredential(upload: boolean, confirmedDomains?: string[]) {
    await runAction(async () => {
      let saved: OAuthAccountView;
      try {
        saved = await importCodexCredential(
          codexCredentialMethod,
          codexImportContent,
          label,
          publicRouteEnabled,
          accountPurpose,
          egress,
          credentialReplacement(),
          confirmedDomains
        );
      } catch (error) {
        if (
          !confirmedDomains?.length &&
          promptOutboundDomainConfirmation({
            error,
            channel: accountComposer.selectedChannel,
            providerCode: effectiveLlmProviderCode,
            requireNonPresetOrExplicit: true,
            onConfirm: (domains) => saveCodexImportedCredential(upload, domains)
          })
        ) {
          return;
        }
        throw error;
      }
      accountComposer.resetOAuthCredential();
      finishCredentialReplacement([saved]);
      setAccountComposerOpen(false);
      let operation: AccountCommandView | null = null;
      try {
        operation = await queueNewlySavedCredential(
          saved, upload, accountPurpose === ACCOUNT_PURPOSE.MODERATION ? composerWorkerName : null
        );
      } catch (error) {
        await refresh().catch((refreshError) => console.error("Failed to refresh after importing Codex credential", refreshError));
        throw error;
      }
      await refresh();
      setNotice({
        tone: "default",
        text: upload
          ? credentialQueueNotice(operation ? [operation] : [], 1, t)
          : t("upload:savedCount", { count: 1 })
      });
    });
  }

  async function refreshAccountToken(accountKey: string) {
    await runAction(async () => {
      await refreshPartnerLlmAccountToken(accountKey);
      await refresh();
      setNotice({ tone: "default", text: t("accounts:refreshTokenQueued") });
    });
  }

  function uploadSaved(accountKey: string) {
    const row = accountRows.find((candidate) => candidate.local?.accountKey === accountKey);
    const purpose = row?.local?.accountPurpose ?? row?.remote?.accountPurpose;
    if (purpose !== ACCOUNT_PURPOSE.MODERATION) {
      void uploadSavedToWorker(accountKey, null);
      return;
    }
    setUploadAccountKey(accountKey);
  }

  async function uploadSavedToWorker(accountKey: string, target: string | null) {
    await runAction(async () => {
      await provisionSavedPartnerLlmAccount(accountKey, target);
      setUploadAccountKey(null);
      await refresh();
      setNotice({
        tone: "default",
        text: t("common:uploadQueued")
      });
    });
  }

  function finishCredentialReplacement(savedAccounts: OAuthAccountView[]) {
    const target = credentialReplacementTarget;
    if (!target || savedAccounts.length !== 1) {
      return;
    }
    setCredentialReplacementTarget(null);
  }

  function credentialReplacement() {
    const target = credentialReplacementTarget;
    if (!target) {
      return undefined;
    }
    return {
      replacesAccountKey: target.local?.accountKey ?? undefined,
      replacesRegistrationId: target.remote?.credentialRegistrationId
    };
  }

  async function uploadSelectedAccounts() {
    const uploadableRows = selectedAccountRows.filter(isAccountUploadEligible);
    const standardAccountKeys = uploadableRows
      .filter((row) => (row.local?.accountPurpose ?? row.remote?.accountPurpose) !== ACCOUNT_PURPOSE.MODERATION)
      .map((row) => row.local!.accountKey);
    const moderationAccountKeys = uploadableRows
      .filter((row) => (row.local?.accountPurpose ?? row.remote?.accountPurpose) === ACCOUNT_PURPOSE.MODERATION)
      .map((row) => row.local!.accountKey);
    if (standardAccountKeys.length && moderationAccountKeys.length) {
      showError(browserError(PartnerWebErrorCode.PARTNER_WEB_ACCOUNT_PURPOSE_MIXED));
      return;
    }
    if (standardAccountKeys.length) {
      await uploadBatchToWorker(null, standardAccountKeys);
    }
    if (moderationAccountKeys.length) {
      setUploadBatchKeys(moderationAccountKeys);
    }
  }

  async function uploadBatchToWorker(target: string | null, accountKeysOverride?: string[]) {
    const accountKeys = accountKeysOverride ?? uploadBatchKeys;
    if (!accountKeys) return;
    await runAction(async () => {
      const result = await batchProvisionPartnerLlmAccounts(accountKeys, target);
      setUploadBatchKeys(null);
      await refresh();
      finishAccountBatch(result, "accounts:bulkUploadResult");
    });
  }

  function persistedUploadTarget(accountKeys: string[]): string | null {
    const targets = new Set(
      accountRows
        .filter((row) => row.local && accountKeys.includes(row.local.accountKey))
        .map((row) => row.local?.targetWorkerName)
        .filter((target): target is string => Boolean(target))
    );
    return targets.size === 1 ? [...targets][0] : null;
  }

  async function updateSelectedAccountRouting(routingEnabled: boolean, confirmed = false, rows = selectedAccountRows) {
    if (rows.some((row) => row.remote && accountActionLocks.current.has(row.remote.credentialRegistrationId))) return;
    if (!routingEnabled && rows.some((row) => row.actions.updateRouting && isRoutingHeld(row.remote))) {
      setNotice({ tone: "destructive", text: t(`apiErrors:${BizCodes.PARTNER_ACCOUNT_MINIMUM_ONLINE_PERIOD_ACTIVE}`) });
      return;
    }
    if (routingEnabled && !confirmed && rows.some((row) => row.remote && !row.remote.routingPolicyEnabled && row.actions.updateRouting)) {
      setPendingAction({ type: ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING, rows, accountName: t("accounts:selectedCount", { count: rows.length }), count: rows.length });
      return;
    }
    await runAction(async () => {
      if (enterpriseMode) {
        const targets = rows.filter((row) => row.remote && row.actions.updateRouting);
        for (const row of targets) await setPartnerByokAccountEnabled(row.remote!.credentialRegistrationId, routingEnabled);
        await refresh();
        accountSelection.clearSelection();
        setNotice({ tone: "default", text: t(routingEnabled ? "accounts:bulkRoutingEnabledResult" : "accounts:bulkRoutingDisabledResult", { succeeded: targets.length, failed: 0 }) });
        return;
      }
      const result = await batchUpdatePartnerLlmAccounts({
        items: rows
          .filter((row) => row.actions.updateRouting)
          .map(accountBatchTarget),
        routingEnabled
      });
      await refresh();
      finishAccountBatch(result, routingEnabled
        ? "accounts:bulkRoutingEnabledResult"
        : "accounts:bulkRoutingDisabledResult");
    });
  }

  async function recheckSelectedAccounts() {
    await runAction(async () => {
      const result = await batchRecheckPartnerLlmAccounts(
        selectedAccountRows
          .filter((row) => row.actions.recheck)
          .map((row) => row.remote!.credentialRegistrationId)
      );
      await refresh();
      finishAccountBatch(result, "accounts:bulkRecheckResult");
    });
  }

  async function saveBulkAccountSettings(settings: AccountBulkEditSettings) {
    if (selectedAccountRows.some((row) => isRoutingHeld(row.remote) && (
      settings.routingEnabled === false
      || (settings.publicRouteEnabled === false && row.remote?.publicRouteEnabled)
      || (settings.privateSpaceIds !== undefined && row.remote?.privateSpaceIds.some((id) => !settings.privateSpaceIds!.includes(id)))
    ))) {
      setNotice({ tone: "destructive", text: t(`apiErrors:${BizCodes.PARTNER_ACCOUNT_MINIMUM_ONLINE_PERIOD_ACTIVE}`) });
      return;
    }
    await runAction(async () => {
      const requests: Promise<PartnerLlmAccountBatchResult>[] = [];
      const changesRouting = settings.routingEnabled !== undefined
        || settings.publicRouteEnabled !== undefined;
      const changesPrivateSpaces = settings.privateSpaceIds !== undefined;
      if (changesRouting || changesPrivateSpaces) {
        requests.push(batchUpdatePartnerLlmAccounts({
          items: selectedAccountRows
            .filter((row) =>
              (!changesRouting || row.actions.updateRouting)
              && (!changesPrivateSpaces || row.actions.configurePrivateSpaces)
            )
            .map(accountBatchTarget),
          routingEnabled: settings.routingEnabled,
          publicRouteEnabled: settings.publicRouteEnabled,
          updatePrivateSpaces: changesPrivateSpaces,
          privateSpaceIds: settings.privateSpaceIds
        }));
      }
      if (settings.proxyId !== undefined) {
        requests.push(batchUpdatePartnerLlmAccounts({
          items: selectedAccountRows
            .filter((row) => row.actions.configureEgress)
            .map(accountBatchTarget),
          updateEgress: true,
          egressSource: settings.egressSource,
          proxyId: settings.proxyId
        }));
      }
      const result = mergeAccountBatchResults(await Promise.all(requests));
      setAccountBulkEditOpen(false);
      await refresh();
      finishAccountBatch(result, "accounts:bulkUpdateResult");
    });
  }

  function finishAccountBatch(result: PartnerLlmAccountBatchResult, messageKey: string) {
    if (result.failed === 0) {
      accountSelection.clearSelection();
    }
    setNotice({
      tone: result.failed > 0 ? "destructive" : "default",
      text: t(messageKey, { succeeded: result.succeeded, failed: result.failed })
    });
  }

  async function deleteSaved(accountKey: string) {
    await runAction(async () => {
      await deletePartnerLlmAccount(accountKey);
      await refresh();
      setNotice({ tone: "default", text: t("accounts:deletionStarted") });
    });
  }

  function requestDeleteSaved(account: OAuthAccountView) {
    setPendingAction(deleteAccountAction(account));
  }

  function requestDeleteRemote(row: PartnerLlmAccountLifecycleView) {
    setPendingAction(deleteLifecycleAccountAction(row));
  }

  function requestDeleteSelectedAccounts() {
    if (selectedAccountRows.some((row) => row.actions.delete && isRoutingHeld(row.remote))) {
      setNotice({ tone: "destructive", text: t(`apiErrors:${BizCodes.PARTNER_ACCOUNT_MINIMUM_ONLINE_PERIOD_ACTIVE}`) });
      return;
    }
    setPendingAction(deleteSelectedAccountsAction(selectedAccountRows, t));
  }

  async function recheckRemoteAccount(credentialRegistrationId: string, requestId: string) {
    const rows = await recheckRemotePartnerLlmAccount(credentialRegistrationId, requestId);
    const result = await upsertPartnerLlmAccountLifecycleRows(rows, credentialRegistrationId);
    if (!result?.remote) throw browserError(PartnerWebErrorCode.PARTNER_WEB_RECHECK_RESULT_UNAVAILABLE);
    setNotice({ tone: "default", text: t("accounts:recheckResult", { status: servingLabel(result, t) }) });
    return result;
  }

  async function refreshRemoteAccountUsage(credentialRegistrationId: string) {
    setUsageRefreshingAccountIds((current) => new Set(current).add(credentialRegistrationId));
    setNotice(null);
    try {
      const rows = await refreshRemotePartnerLlmAccountUsage(credentialRegistrationId);
      const current = await upsertPartnerLlmAccountLifecycleRows(rows, credentialRegistrationId);
      if (!current?.remote) return;
      setNotice({ tone: "default", text: t("accounts:quotaRefreshSucceeded") });
    } catch (error) {
      showError(error);
    } finally {
      setUsageRefreshingAccountIds((current) => {
        const next = new Set(current);
        next.delete(credentialRegistrationId);
        return next;
      });
    }
  }

  function openCredentialReplacement(row: PartnerLlmAccountLifecycleView) {
    setEgress({egressSource:row.local?.egressSource ?? ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT,proxyId:row.local?.proxy?.proxyId});
    setComposerWorkerName(row.local?.targetWorkerName ?? (row.remote?.accountPurpose === ACCOUNT_PURPOSE.MODERATION ? row.remote.workerName : null));
    accountComposer.prepareForAccount(row);
    setCredentialReplacementTarget(row);
    setAccountComposerOpen(true);
  }

  function openNewAccount(provider?: typeof PROVIDER_CODE.ANTIGRAVITY) {
    setEgress({egressSource:enterpriseMode?ACCOUNT_EGRESS_SOURCE.ATTESTED_WORKER:ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT});
    setComposerWorkerName(null);
    setCredentialReplacementTarget(null);
    accountComposer.resetOAuthCredential();
    accountComposer.resetManualCredential();
    if (provider) accountComposer.setLlmProviderCode(provider, CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH);
    setAccountComposerOpen(true);
  }

  function openFileImport() {
    setEgress({egressSource:ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT});
    setComposerWorkerName(null);
    setCredentialReplacementTarget(null);
    accountComposer.resetImportedCredentials();
    setFileImportOpen(true);
  }

  async function unloadAccount(row: PartnerLlmAccountLifecycleView) {
    const id = row.remote?.credentialRegistrationId;
    if (!id) return;
    await runAccountAction(id, async () => {
      await unloadWorkerCredential(id);
      await refreshPartnerLlmAccountLifecycleRow(id);
      setNotice({ tone: "default", text: t("accounts:unloadWorkerQueued") });
    });
  }

  async function setAccountRouting(row: PartnerLlmAccountLifecycleView, routingEnabled: boolean, confirmed = false) {
    if (!row.remote || busy || accountActionLocks.current.has(row.remote.credentialRegistrationId)) {
      return;
    }
    if (routingEnabled && !row.remote.routingPolicyEnabled && !confirmed) {
      setPendingAction({ type: ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING, rows: [row], accountName: row.displayName, count: 1 });
      return;
    }
    const credentialRegistrationId = row.remote.credentialRegistrationId;
    await runAccountAction(credentialRegistrationId, async () => {
      if (enterpriseMode) await setPartnerByokAccountEnabled(credentialRegistrationId, routingEnabled);
      else await updateRemotePartnerLlmAccountRouting(credentialRegistrationId, { routingEnabled });
      const current = await refreshPartnerLlmAccountLifecycleRow(credentialRegistrationId);
      if (!current?.remote) return;
      setNotice({
        tone: "default",
        text: current.remote.routingPolicyEnabled ? t("accounts:routingEnabledNotice") : t("accounts:routingDisabledNotice")
      });
    });
  }

  async function setAccountPublicRoute(
    row: PartnerLlmAccountLifecycleView,
    publicRouteEnabled: boolean
  ) {
    if (!row.remote || busy || accountActionLocks.current.has(row.remote.credentialRegistrationId)) {
      return;
    }
    const credentialRegistrationId = row.remote.credentialRegistrationId;
    await runAccountAction(credentialRegistrationId, async () => {
      await updateRemotePartnerLlmAccountRouting(credentialRegistrationId, { publicRouteEnabled });
      const current = await refreshPartnerLlmAccountLifecycleRow(credentialRegistrationId);
      if (!current?.remote) return;
      setNotice({
        tone: "default",
        text: current.remote.publicRouteEnabled
          ? t("accounts:officialMarketEnabledNotice")
          : t("accounts:officialMarketDisabledNotice")
      });
    });
  }

  async function saveAccountSettings(settings: AccountEditSettings) {
    const row = accountEditTarget;
    const remote = row?.remote;
    if (!row) {
      return;
    }
    await runAction(async () => {
      if ((settings.egressSource !== undefined || settings.proxyId !== undefined) && (!row.local || !row.actions.configureEgress)) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_PROXY_READ_ONLY);
      }
      let remoteUpdated = false;
      if (remote && row.actions.edit) {
        await updateRemotePartnerLlmAccountSettings(
          remote.credentialRegistrationId,
          settings.accountDisplayName,
          settings.routingEnabled,
          settings.publicRouteEnabled,
          settings.accountPurpose,
          settings.targetWorkerName
        );
        remoteUpdated = true;
      }
      if (settings.egressSource && row.local && (row.local.egressSource !== settings.egressSource || (row.local.proxy?.proxyId ?? null) !== settings.proxyId)) {
        try {
          await configurePartnerAccountEgress(row.local.accountKey, settings.egressSource, settings.proxyId ?? null);
        } catch (error) {
          if (remoteUpdated) {
            await refresh().catch((refreshError) => console.error("Failed to refresh after partial account settings update", refreshError));
          }
          throw error;
        }
      }
      setAccountEditLifecycleKey(null);
      await refresh();
      setNotice({ tone: "default", text: t("accounts:accountSettingsSaved") });
    });
  }

  async function saveAccountPrivateSpaces(privateSpaceIds: string[]) {
    const row = accountPrivateSpacesTarget;
    const remote = row?.remote;
    if (!row || !remote) {
      return;
    }
    await runAction(async () => {
      await updateRemotePartnerLlmAccountPrivateSpaces(
        remote.credentialRegistrationId,
        privateSpaceIds
      );
      setAccountPrivateSpacesLifecycleKey(null);
      await refresh();
      setNotice({ tone: "default", text: t("accounts:privateSpacesSaved") });
    });
  }

  async function confirmPendingAction() {
    const action = pendingAction;
    if (!action) {
      return;
    }
    setPendingAction(null);
    if (enterpriseMode && (action.type === ACCOUNT_CONFIRM_ACTION.DELETE || action.type === ACCOUNT_CONFIRM_ACTION.DELETE_BULK)) {
      const ids = action.type === ACCOUNT_CONFIRM_ACTION.DELETE ? [action.registrationId].filter((id): id is string => Boolean(id))
        : action.items.map((item) => item.credentialRegistrationId).filter((id): id is string => Boolean(id));
      await runAction(async () => { for (const id of ids) await deletePartnerByokAccount(id); await refresh(); accountSelection.clearSelection(); });
      return;
    }
    if (action.type === ACCOUNT_CONFIRM_ACTION.ENABLE_ROUTING) {
      if (action.rows.length === 1) await setAccountRouting(action.rows[0], true, true);
      else await updateSelectedAccountRouting(true, true, action.rows);
      return;
    }
    if (action.type === ACCOUNT_CONFIRM_ACTION.DELETE) {
      if (action.accountKey) {
        await deleteSaved(action.accountKey);
        return;
      }
      if (action.registrationId) {
        await runAction(async () => {
          await deleteRemotePartnerLlmAccount(action.registrationId!);
          await refresh();
          setNotice({ tone: "default", text: t("accounts:deletionStarted") });
        });
      }
      return;
    }
    if (action.type === ACCOUNT_CONFIRM_ACTION.DELETE_BULK) {
      await runAction(async () => {
        const result = await batchDeletePartnerLlmAccounts(action.items);
        await refresh();
        finishAccountBatch(result, "accounts:bulkDeleteResult");
      });
      return;
    }
  }

  async function saveAccountComposerCredential(upload: boolean) {
    if (sourceType === CREDENTIAL_SOURCE_TYPE.API_KEY) {
      await saveManualCredential(upload);
    } else if (sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH && codexCredentialMethod !== CREDENTIAL_SETUP_METHOD.OAUTH) {
      await saveCodexImportedCredential(upload);
    } else if (sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH && claudeCredentialMethod === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN) {
      await saveClaudeImportedCredential(upload);
    } else if (sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH && antigravityCredentialMethod === CREDENTIAL_SETUP_METHOD.REFRESH_TOKEN) {
      await saveAntigravityImportedCredential(upload);
    } else if (sourceType === CREDENTIAL_SOURCE_TYPE.KIRO_AUTH) {
      await saveKiroCredential(upload);
    } else if (
      sourceType === CREDENTIAL_SOURCE_TYPE.CODEX_AUTH
      || sourceType === CREDENTIAL_SOURCE_TYPE.CLAUDE_AUTH
      || sourceType === CREDENTIAL_SOURCE_TYPE.ANTIGRAVITY_AUTH
    ) {
      await saveOAuthCredential(upload);
    }
  }

  function renderWorkspace() {
    return (
      <Routes>
        <Route path={appViewPath(APP_VIEW.ACCOUNTS)} element={renderAccountsView()} />
        <Route path={appViewPath(APP_VIEW.ERRORS)} element={<AccountErrorHistoryView enterpriseMode={enterpriseMode} accounts={lifecycleRows} t={t} />} />
        <Route path={appViewPath(APP_VIEW.TRUST)} element={<TeeTrustView t={t} onError={showError} />} />
        <Route path={appViewPath(APP_VIEW.CLASH_NODES)} element={desktopMihomoAvailable() ? <ClashNodesPage t={t} onSaved={async () => { await refresh(); }} /> : <Navigate replace to={appViewPath(APP_VIEW.PROXIES)} />} />
        <Route
          path={appViewPath(APP_VIEW.PROXIES)}
          element={(
            <ProxyManagementView
              proxies={proxies}
              accounts={lifecycleRows}
              busy={busy}
              t={t}
              onAdd={() => setProxyDialogTarget(null)}
              onMihomo={() => { if (desktopMihomoAvailable()) navigate(appViewPath(APP_VIEW.CLASH_NODES)); }}
              onDataImport={() => setProxyDataImportOpen(true)}
              onDataExport={(items) => void exportProxyData(items)}
              onCopy={(proxy) => void openProxyCopy(proxy)}
              onProbeAll={(items) => void probeAllProxies(items)}
              onQualityAll={(items) => void qualityAllProxies(items)}
              onBatchUpdate={setProxyBatchUpdateIds}
              onDeleteAll={(items) => void deleteAllProxies(items)}
              onEdit={setProxyDialogTarget}
              onDelete={(proxy) => void runAction(async () => { await deletePartnerProxy(proxy.proxyId); await refresh(); setNotice({ tone: "default", text: t("proxies:deleted") }); })}
              onProbe={(proxy) => void runAction(async () => { const result = await probePartnerProxy(proxy.proxyId); await refresh(); setNotice({ tone: result.success ? "default" : "destructive", text: result.success ? t("proxies:probeSucceeded", { ip: result.observedExitIp ?? "-" }) : t("proxies:probeFailed") }); })}
              onQualityCheck={(proxy) => void openProxyQuality(proxy)}
              onStatusChange={(proxy, enabled) => void runAction(async () => { await setPartnerProxyEnabled(proxy.proxyId, enabled); await refresh(); setNotice({ tone: "default", text: enabled ? t("proxies:enabledNotice") : t("proxies:disabledNotice") }); })}
              onAccounts={(proxy) => void openProxyAccounts(proxy)}
              onError={showError}
            />
          )}
        />
        <Route
          path="*"
          element={<Navigate replace to={appViewPath(APP_VIEW.ACCOUNTS)} />}
        />
      </Routes>
    );
  }

  async function saveProxy(request: SavePartnerProxyRequest) {
    await runAction(async () => { await savePartnerProxy(request); setProxyDialogTarget(undefined); await refresh(); setNotice({ tone: "default", text: t("proxies:saved") }); });
  }

  async function openProxyAccounts(proxy: PartnerProxyView) {
    setProxyAccountsTarget(proxy);
    setProxyAccounts([]);
    setProxyAccountsLoading(true);
    try {
      setProxyAccounts(await partnerProxyAccounts(proxy.proxyId));
    } catch (error) {
      showError(error);
    } finally {
      setProxyAccountsLoading(false);
    }
  }

  async function openProxyQuality(proxy: PartnerProxyView) {
    setProxyQualityTarget(proxy);
    setProxyQualityReport(proxy.qualityStatus && proxy.qualityCheckedAtUnix ? {
      proxyId: proxy.proxyId,
      status: proxy.qualityStatus,
      summary: proxy.qualitySummary ?? "",
      observedExitIp: proxy.observedExitIp,
      country: proxy.country,
      countryCode: proxy.countryCode,
      checkedAtUnix: proxy.qualityCheckedAtUnix,
      items: proxy.qualityItems,
    } : null);
    setProxyQualityLoading(false);
  }

  async function rerunProxyQuality() {
    const proxy = proxyQualityTarget;
    if (!proxy) return;
    setProxyQualityLoading(true);
    try {
      setProxyQualityReport(await checkPartnerProxyQuality(proxy.proxyId));
      await refresh();
    } catch (error) {
      showError(error);
    } finally {
      setProxyQualityLoading(false);
    }
  }

  async function probeAllProxies(proxyIds: string[]) {
    await runAction(async () => {
      const result = await batchProbePartnerProxies(proxyIds, false);
      await refresh();
      setNotice({ tone: result.failed ? "destructive" : "default", text: t("proxies:batchProbeResult", result) });
    });
  }

  async function qualityAllProxies(proxyIds: string[]) {
    await runAction(async () => {
      const result = await batchProbePartnerProxies(proxyIds, true);
      await refresh();
      setNotice({ tone: result.failed ? "destructive" : "default", text: t("proxies:batchProbeResult", result) });
    });
  }

  async function batchUpdateProxies(request: PartnerProxyBatchUpdateRequest) {
    await runAction(async () => {
      const result = await batchUpdatePartnerProxies(request);
      setProxyBatchUpdateIds([]);
      await refresh();
      setNotice({ tone: result.skipped ? "destructive" : "default", text: t("proxies:batchUpdateResult", result) });
    });
  }

  async function deleteAllProxies(items: PartnerProxyView[]) {
    await runAction(async () => {
      let pending = items.filter((proxy) => proxy.accountCount === 0);
      const boundSkipped = items.length - pending.length;
      const lastErrors = new Map<string, unknown>();
      let deleted = 0;
      for (let pass = 0; pass < items.length && pending.length; pass += 1) {
        const failed: PartnerProxyView[] = [];
        for (const proxy of pending) {
          try {
            await deletePartnerProxy(proxy.proxyId);
            deleted += 1;
            lastErrors.delete(proxy.proxyId);
          } catch (error) {
            lastErrors.set(proxy.proxyId, error);
            failed.push(proxy);
          }
        }
        if (failed.length === pending.length) break;
        pending = failed;
      }
      await refresh();
      if (pending.length) {
        const failureMessages = Array.from(new Set(
          pending.map((proxy) => `${proxy.displayName}: ${displayApiErrorMessage(lastErrors.get(proxy.proxyId))}`)
        ));
        const summary = deleted > 0 || boundSkipped > 0
          ? `${t("proxies:batchDeleteDone", { count: deleted, skipped: boundSkipped })}\n`
          : "";
        setNotice({ tone: "destructive", text: `${summary}${failureMessages.join("\n")}` });
      } else {
        setNotice({ tone: "default", text: t("proxies:batchDeleteDone", { count: deleted, skipped: boundSkipped }) });
      }
    });
  }

  async function importProxies(lines: string[], autoProbe: boolean) {
    await runAction(async () => {
      const result = await batchImportPartnerProxies(lines, autoProbe);
      setProxyDialogTarget(undefined);
      setProxyImportResult(result);
      await refresh();
      setNotice({ tone: result.failed || result.invalid ? "destructive" : "default", text: t("proxies:batchImportSummary", result) });
    });
  }

  async function exportAccounts(rows: PartnerLlmAccountLifecycleView[]) {
    await runAction(async () => {
      const keys = rows.flatMap((row) => row.local ? [row.local.accountKey] : []);
      const data = await exportPartnerAccountData(keys);
      const saved = await saveJsonFile(`primerouter-accounts-${new Date().toISOString().slice(0, 10)}.json`, data);
      if (!saved) return;
      setNotice({ tone: "default", text: t("accounts:exportDone", { count: data.accounts.length }) });
    });
  }

  async function exportProxyData(items: PartnerProxyView[]) {
    await runAction(async () => {
      const data = await exportPartnerProxyData();
      const selectedIds = new Set(items.map((proxy) => proxy.proxyId));
      if (selectedIds.size) {
        let added = true;
        while (added) {
          added = false;
          for (const proxy of data.proxies) {
            if (selectedIds.has(proxy.proxyId) && proxy.fallbackProxyId && !selectedIds.has(proxy.fallbackProxyId)) {
              selectedIds.add(proxy.fallbackProxyId);
              added = true;
            }
          }
        }
      }
      const selectedData = selectedIds.size
        ? { ...data, proxies: data.proxies.filter((proxy) => selectedIds.has(proxy.proxyId)) }
        : data;
      const saved = await saveJsonFile(`primerouter-proxies-${new Date().toISOString().slice(0, 10)}.json`, selectedData);
      if (!saved) return;
      setNotice({ tone: "default", text: t("proxies:dataExportDone", { count: selectedData.proxies.length }) });
    });
  }

  async function importProxyData(data: PartnerProxyDataFile) {
    await runAction(async () => {
      const result = await importPartnerProxyData(data);
      setProxyDataImportOpen(false);
      await refresh();
      setNotice({ tone: "default", text: t("proxies:dataImportDone", result) });
    });
  }

  async function openProxyCopy(proxy: PartnerProxyView) {
    setProxyCopyTarget(proxy);
    setProxyCopyUrls(null);
    setProxyCopiedFormat(null);
    try {
      setProxyCopyUrls(await partnerProxyUrls(proxy.proxyId));
    } catch (error) {
      setProxyCopyTarget(null);
      showError(error);
    }
  }

  async function copyProxyUrl(key: string, value: string) {
    try {
      await navigator.clipboard.writeText(value);
      setProxyCopiedFormat(key);
      window.setTimeout(() => setProxyCopiedFormat(null), 1_500);
    } catch (error) {
      showError(error);
    }
  }

  function renderSessionCheckOverlay() {
    const instanceCheckFailed = sessionCheckState === SESSION_CHECK_STATE.INSTANCE_ERROR;
    return (
      <SessionCheckOverlay
        failed={sessionCheckState === SESSION_CHECK_STATE.NETWORK_ERROR || sessionCheckState === SESSION_CHECK_STATE.VERSION_ERROR || instanceCheckFailed}
        checkingVersion={sessionCheckState === SESSION_CHECK_STATE.CHECKING_VERSION || sessionCheckState === SESSION_CHECK_STATE.VERSION_ERROR}
        instanceCheckFailed={instanceCheckFailed}
        error={sessionCheckError}
        clientVersion={status?.clientVersion}
        t={t}
        onRetry={() => {
          if (instanceCheckFailed) {
            window.location.reload();
          } else if (!status) {
            void loadInitialStatus();
          } else {
            void validatePartnerSession();
          }
        }}
        onUpdateError={showError}
      />
    );
  }

  function renderApiKeyGate() {
    return (
      <ApiKeyGate
        apiKey={apiKey}
        busy={busy}
        notice={notice}
        currentLanguage={currentLanguage}
        clientVersion={status?.clientVersion}
        t={t}
        onApiKeyChange={(value) => {
          setApiKey(value);
          setNotice(null);
        }}
        onSubmit={(event) => void saveApiKeyGate(event)}
        onUpdateError={showError}
      />
    );
  }

  function renderAccountComposerDialog() {
    return (
      <AccountComposerDialog
        enterpriseByok={enterpriseMode}
        egress={egress}
        onEgressChange={(next) => {
          setEgress(next);
          accountComposer.setOauthAuth(null);
          accountComposer.setOauthCode("");
          accountComposer.setAntigravitySession(null);
          accountComposer.setKiroDeviceAuth(null);
        }}
        providerChannels={providerChannels}
        channelId={accountComposer.channelId}
        onChannelIdChange={accountComposer.setChannelId}
        targetWorkerName={composerWorkerName}
        onTargetWorkerChange={setComposerWorkerName}
        t={t}
        busy={busy}
        authenticated={Boolean(status?.authenticated)}
        llmProviderCode={llmProviderCode}
        sourceType={sourceType}
        label={label}
        manualSecret={manualSecret}
        oauthAuth={oauthAuth}
        oauthCode={oauthCode}
        antigravitySession={antigravitySession}
        claudeCredentialMethod={claudeCredentialMethod}
        claudeImportContent={claudeImportContent}
        antigravityCredentialMethod={antigravityCredentialMethod}
        antigravityImportContent={antigravityImportContent}
        codexCredentialMethod={codexCredentialMethod}
        codexImportContent={codexImportContent}
        kiroCredentialMethod={kiroCredentialMethod}
        kiroDeviceAuth={kiroDeviceAuth}
        kiroAuthMethod={kiroAuthMethod}
        kiroRegion={kiroRegion}
        kiroStartUrl={kiroStartUrl}
        kiroClientId={kiroClientId}
        kiroClientSecret={kiroClientSecret}
        kiroImportContent={kiroImportContent}
        publicRouteEnabled={publicRouteEnabled}
        moderationAccountProvisioning={moderationAccountProvisioning}
        accountPurpose={enterpriseMode ? ACCOUNT_PURPOSE.BYOK : accountPurpose}
        replacementMode={Boolean(credentialReplacementTarget)}
        takeoverMode={Boolean(credentialReplacementTarget && (!credentialReplacementTarget.local || credentialReplacementTarget.maintenanceOwner === MAINTENANCE_OWNER.OTHER_CLIENT))}
        onClose={() => {
          if (busy) return;
          setCredentialReplacementTarget(null);
          setAccountComposerOpen(false);
        }}
        onLlmProviderCodeChange={accountComposer.setLlmProviderCode}
        onSourceTypeChange={accountComposer.selectSourceType}
        onLabelChange={accountComposer.setLabel}
        onManualSecretChange={accountComposer.setManualSecret}
        onOAuthCodeChange={accountComposer.setOauthCode}
        onClaudeCredentialMethodChange={accountComposer.setClaudeCredentialMethod}
        onClaudeImportContentChange={accountComposer.setClaudeImportContent}
        onAntigravityCredentialMethodChange={accountComposer.setAntigravityCredentialMethod}
        onAntigravityImportContentChange={accountComposer.setAntigravityImportContent}
        onCodexCredentialMethodChange={accountComposer.setCodexCredentialMethod}
        onCodexImportContentChange={accountComposer.setCodexImportContent}
        onKiroCredentialMethodChange={accountComposer.setKiroCredentialMethod}
        onKiroAuthMethodChange={accountComposer.setKiroAuthMethod}
        onKiroRegionChange={accountComposer.setKiroRegion}
        onKiroStartUrlChange={accountComposer.setKiroStartUrl}
        onKiroClientIdChange={accountComposer.setKiroClientId}
        onKiroClientSecretChange={accountComposer.setKiroClientSecret}
        onKiroImportContentChange={accountComposer.setKiroImportContent}
        onPublicRouteEnabledChange={accountComposer.setPublicRouteEnabled}
        onAccountPurposeChange={accountComposer.setAccountPurpose}
        onGenerateOAuthUrl={generateOAuthUrl}
        onStartKiroDeviceAuth={startKiroDeviceAuthorization}
        onOpenLocalLogin={
          !enterpriseMode && !credentialReplacementTarget &&
          Boolean(status?.authenticated) &&
          Boolean(desktopLoginCapability())
            ? () => setLocalLoginOpen(true)
            : undefined
        }
        onSaveLocal={() => void saveAccountComposerCredential(false)}
        onSaveAndUpload={() => void saveAccountComposerCredential(true)}
      />
    );
  }

  function renderAccountFileImportDialog() {
    return (
      <AccountFileImportDialog
        egress={egress}
        onEgressChange={setEgress}
        t={t}
        busy={busy}
        authenticated={Boolean(status?.authenticated)}
        providerChannels={providerChannels}
        jsonText={jsonText}
        fileName={fileName}
        credentialPreview={credentialPreview}
        onClose={() => { if (!busy) setFileImportOpen(false); }}
        onJsonTextChange={accountComposer.setJsonText}
        onFileNameChange={accountComposer.setFileName}
        onSaveLocal={() => void importCredentials(false)}
        onSaveAndUpload={() => void importCredentials(true)}
      />
    );
  }

  function renderAccountsView() {
    return (
      <AccountWorkbenchView
        enterpriseMode={enterpriseMode}
        localLoginOpen={localLoginOpen}
        onLocalLoginOpenChange={setLocalLoginOpen}
        visibleRows={filteredAccountRows}
        allRows={accountRows}
        providerChannels={providerChannels}
        privateSpaces={privateSpaces}
        proxies={proxies}
        accountCounts={accountCounts}
        selectedBulkCounts={selectedBulkCounts}
        lifecycleError={lifecycleError}
        usageRefreshingAccountIds={usageRefreshingAccountIds}
        accountActionIds={accountActionIds}
        busy={busy}
        loading={initialLoading && accountRows.length === 0 && !lifecycleError}
        authenticated={Boolean(status?.authenticated)}
        moderationAccountProvisioning={moderationAccountProvisioning}
        search={accountSearch}
        localClientOnly={localClientOnly}
        providerFilter={accountProviderFilter}
        channelFilter={accountChannelFilter}
        tierFilter={accountTierFilter}
        routingFilter={accountRoutingFilter}
        scopeFilter={accountScopeFilter}
        privateSpaceFilter={accountPrivateSpaceFilter}
        issueFilter={accountIssueFilter}
        sort={accountSort}
        selectedLifecycleKeySet={selectedLifecycleKeySet}
        allFilteredSelected={allFilteredSelected}
        composerDialog={
          <>
            {accountComposerOpen ? renderAccountComposerDialog() : null}
            {fileImportOpen ? renderAccountFileImportDialog() : null}
            <ConfirmOutboundDomainsDialog
              open={Boolean(pendingOutboundDomainConfirm)}
              domains={pendingOutboundDomainConfirm?.domains ?? []}
              channelLabel={pendingOutboundDomainConfirm?.channelLabel}
              busy={busy}
              t={t}
              onCancel={() => setPendingOutboundDomainConfirm(null)}
              onConfirm={() => {
                const pending = pendingOutboundDomainConfirm;
                if (!pending) return;
                setPendingOutboundDomainConfirm(null);
                void pending.onConfirm(pending.domains);
              }}
            />
            {moderationAccountProvisioning && uploadAccountKey ? <UploadTargetDialog busy={busy} initialTarget={persistedUploadTarget([uploadAccountKey])} t={t} onClose={() => setUploadAccountKey(null)}
              onUpload={target => void uploadSavedToWorker(uploadAccountKey, target)} /> : null}
            {moderationAccountProvisioning && uploadBatchKeys ? <UploadTargetDialog busy={busy} initialTarget={persistedUploadTarget(uploadBatchKeys)} t={t} onClose={() => setUploadBatchKeys(null)}
              onUpload={target => void uploadBatchToWorker(target)} /> : null}
          </>
        }
        t={t}
        onAddAccount={() => openNewAccount()}
        onLocalLoginChanged={async () => { await refreshPartnerLlmAccountLifecycle(); }}
        onImportFile={openFileImport}
        onExportAll={() => void exportAccounts(accountRows)}
        onExportSelected={() => void exportAccounts(selectedAccountRows)}
        onSearchChange={setAccountSearch}
        onLocalClientOnlyChange={setLocalClientOnly}
        onProviderFilterChange={(value) => {
          setAccountProviderFilter(value);
          setAccountChannelFilter(FILTER_ALL);
          setAccountTierFilter(FILTER_ALL);
        }}
        onChannelFilterChange={(value) => {
          setAccountChannelFilter(value);
          setAccountTierFilter(FILTER_ALL);
        }}
        onTierFilterChange={setAccountTierFilter}
        onRoutingFilterChange={setAccountRoutingFilter}
        onScopeFilterChange={setAccountScopeFilter}
        onPrivateSpaceFilterChange={setAccountPrivateSpaceFilter}
        onIssueFilterChange={setAccountIssueFilter}
        onSortChange={setAccountSort}
        onClearFilters={() => {
          setAccountSearch("");
          setLocalClientOnly(false);
          setAccountProviderFilter(FILTER_ALL);
          setAccountChannelFilter(FILTER_ALL);
          setAccountTierFilter(FILTER_ALL);
          setAccountRoutingFilter(ACCOUNT_ROUTING_FILTER.ALL);
          setAccountScopeFilter(ACCOUNT_SCOPE_FILTER.ALL);
          setAccountPrivateSpaceFilter(FILTER_ALL);
          setAccountIssueFilter(ACCOUNT_ISSUE_FILTER.ALL);
          setAccountSort(ACCOUNT_SORT.ATTENTION);
        }}
        onBulkUpload={uploadSelectedAccounts}
        onBulkEnableRouting={() => {
          void updateSelectedAccountRouting(true);
        }}
        onBulkDisableRouting={() => {
          void updateSelectedAccountRouting(false);
        }}
        onBulkRecheck={() => {
          void recheckSelectedAccounts();
        }}
        onBulkEdit={() => setAccountBulkEditOpen(true)}
        onBulkDelete={requestDeleteSelectedAccounts}
        onClearSelection={accountSelection.clearSelection}
        onToggleVisibleSelection={accountSelection.toggleFilteredAccountSelection}
        onToggleAccountSelection={accountSelection.toggleAccountSelection}
        onUploadSaved={uploadSaved}
        onRefreshToken={accountKey => void refreshAccountToken(accountKey)}
        onRecheckRemoteAccount={(row, requestId) => {
          if (row.remote) {
            return recheckRemoteAccount(row.remote.credentialRegistrationId, requestId);
          }
          return Promise.resolve(null);
        }}
        onRefreshUsage={(credentialRegistrationId) => {
          void refreshRemoteAccountUsage(credentialRegistrationId);
        }}
        onCapabilitiesChanged={async () => {
          await refreshPartnerLlmAccountLifecycle();
        }}
        onUnloadAccount={(row) => void unloadAccount(row)}
        onRoutingEnabledChange={(row, enabled) => {
          void setAccountRouting(row, enabled);
        }}
        onPublicRouteEnabledChange={(row, enabled) => {
          void setAccountPublicRoute(row, enabled);
        }}
        onEditAccount={(row) => setAccountEditLifecycleKey(row.lifecycleKey)}
        onConfigurePrivateSpaces={(row) => setAccountPrivateSpacesLifecycleKey(row.lifecycleKey)}
        onReplaceCredential={openCredentialReplacement}
        onDeleteLocal={requestDeleteSaved}
        onDeleteRemote={requestDeleteRemote}
      />
    );
  }

  if (!status) {
    if (sessionCheckState === SESSION_CHECK_STATE.NETWORK_ERROR || sessionCheckState === SESSION_CHECK_STATE.VERSION_ERROR || sessionCheckState === SESSION_CHECK_STATE.INSTANCE_ERROR) {
      return renderSessionCheckOverlay();
    }
    return (
      <div className="flex min-h-screen items-center justify-center bg-background text-muted-foreground" role="status">
        <span className="size-6 animate-spin rounded-full border-2 border-current border-t-transparent" />
      </div>
    );
  }

  if (!status.authenticated || sessionCheckState === SESSION_CHECK_STATE.MISSING || sessionCheckState === SESSION_CHECK_STATE.INVALID) {
    return renderApiKeyGate();
  }

  if (instanceAccess === PARTNER_INSTANCE_ACCESS.DISABLED || instanceAccess === PARTNER_INSTANCE_ACCESS.RECHECKING) {
    return (
      <InstanceAccessGate
        busy={busy}
        rechecking={instanceAccess === PARTNER_INSTANCE_ACCESS.RECHECKING}
        clientVersion={status.clientVersion}
        error={notice?.tone === "destructive" ? notice.text : undefined}
        t={t}
        onRecheck={() => void runAction(recheckPartnerInstanceAccess)}
        onSwitchPartner={() => void switchPartner()}
        onUpdateError={showError}
      />
    );
  }

  return (
    <PartnerShell
      activeView={activeView}
      busy={busy}
      statusTone={sessionStatusTone}
      statusText={statusText(status, t, instanceAccess)}
      instanceAccess={instanceAccess}
      clientVersion={status.clientVersion}
      partnerUsername={partnerSession?.username}
      partnerOrgName={partnerSession?.orgName}
      partnerOrgSlug={partnerSession?.orgSlug}
      networkUserId={partnerSession?.userId}
      accountCount={accountRows.length}
      currentLanguage={currentLanguage}
      notice={notice}
      t={t}
      onRefresh={() => {
        void runAction(refresh);
      }}
      onSwitchPartner={() => {
        void switchPartner();
      }}
      onClearLocalData={() => setClearLocalDataOpen(true)}
      onUpdateError={showError}
      dialogs={
        <>
          <AccountEditDialog
            canChangePurpose={moderationAccountProvisioning}
            row={accountEditTarget}
            providerChannels={providerChannels}
            proxies={proxies}
            busy={busy}
            t={t}
            onClose={() => setAccountEditLifecycleKey(null)}
            onReplaceCredential={openCredentialReplacement}
            onSave={(settings) => {
              void saveAccountSettings(settings);
            }}
          />
          <AccountBulkEditDialog
            open={accountBulkEditOpen}
            selectedCount={selectedBulkCounts.total}
            routingEditableCount={selectedBulkCounts.routingEditable}
            privateSpaceConfigurableCount={selectedBulkCounts.privateSpaceConfigurable}
            egressConfigurableCount={selectedBulkCounts.egressConfigurable}
            localLoginSelected={selectedAccountRows.some((row) => row.actions.configureEgress && (row.local?.refreshOwner ?? row.remote?.refreshOwner) === REFRESH_OWNER.OFFICIAL_CLIENT)}
            privateSpaces={privateSpaces}
            proxies={proxies}
            busy={busy}
            t={t}
            onClose={() => setAccountBulkEditOpen(false)}
            onSave={(settings) => {
              void saveBulkAccountSettings(settings);
            }}
          />
          <ProxyDialog proxy={proxyDialogTarget} proxies={proxies} busy={busy} t={t} onClose={() => setProxyDialogTarget(undefined)} onSave={(request) => void saveProxy(request)} onImport={(lines, autoProbe) => void importProxies(lines, autoProbe)} />
          <ProxyAccountsDialog proxy={proxyAccountsTarget} accounts={proxyAccounts} loading={proxyAccountsLoading} t={t} onClose={() => setProxyAccountsTarget(null)} />
          <ProxyQualityDialog proxy={proxyQualityTarget} report={proxyQualityReport} loading={proxyQualityLoading} t={t} onCheck={() => void rerunProxyQuality()} onClose={() => setProxyQualityTarget(null)} />
          <ProxyImportResultDialog result={proxyImportResult} t={t} onClose={() => setProxyImportResult(null)} />
          <ProxyBatchUpdateDialog open={proxyBatchUpdateIds.length > 0} proxies={proxies} selectedIds={proxyBatchUpdateIds} busy={busy} t={t} onClose={() => setProxyBatchUpdateIds([])} onSave={(request) => void batchUpdateProxies(request)} />
          <ProxyDataDialog open={proxyDataImportOpen} busy={busy} t={t} onClose={() => setProxyDataImportOpen(false)} onImport={(data) => void importProxyData(data)} />
          <ProxyCopyDialog proxy={proxyCopyTarget} urls={proxyCopyUrls} copied={proxyCopiedFormat} t={t} onClose={() => setProxyCopyTarget(null)} onCopy={(key, value) => void copyProxyUrl(key, value)} />
          <AccountPrivateSpacesDialog
            row={accountPrivateSpacesTarget}
            privateSpaces={privateSpaces}
            busy={busy}
            t={t}
            onClose={() => setAccountPrivateSpacesLifecycleKey(null)}
            onSave={(privateSpaceIds) => {
              void saveAccountPrivateSpaces(privateSpaceIds);
            }}
          />
          <ConfirmAccountActionDialog
            action={pendingAction}
            busy={busy}
            t={t}
            onCancel={() => setPendingAction(null)}
            onConfirm={confirmPendingAction}
          />
          <ClearLocalDataDialog
            open={clearLocalDataOpen}
            busy={busy}
            t={t}
            onOpenChange={setClearLocalDataOpen}
            onConfirm={() => {
              void clearThisDeviceData();
            }}
          />
        </>
      }
    >
      {renderWorkspace()}
    </PartnerShell>
  );
}

function credentialQueueNotice(
  operations: AccountCommandView[],
  savedCount: number,
  t: Translate
) {
  return operations.length
    ? t("upload:savedAndQueuedCount", { count: operations.length })
    : t("upload:savedCount", { count: savedCount });
}

function accountBatchTarget(row: PartnerLlmAccountLifecycleView) {
  return {
    lifecycleKey: row.lifecycleKey,
    accountKey: row.local?.accountKey,
    credentialRegistrationId: row.remote?.credentialRegistrationId
  };
}

function mergeAccountBatchResults(
  results: PartnerLlmAccountBatchResult[]
): PartnerLlmAccountBatchResult {
  const items = new Map<string, PartnerLlmAccountBatchResult["items"][number]>();
  results.flatMap((result) => result.items).forEach((item) => {
    const previous = items.get(item.accountId);
    if (!previous || previous.success) {
      items.set(item.accountId, item);
    }
  });
  const merged = Array.from(items.values());
  const succeeded = merged.filter((item) => item.success).length;
  return {
    total: merged.length,
    succeeded,
    failed: merged.length - succeeded,
    items: merged
  };
}
