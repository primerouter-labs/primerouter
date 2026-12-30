import { browserFailure } from '../shared/api/browser-status';
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  syncClientPolicy,
  getConnectionStatus,
  getClientUpdate,
  checkClientUpdate,
  clearLocalClientData,
  installClientUpdate,
  saveClientUpdatePreferences,
  getLocalKeyRouteOptions,
  getAgentGatewayCredential,
  getTeeTrustStatus,
  currentClientSession,
  addClientKey,
  forgetClientKey,
  loginClientSession,
  logoutClientSession,
  storedClientUsers,
  switchClientSession,
  saveTeeTrustPolicy,
  type ClientConnectionStatus,
  type ClientSession,
  type ClientLocalKeyRouteOptions,
  type ClientUpdateSnapshot,
  type TeeTrustPolicyUpdate,
  type TeeTrustStatus,
  type StoredClientUser
} from "../shared/api/client";
import { ClientApiError, clientErrorPresentation, type ClientErrorPresentation } from "../shared/api/errors";
import { BizCodes } from "../i18n/generated/biz-codes";
import { CLIENT_SECTION, CLIENT_UPDATE_PHASE, type ClientSection } from "../shared/constants/domain";
import { UserClientWebErrorCode } from "../shared/constants/error-codes";
import { desktopToolConfigAvailable } from "../shared/api/desktop-tool-config";
import { AppShell } from "../shared/ui/AppShell";
import { PlatformRoutingSkeleton } from "../features/platform-routing/PlatformRoutingSkeleton";
import { PlatformRoutingPage } from "../features/platform-routing/PlatformRoutingPage";
import { usePlatformRoutingSnapshot } from "../features/platform-routing/usePlatformRoutingSnapshot";
import { AgentProvidersPanel } from "../features/local-keys/AgentProvidersPanel";
import { ChevronDown, Monitor, Pencil, Upload } from "lucide-react";
import { Button } from "../components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../components/ui/dropdown-menu";
import { buildCcSwitchProviderImportUrl, CC_SWITCH_IMPORT_TARGETS, type CcSwitchApp } from "../shared/lib/cc-switch";
import { UsageRecordsPage } from "../features/requests/UsageRecordsPage";
import { ClientAccountMenu } from "../features/access/ClientAccountMenu";
import { TeeTrustPage } from "../features/trust/TeeTrustPage";
import { OutboundAllowlistPage, type OutboundDomainCatalogChannel } from "../features/trust/OutboundAllowlistPage";
import { appendConfirmedOrgId, isOrgLocallyConfirmed, normalizeDomainList, presetDomainsForProvider } from "../shared/lib/outbound-domains";
import { SessionGate } from "../features/access/SessionGate";
import { SessionCheckOverlay } from "../features/access/SessionCheckOverlay";
import { EnterpriseWorkspacePanel } from "../features/enterprise/EnterpriseWorkspacePanel";
import { EnterpriseOrgConfirmDialog } from "../features/enterprise/EnterpriseOrgConfirmDialog";

const USER_SESSION_SNAPSHOT_KEY = "user_client_session_snapshot_v1";
const ACTIVE_UPDATE_PHASES: readonly string[] = [
  CLIENT_UPDATE_PHASE.CHECKING,
  CLIENT_UPDATE_PHASE.DOWNLOADING,
  CLIENT_UPDATE_PHASE.VERIFYING,
  CLIENT_UPDATE_PHASE.READY_TO_INSTALL,
  CLIENT_UPDATE_PHASE.INSTALLING,
];
const INSTALL_IN_PROGRESS_PHASES: readonly string[] = [
  CLIENT_UPDATE_PHASE.DOWNLOADING,
  CLIENT_UPDATE_PHASE.VERIFYING,
  CLIENT_UPDATE_PHASE.READY_TO_INSTALL,
  CLIENT_UPDATE_PHASE.INSTALLING,
  CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION,
];

function readSessionSnapshot(): ClientSession | null {
  try {
    const raw = window.sessionStorage.getItem(USER_SESSION_SNAPSHOT_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<ClientSession> | null;
    if (!parsed?.valid || typeof parsed.userId !== "string" || typeof parsed.apiKeyId !== "string") {
      return null;
    }
    return parsed as ClientSession;
  } catch {
    return null;
  }
}

function writeSessionSnapshot(session: ClientSession | null) {
  try {
    if (!session?.valid) {
      window.sessionStorage.removeItem(USER_SESSION_SNAPSHOT_KEY);
      return;
    }
    window.sessionStorage.setItem(USER_SESSION_SNAPSHOT_KEY, JSON.stringify(session));
  } catch {
    // Ignore storage restrictions.
  }
}

function clearSessionSnapshot() {
  try {
    window.sessionStorage.removeItem(USER_SESSION_SNAPSHOT_KEY);
  } catch {
    // Ignore storage restrictions.
  }
}

export function App() {
  const { t } = useTranslation("app");
  const initialSessionRef = useRef<ClientSession | null | undefined>(undefined);
  if (initialSessionRef.current === undefined) {
    initialSessionRef.current = readSessionSnapshot();
  }
  const initialSession = initialSessionRef.current;
  const [activeSection, setActiveSection] = useState<ClientSection>(CLIENT_SECTION.PLATFORM_ROUTING);
  const [editingRouting, setEditingRouting] = useState(false);
  const [session, setSession] = useState<ClientSession | null | undefined>(() => initialSession ?? undefined);
  const [storedUsers, setStoredUsers] = useState<StoredClientUser[]>([]);
  const [loginError, setLoginError] = useState<string | null>(null);
  const [status, setStatus] = useState<ClientConnectionStatus | null>(null);
  const [localKeyRouteOptions, setLocalKeyRouteOptions] = useState<ClientLocalKeyRouteOptions | null>(null);
  const sessionStarted = useRef(false);
  const sessionRef = useRef<ClientSession | null | undefined>(session);
  sessionRef.current = session;
  const catalogGeneration = useRef(0);
  const catalogRequest = useRef<Promise<void> | null>(null);
  const [teeTrustStatus, setTeeTrustStatus] = useState<TeeTrustStatus | null>(null);
  const trustRefreshInFlight = useRef(false);
  const [confirmOrgOpen, setConfirmOrgOpen] = useState(false);
  const evaluatedEnterpriseOrgKey = useRef<string | null>(null);
  const [updateStatus, setUpdateStatus] = useState<ClientUpdateSnapshot | null>(null);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const updateInstallInFlight = useRef(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<ClientErrorPresentation | null>(null);
  const [busy, setBusy] = useState(() => initialSession !== null);
  const routingSessionKey = session ? `${session.userId}:${session.apiKeyId}` : undefined;
  const enterprise = localKeyRouteOptions?.enterprise;
  const enterpriseOrgId = enterprise?.managedByOrg ? enterprise.orgId?.trim() || "" : "";
  const enterpriseOrgConfirmed = Boolean(
    enterpriseOrgId &&
      teeTrustStatus &&
      isOrgLocallyConfirmed(enterpriseOrgId, teeTrustStatus.upstreamDomainPolicy)
  );
  const personalRouting = Boolean(localKeyRouteOptions && !enterprise?.managedByOrg);
  const routing = usePlatformRoutingSnapshot(routingSessionKey, (activeSection === CLIENT_SECTION.PLATFORM_ROUTING || activeSection === CLIENT_SECTION.OUTBOUND_ALLOWLIST) && personalRouting);
  const trustCatalogChannels = useMemo<OutboundDomainCatalogChannel[]>(() => {
    const providers = routing.snapshot?.data?.options?.providers ?? [];
    return providers.flatMap((provider) =>
      provider.channels.map((channel) => {
        const configured = normalizeDomainList(channel.allowedUpstreamDomains);
        return {
          id: `${provider.providerCode}:${channel.channelId}`,
          providerCode: provider.providerCode,
          providerName: provider.providerName,
          channelName: channel.channelName,
          allowedUpstreamDomains: configured.length
            ? configured
            : presetDomainsForProvider(provider.providerCode)
        };
      })
    );
  }, [routing.snapshot?.data]);

  const resetCatalog = useCallback(() => {
    catalogGeneration.current++;
    catalogRequest.current = null;
    evaluatedEnterpriseOrgKey.current = null;
    setConfirmOrgOpen(false);
    setLocalKeyRouteOptions(null);
    setEditingRouting(false);
  }, []);

  const endRejectedSession = useCallback((cause: unknown) => {
    if (!(cause instanceof ClientApiError) || cause.requestPath?.startsWith("/_primerouter/client/session/")) return false;
    switch (cause.remoteError?.bizCode ?? cause.bizCode) {
      case BizCodes.API_KEY_NOT_FOUND:
      case BizCodes.API_KEY_INACTIVE:
      case BizCodes.API_KEY_EXPIRED:
      case BizCodes.CLIENT_API_KEY_NOT_FOUND:
      case BizCodes.CLIENT_API_KEY_INACTIVE:
        // Session restoration owns the local token deletion. Other reads report
        // the same rejection so a concurrent poll cannot hide the original error.
        if (cause.requestPath !== "/_primerouter/client/session" &&
            cause.requestPath !== "/_primerouter/client/policy-sync") {
          void currentClientSession().catch(() => undefined);
        }
        clearSessionSnapshot();
        resetCatalog();
        setStatus(null);
        setSession(null);
        setLoginError(clientErrorPresentation(cause).title);
        return true;
      default:
        return false;
    }
  }, [resetCatalog]);

  const reloadCatalog = useCallback((synchronize = false, showLocal = false): Promise<void> => {
    if (synchronize) {
      // A cached GET started before sync must neither satisfy nor overwrite this refresh.
      catalogGeneration.current++;
      catalogRequest.current = null;
    }
    if (catalogRequest.current) return catalogRequest.current;
    const generation = catalogGeneration.current;
    const request = (async () => {
      let syncError: unknown = null;
      try {
        if (synchronize) {
          try {
            const syncRequest = syncClientPolicy();
            const preview = showLocal ? getLocalKeyRouteOptions().then(options => {
              if (generation === catalogGeneration.current) setLocalKeyRouteOptions(options);
            }) : null;
            const [sync] = await Promise.all([syncRequest, preview]);
            if (sync.syncing || sync.failed || sync.lastSuccessAt === null) {
              syncError = browserFailure(UserClientWebErrorCode.USER_CLIENT_WEB_POLICY_SYNC_INCOMPLETE);
            }
          } catch (cause) {
            if (generation !== catalogGeneration.current || endRejectedSession(cause)) return;
            syncError = cause;
          }
        }
        if (generation !== catalogGeneration.current) return;
        const options = await getLocalKeyRouteOptions();
        if (generation !== catalogGeneration.current) return;
        setLocalKeyRouteOptions(options);
        if (syncError) {
          setError(clientErrorPresentation(syncError));
        }
      } catch (cause) {
        if (generation === catalogGeneration.current && !endRejectedSession(cause)) {
          setError(clientErrorPresentation(syncError ?? cause));
        }
      } finally {
        if (generation === catalogGeneration.current) {
          catalogRequest.current = null;
        }
      }
    })();
    catalogRequest.current = request;
    return request;
  }, [endRejectedSession]);

  useEffect(() => {
    if (sessionStarted.current) return;
    sessionStarted.current = true;
    void checkSession();
  }, []);

  useEffect(() => {
    if (!session || !routingSessionKey || !enterpriseOrgId || !teeTrustStatus || busy) return;
    const evaluationKey = `${routingSessionKey}:${enterpriseOrgId}`;
    if (evaluatedEnterpriseOrgKey.current === evaluationKey) return;
    evaluatedEnterpriseOrgKey.current = evaluationKey;
    if (!enterpriseOrgConfirmed) {
      setConfirmOrgOpen(true);
    }
  }, [session, routingSessionKey, enterpriseOrgId, teeTrustStatus, busy, enterpriseOrgConfirmed]);

  const updatePollIntervalMs = updateStatus?.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION
    ? 2_000
    : installingUpdate || ACTIVE_UPDATE_PHASES.includes(updateStatus?.phase ?? "")
      ? 500
      : 30_000;

  useEffect(() => {
    if (!session) return;
    const timer = window.setInterval(() => {
      void getClientUpdate()
        .then((snapshot) => setUpdateStatus(snapshot))
        .catch(() => undefined);
    }, updatePollIntervalMs);
    return () => window.clearInterval(timer);
  }, [session, updatePollIntervalMs]);

  async function checkSession() {
    setBusy(true);
    setLoginError(null);
    try {
      const nextSession = await currentClientSession();
      writeSessionSnapshot(nextSession);
      setSession(nextSession);
      await refreshAll(true, false, true);
    } catch (nextError) {
      if (endRejectedSession(nextError)) return;
      if (nextError instanceof ClientApiError && nextError.status === 401) {
        clearSessionSnapshot();
        setSession(null);
      } else if (sessionRef.current) {
        setError(clientErrorPresentation(nextError));
      } else {
        setSession(null);
        setLoginError(clientErrorPresentation(nextError).title);
      }
    } finally {
      setBusy(false);
    }
  }

  async function run(action: () => Promise<void>, propagateError = false) {
    setBusy(true);
    setNotice(null);
    setError(null);
    try {
      await action();
    } catch (nextError) {
      const rejected = endRejectedSession(nextError);
      if (propagateError) throw nextError;
      if (!rejected) setError(clientErrorPresentation(nextError));
    } finally {
      setBusy(false);
    }
  }

  async function refreshAll(synchronize = true, refreshRouting = false, showLocal = false) {
    await run(async () => {
      const nextStatus = await getConnectionStatus();
      setStatus(nextStatus);
      if (!nextStatus.apiKeyPresent) {
        resetCatalog();
        routing.reset();
        return;
      }
      await Promise.all([
        reloadCatalog(synchronize, showLocal),
        storedClientUsers().then(setStoredUsers),
        getTeeTrustStatus().then(setTeeTrustStatus),
        getClientUpdate().then(setUpdateStatus),
        refreshRouting && personalRouting && routingSessionKey && (routing.snapshot || activeSection === CLIENT_SECTION.PLATFORM_ROUTING)
          ? routing.refresh(routingSessionKey)
          : null,
      ]);
    });
  }

  async function login(apiKey: string) {
    setBusy(true);
    setLoginError(null);
    resetCatalog();
    routing.reset();
    setStatus(null);
    try {
      const nextSession = await loginClientSession(apiKey);
      writeSessionSnapshot(nextSession);
      setSession(nextSession);
      await refreshAll(false);
    } catch (nextError) {
      setLoginError(clientErrorPresentation(nextError).title);
    } finally {
      setBusy(false);
    }
  }

  async function logout() {
    await run(async () => {
      await logoutClientSession();
      clearSessionSnapshot();
      setSession(null);
      setStatus(null);
      resetCatalog();
      routing.reset();
      setStoredUsers([]);
    });
  }

  async function clearLocalData() {
    setBusy(true);
    setNotice(null);
    setError(null);
    try {
      await clearLocalClientData();
      clearSessionSnapshot();
      setSession(null);
      setStatus(null);
      resetCatalog();
      routing.reset();
      setTeeTrustStatus(null);
      setStoredUsers([]);
    } catch (nextError) {
      setError(clientErrorPresentation(nextError));
      throw nextError;
    } finally {
      setBusy(false);
    }
  }

  async function activateKey(nextSession: ClientSession) {
    resetCatalog();
    setStoredUsers([]);
    setStatus(null);
    routing.reset();
    writeSessionSnapshot(nextSession);
    setSession(nextSession);
    await refreshAll(false);
    setNotice(t("notices.keySwitched"));
  }

  async function switchUser(userId: string, apiKeyId: string) {
    await run(async () => activateKey(await switchClientSession(userId, apiKeyId)));
  }

  async function addKey(value: string) {
    await run(async () => activateKey(await addClientKey(value)), true);
  }

  async function forgetKey(user: StoredClientUser) {
    await run(async () => {
      await forgetClientKey(user);
      setStoredUsers(await storedClientUsers());
    }, true);
  }

  async function refreshTrust() {
    await run(async () => {
      setTeeTrustStatus(await getTeeTrustStatus());
      setNotice(t("notices.trustRefreshed"));
    });
  }

  async function refreshTrustSilently() {
    if (trustRefreshInFlight.current) return;
    trustRefreshInFlight.current = true;
    try {
      setTeeTrustStatus(await getTeeTrustStatus());
    } catch (nextError) {
      if (!endRejectedSession(nextError)) {
        console.error("Background TEE trust refresh failed", nextError);
      }
    } finally {
      trustRefreshInFlight.current = false;
    }
  }

  async function saveTrustPolicy(update: TeeTrustPolicyUpdate) {
    await run(async () => {
      setTeeTrustStatus(await saveTeeTrustPolicy(update));
      setNotice(t("notices.trustSaved"));
    });
  }

  async function confirmEnterpriseOrg() {
    if (!teeTrustStatus || !enterpriseOrgId) return;
    const next = appendConfirmedOrgId(teeTrustStatus.upstreamDomainPolicy, enterpriseOrgId);
    await saveTrustPolicy({ upstreamDomainPolicy: next });
    setConfirmOrgOpen(false);
  }

  async function checkUpdate() {
    if (updateInstallInFlight.current ||
      ACTIVE_UPDATE_PHASES.includes(updateStatus?.phase ?? "")) return;
    await run(async () => {
      setUpdateStatus(await checkClientUpdate());
    });
  }

  async function saveAutoUpdate(enabled: boolean) {
    await run(async () => {
      setUpdateStatus(await saveClientUpdatePreferences(enabled));
    });
  }

  async function installUpdate() {
    if (busy || updateInstallInFlight.current ||
      INSTALL_IN_PROGRESS_PHASES.includes(updateStatus?.phase ?? "")) return;
    updateInstallInFlight.current = true;
    setInstallingUpdate(true);
    try {
      await run(async () => {
        const snapshot = await installClientUpdate();
        setUpdateStatus(snapshot);
        setNotice(snapshot.phase === CLIENT_UPDATE_PHASE.FAILED || snapshot.phase === CLIENT_UPDATE_PHASE.PENDING_CONFIRMATION ? null
          : t(snapshot.phase === CLIENT_UPDATE_PHASE.COMPLETED ? "notices.updateCompleted" : "notices.updateInstalling"));
      });
    } finally {
      setInstallingUpdate(false);
      updateInstallInFlight.current = false;
    }
  }

  function enterRoutingEdit() {
    if (busy || !personalRouting || !routing.snapshot?.ready) return false;
    setEditingRouting(true);
    return true;
  }

  function selectSection(section: ClientSection) {
    if (section !== CLIENT_SECTION.PLATFORM_ROUTING) setEditingRouting(false);
    setActiveSection(section);
  }

  function importToCcSwitch(app: CcSwitchApp) {
    if (!session || !status?.apiKeyPresent || busy) return;
    const label = session.apiKeyName || session.username || t("settings.currentAccount");
    const { bindAddr } = status;
    const declaredGateway = desktopToolConfigAvailable() ? enterprise?.orgGatewayBaseUrl : window.location.origin;
    void run(async () => {
      const { credential } = await getAgentGatewayCredential();
      window.location.href = buildCcSwitchProviderImportUrl({ label, credential }, bindAddr, app, declaredGateway);
    });
  }

  const routingActions = (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5 justify-self-center">
      {status?.apiKeyPresent && <>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button type="button" size="sm" variant="outline" className="h-8 gap-1.5 px-2.5 text-xs" disabled={busy}
              aria-label={t("localKeys.importCcSwitch")} title={t("localKeys.importCcSwitch")}>
              <Upload className="size-3.5" />
              <span className="hidden @min-[32rem]:inline">{t("localKeys.importCcSwitch")}</span>
              <ChevronDown className="hidden size-3 text-muted-foreground @min-[32rem]:block" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {CC_SWITCH_IMPORT_TARGETS.map(target => <DropdownMenuItem key={target.app} onSelect={() => importToCcSwitch(target.app)}>
              {t("localKeys.importApp", { app: target.label })}
            </DropdownMenuItem>)}
          </DropdownMenuContent>
        </DropdownMenu>
        <Button type="button" size="sm" variant="outline" className="h-8 gap-1.5 px-2.5 text-xs" disabled={busy}
          aria-label={t("localKeys.nativeAgent")} title={t("localKeys.nativeAgent")} onClick={() => selectSection(CLIENT_SECTION.AGENTS)}>
          <Monitor className="size-3.5" /><span className="hidden @min-[32rem]:inline">{t("localKeys.nativeAgent")}</span>
        </Button>
      </>}
      {personalRouting && (
        <Button type="button" size="sm" className="h-8 gap-2 px-2.5 text-xs" disabled={busy || !routing.snapshot?.ready} onClick={enterRoutingEdit}>
          {routing.snapshot?.ready ? <><Pencil className="size-4" />{t("common.edit")}</> : t("localKeys.policySyncing")}
        </Button>
      )}
    </div>
  );

  const section = (() => {
    switch (activeSection) {
      case CLIENT_SECTION.AGENTS:
        if (!session) return null;
        return <AgentProvidersPanel key={session.apiKeyId} session={session} onImport={importToCcSwitch} />;
      case CLIENT_SECTION.PLATFORM_ROUTING:
        if (!session || !routingSessionKey) return null;
        if (!localKeyRouteOptions && busy) return <PlatformRoutingSkeleton />;
        if (!status?.apiKeyPresent) {
          return (
            <p className="m-auto px-4 text-center text-sm text-muted-foreground">
              {error?.title ?? t("shell.keyWaiting")}
            </p>
          );
        }
        if (!localKeyRouteOptions) {
          return <div className="m-auto grid justify-items-center gap-3 px-4 text-center text-sm">
            <p role="alert">{error?.title ?? t("shell.keyWaiting")}</p>
            <Button variant="outline" onClick={() => void refreshAll()}>{t("common.sync")}</Button>
          </div>;
        }
        if (enterprise?.managedByOrg) {
          return <EnterpriseWorkspacePanel
            key={routingSessionKey}
            enterprise={enterprise}
            keyName={session.apiKeyName}
            keyPreview={session.apiKeyPreview}
            bindAddr={status.bindAddr}
            busy={busy}
            trustStatus={teeTrustStatus}
            onOpenOrgConfirm={() => setConfirmOrgOpen(true)}
            onImportCcSwitch={importToCcSwitch}
            onOpenNativeAgents={() => selectSection(CLIENT_SECTION.AGENTS)}
            onOpenUsage={() => selectSection(CLIENT_SECTION.REQUESTS)}
          />;
        }
        return <PlatformRoutingPage key={routingSessionKey}
          preferenceId={session.userId}
          data={routing.snapshot?.data} error={routing.snapshot?.error} keyName={session?.apiKeyName} editing={editingRouting} browseActions={routingActions}
          trustStatus={teeTrustStatus} trustBusy={busy} onSaveTrustPolicy={saveTrustPolicy}
          onEnterEdit={enterRoutingEdit} onExitEdit={() => setEditingRouting(false)} onSaved={policy => {
            routing.updatePolicy(routingSessionKey, policy);
            void reloadCatalog();
          }} />;
      case CLIENT_SECTION.REQUESTS:
        if (!localKeyRouteOptions) return <div className="h-40 animate-pulse rounded-xl bg-muted" />;
        return <UsageRecordsPage key={routingSessionKey} managed={!!enterprise?.managedByOrg} preferenceId={enterprise?.managedByOrg ? routingSessionKey! : session?.userId ?? "anonymous"} portalBaseUrl={status?.portalBaseUrl} routeOptions={localKeyRouteOptions?.routes ?? []} />;
      case CLIENT_SECTION.TRUST:
        return (
          <TeeTrustPage
            busy={busy}
            status={teeTrustStatus}
            onRefresh={() => void refreshTrust()}
            onSilentRefresh={() => void refreshTrustSilently()}
            onSavePolicy={saveTrustPolicy}
          />
        );
      case CLIENT_SECTION.OUTBOUND_ALLOWLIST:
        return (
          <OutboundAllowlistPage
            busy={busy}
            status={teeTrustStatus}
            enterprise={enterprise}
            catalogChannels={trustCatalogChannels}
            onRefresh={() => void refreshTrust()}
            onSavePolicy={saveTrustPolicy}
          />
        );
    }
  })();

  if (session === undefined) {
    return <SessionCheckOverlay />;
  }
  if (!session) {
    return <SessionGate busy={busy} error={loginError} onLogin={login} />;
  }

  return (
    <AppShell
      activeSection={activeSection}
      allowedSpeeds={enterprise?.allowedSpeeds}
      managedByOrg={localKeyRouteOptions ? Boolean(enterprise?.managedByOrg) : undefined}
      apiKeyPresent={Boolean(status?.apiKeyPresent)}
      bindAddr={status?.bindAddr}
      busy={busy}
      error={error}
      notice={notice}
      session={session}
      updateStatus={updateStatus}
      accountControl={<ClientAccountMenu session={session} enterprise={enterprise} storedUsers={storedUsers} desktopMode={desktopToolConfigAvailable()} onAddKey={addKey} onForgetKey={forgetKey} busy={busy} onSwitchUser={switchUser} onLogout={logout} onClearLocalData={clearLocalData} />}
      onCheckUpdate={checkUpdate}
      onInstallUpdate={installUpdate}
      onAutoUpdateChange={saveAutoUpdate}
      onRefresh={() => void refreshAll(true, !editingRouting)}
      onSectionChange={selectSection}
    >
      {section}
      {confirmOrgOpen && enterprise?.managedByOrg && enterpriseOrgId && teeTrustStatus && !enterpriseOrgConfirmed ? (
        <EnterpriseOrgConfirmDialog
          enterprise={enterprise}
          orgId={enterpriseOrgId}
          busy={busy}
          onClose={() => setConfirmOrgOpen(false)}
          onConfirm={confirmEnterpriseOrg}
        />
      ) : null}
    </AppShell>
  );
}
