import { applyAccountLifecycleSnapshot, applyAccountLifecycleUpdate, emptyAccountLifecycleProjection } from "../../domain/account-lifecycle-updates";
import { browserError } from "../../api";
import { organizationAccountCatalog } from "../../domain/llm-provider-channel-catalog";
import { useEffect, useRef, useState } from "react";
import {
  checkPartnerSession,
  checkClientRoutingPolicy,
  clientUpdateStatus,
  getPartnerWebStatus,
  logoutPartnerSession,
  partnerPrivateSpaces,
  listOrgCustomChannels,
  partnerProxies,
  partnerLlmAccountEvents as readPartnerLlmAccountEvents,
  providerChannelTree,
  partnerLlmAccountLifecycle,
  partnerLlmAccountLifecycleRow,
  type PartnerLlmAccountLifecycleUpdate,
  type PartnerLlmAccountLifecycleSnapshot,
  type PartnerSessionView,
  type PartnerInstanceAccess,
  type PartnerLlmAccountEventView,
  type PartnerLlmAccountLifecycleView,
  type PartnerPrivateSpaceView,
  type LlmProviderChannelTreeView,
  type PartnerWebStatus,
  type PartnerProxyView
} from "../../api";
import {
  MAX_PARTNER_LLM_ACCOUNT_EVENTS,
  parsePartnerLlmAccountEvent,
  pushPartnerLlmAccountEvent
} from "../../domain/partner-llm-account-events";
import {
  displayApiErrorMessage,
  isSessionAuthFailure,
  } from "../../domain/partner-web-errors";
import { receiveProbeProgress, clearProbeProgress, setProbeConnected } from "../../domain/probe-progress";
import type { Translate } from "../../domain/llm-provider";
import type { ShellNotice } from "./partner-shell";

export type SessionCheckState = "loading" | "missing" | "checking" | "checkingVersion" | "valid" | "invalid" | "networkError" | "versionError" | "instanceError";

type PartnerWebStateOptions = {
  t: Translate;
  onNotice: (notice: ShellNotice | null) => void;
  onError: (error: unknown) => void;
};

type RefreshOptions = {
  loadRemoteState?: boolean;
};

type RemotePartnerState = {
  generation: number;
  nextLifecycleRows: PartnerLlmAccountLifecycleSnapshot | null;
  nextEvents: PartnerLlmAccountEventView[];
  nextLlmProviderChannelTree: LlmProviderChannelTreeView[];
  nextPrivateSpaces: PartnerPrivateSpaceView[];
  nextLifecycleError: string | null;
};

export function usePartnerWebState({
  t: _t,
  onNotice,
  onError
}: PartnerWebStateOptions) {
  const [status, setStatus] = useState<PartnerWebStatus | null>(null);
  const [lifecycleRows, setLifecycleRows] = useState<PartnerLlmAccountLifecycleView[]>([]);
  const [lifecycleError, setLifecycleError] = useState<string | null>(null);
  const [partnerLlmAccountEvents, setPartnerLlmAccountEvents] = useState<PartnerLlmAccountEventView[]>([]);
  const [providerChannels, setLlmProviderChannels] = useState<LlmProviderChannelTreeView[]>([]);
  const [privateSpaces, setPrivateSpaces] = useState<PartnerPrivateSpaceView[]>([]);
  const [proxies, setProxies] = useState<PartnerProxyView[]>([]);
  const [partnerSession, setPartnerSession] = useState<PartnerSessionView | null>(null);
  const [instanceAccess, setInstanceAccess] = useState<PartnerInstanceAccess | null>(null);
  const [updateRequired, setUpdateRequired] = useState(false);
  const [streamReconnectKey, setStreamReconnectKey] = useState(0);
  const [sessionCheckState, setSessionCheckState] = useState<SessionCheckState>("loading");
  const [sessionCheckError, setSessionCheckError] = useState<string | null>(null);
  const onNoticeRef = useRef(onNotice);
  onNoticeRef.current = onNotice;
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  const previousInstanceAccess = useRef<PartnerInstanceAccess | null>(null);
  const accountStreamClosed = useRef(false);
  const streamCloseCheck = useRef<Promise<void> | null>(null);
  const sessionCheckEpoch = useRef(0);
  const lifecycleGeneration = useRef(0);
  const lifecycleEventRefresh = useRef<Promise<PartnerLlmAccountLifecycleView[] | null> | null>(null);
  const lifecycleSyncRequested = useRef(false);
  const lifecycleProjection = useRef(emptyAccountLifecycleProjection());
  const lifecycleSnapshotRequest = useRef<Promise<PartnerLlmAccountLifecycleSnapshot> | null>(null);
  const metadataEpoch = useRef(0);
  const metadataFailure = useRef<{ retryAt: number; error: unknown } | null>(null);
  const metadataCache = useRef<{ at: number; channels: LlmProviderChannelTreeView[]; spaces: PartnerPrivateSpaceView[] } | null>(null);
  const metadataRequest = useRef<Promise<{ channels: LlmProviderChannelTreeView[]; spaces: PartnerPrivateSpaceView[] }> | null>(null);

  async function readMetadata(force = false) {
    const cached = metadataCache.current;
    if (!force && cached && Date.now() - cached.at < 300_000) return cached;
    if (metadataRequest.current) return metadataRequest.current;
    const failure = metadataFailure.current;
    if (failure && Date.now() < failure.retryAt) {
      if (cached) return cached;
      throw failure.error;
    }
    const epoch = metadataEpoch.current;
    const request = Promise.allSettled([providerChannelTree(), partnerPrivateSpaces()])
      .then(([channels, spaces]) => {
        // Wait for both endpoints even when one fails immediately, so its slow
        // sibling remains part of the flight and cannot accumulate behind it.
        if (channels.status === "rejected") throw channels.reason;
        if (spaces.status === "rejected") throw spaces.reason;
        const result = { channels: channels.value, spaces: spaces.value };
        if (epoch === metadataEpoch.current) {
          metadataCache.current = { at: Date.now(), ...result };
          metadataFailure.current = null;
        }
        return result;
      })
      .catch(error => {
        if (epoch === metadataEpoch.current) metadataFailure.current = { retryAt: Date.now() + 30_000, error };
        throw error;
      });
    metadataRequest.current = request;
    try { return await request; }
    finally { if (metadataRequest.current === request) metadataRequest.current = null; }
  }

  function applyLifecycleRows(snapshot: PartnerLlmAccountLifecycleSnapshot) {
    lifecycleProjection.current = applyAccountLifecycleSnapshot(lifecycleProjection.current, snapshot);
    setLifecycleRows(lifecycleProjection.current.rows);
  }

  function applyPartnerLlmAccountLifecycleUpdate(update: PartnerLlmAccountLifecycleUpdate, allowInsert = true) {
    lifecycleProjection.current = applyAccountLifecycleUpdate(lifecycleProjection.current, update, allowInsert);
    setLifecycleRows(lifecycleProjection.current.rows);
  }

  function upsertPartnerLlmAccountLifecycleRows(rows: PartnerLlmAccountLifecycleView[], credentialRegistrationId: string): Promise<PartnerLlmAccountLifecycleView | null> {
    // Action responses can contain a list assembled before a concurrent event.
    // Reproject only the affected registration through the ordered read boundary.
    const purpose = rows.find(row => row.remote?.credentialRegistrationId === credentialRegistrationId)?.remote?.accountPurpose;
    return refreshPartnerLlmAccountLifecycleRow(credentialRegistrationId, purpose);
  }

  async function refreshPartnerLlmAccountLifecycleRow(credentialRegistrationId: string, accountPurpose?: string): Promise<PartnerLlmAccountLifecycleView | null> {
    const epoch = metadataEpoch.current;
    const current = lifecycleProjection.current.rows.find(row => row.remote?.credentialRegistrationId === credentialRegistrationId);
    const update = await partnerLlmAccountLifecycleRow(credentialRegistrationId, current?.remote?.accountPurpose ?? accountPurpose);
    if (epoch !== metadataEpoch.current) return null;
    applyPartnerLlmAccountLifecycleUpdate(update, false);
    return lifecycleProjection.current.rows.find(row => row.remote?.credentialRegistrationId === credentialRegistrationId) ?? null;
  }

  function readLifecycleSnapshot() {
    if (lifecycleSnapshotRequest.current) return lifecycleSnapshotRequest.current;
    const request = partnerLlmAccountLifecycle().finally(() => {
      if (lifecycleSnapshotRequest.current === request) lifecycleSnapshotRequest.current = null;
    });
    lifecycleSnapshotRequest.current = request;
    return request;
  }

  async function readRemotePartnerState(session = partnerSession): Promise<RemotePartnerState> {
    const generation = ++lifecycleGeneration.current;
    if (session?.isOrgPartnerKey) {
      const [snapshot, events, channels, customChannels] = await Promise.all([
        readLifecycleSnapshot(), readPartnerLlmAccountEvents(), providerChannelTree(), listOrgCustomChannels(),
      ]);
      return {
        generation,
        nextLifecycleRows: snapshot,
        nextEvents: events,
        nextLlmProviderChannelTree: organizationAccountCatalog(channels, customChannels, _t("byok:sourceCustom")),
        nextPrivateSpaces: [],
        nextLifecycleError: null
      };
    }
    const [nextLifecycleRows, nextEvents, metadata] = await Promise.all([
      readLifecycleSnapshot(),
      readPartnerLlmAccountEvents().catch((error) => {
        console.error("Failed to load partner account events", error);
        return [];
      }),
      readMetadata(true)
    ]);
    return {
      generation,
      nextLifecycleRows,
      nextEvents,
      nextLlmProviderChannelTree: metadata.channels,
      nextPrivateSpaces: metadata.spaces,
      nextLifecycleError: null
    };
  }

  function applyRemotePartnerState(remoteState: RemotePartnerState) {
    if (remoteState.generation !== lifecycleGeneration.current) return;
    if (remoteState.nextLifecycleRows) {
      applyLifecycleRows(remoteState.nextLifecycleRows);
    } else {
      lifecycleProjection.current = emptyAccountLifecycleProjection();
      setLifecycleRows([]);
    }
    setPartnerLlmAccountEvents(remoteState.nextEvents.slice(0, MAX_PARTNER_LLM_ACCOUNT_EVENTS));
    setLlmProviderChannels(remoteState.nextLlmProviderChannelTree);
    setPrivateSpaces(remoteState.nextPrivateSpaces);
    setLifecycleError(remoteState.nextLifecycleError);
  }

  function clearRemotePartnerState() {
    lifecycleGeneration.current += 1;
    metadataEpoch.current += 1;
    metadataCache.current = null;
    metadataFailure.current = null;
    metadataRequest.current = null;
    lifecycleProjection.current = emptyAccountLifecycleProjection();
    lifecycleSnapshotRequest.current = null;
    setLifecycleRows([]);
    setPartnerLlmAccountEvents([]);
    setLlmProviderChannels([]);
    setPrivateSpaces([]);
    setLifecycleError(null);
    lifecycleEventRefresh.current = null;
    lifecycleSyncRequested.current = false;
  }

  function clearAuthenticatedPartnerState() {
    setProxies([]);
    clearRemotePartnerState();
  }

  async function refresh(options: RefreshOptions = {}) {
    const nextStatus = await getPartnerWebStatus();
    setStatus(nextStatus);
    const shouldLoadRemoteState = nextStatus.authenticated && sessionCheckState === "valid"
      && (instanceAccess === "available" || instanceAccess === "unavailable")
      && options.loadRemoteState !== false;
    if (shouldLoadRemoteState) {
      const required = await requiredUpdateActive();
      setUpdateRequired(required);
      if (!required) {
        if (accountStreamClosed.current) {
          accountStreamClosed.current = false;
          setStreamReconnectKey((value) => value + 1);
        }
        setProxies(await partnerProxies());
        const expectedRemoteGeneration = lifecycleGeneration.current + 1;
        try {
          applyRemotePartnerState(await readRemotePartnerState());
        } catch (error) {
          if (isSessionAuthFailure(error)) {
            expirePartnerSession(displayApiErrorMessage(error));
          } else if (lifecycleGeneration.current === expectedRemoteGeneration) {
            setLifecycleError(displayApiErrorMessage(error));
          }
        }
      } else {
        clearAuthenticatedPartnerState();
      }
    } else {
      clearAuthenticatedPartnerState();
    }
  }

  function expirePartnerSession(displayMessage: string) {
    beginSessionCheck();
    setSessionCheckError(displayMessage);
    setSessionCheckState("invalid");
    onNoticeRef.current({ tone: "destructive", text: displayMessage });
    void logoutPartnerSession().catch(() => {});
  }

  function beginSessionCheck(state: "loading" | "checking" = "loading") {
    const epoch = ++sessionCheckEpoch.current;
    accountStreamClosed.current = false;
    streamCloseCheck.current = null;
    setUpdateRequired(false);
    setPartnerSession(null);
    setSessionCheckState(state);
    setSessionCheckError(null);
    clearAuthenticatedPartnerState();
    return epoch;
  }

  async function loadInitialStatus() {
    beginSessionCheck("loading");
    try {
      await refresh({ loadRemoteState: false });
    } catch (error) {
      setSessionCheckState("networkError");
      setSessionCheckError(displayApiErrorMessage(error));
      onErrorRef.current(error);
    }
  }

  async function validatePartnerSession() {
    const epoch = beginSessionCheck("checking");
    try {
      const session = await checkPartnerSession();
      if (epoch !== sessionCheckEpoch.current) return false;
      if (!session.valid) {
        throw browserError("PARTNER_WEB_API_KEY_INVALID");
      }
      setSessionCheckState("checkingVersion");
      let nextUpdateRequired: boolean;
      try {
        nextUpdateRequired = await checkClientRoutingPolicy();
      } catch (error) {
        if (epoch !== sessionCheckEpoch.current) return false;
        setSessionCheckError(displayApiErrorMessage(error));
        setSessionCheckState("versionError");
        return false;
      }
      if (epoch !== sessionCheckEpoch.current) return false;
      // Subsequent failures belong to loading the account session.
      setSessionCheckState("checking");
      if (nextUpdateRequired) {
        setUpdateRequired(true);
        setPartnerSession(session);
        clearAuthenticatedPartnerState();
        setSessionCheckState("valid");
        setSessionCheckError(null);
        onNoticeRef.current(null);
        return true;
      }
      setUpdateRequired(false);
      const [nextProxies, remoteState] = await Promise.all([
        partnerProxies(),
        readRemotePartnerState(session)
      ]);
      if (epoch !== sessionCheckEpoch.current) return false;
      setPartnerSession(session);
      setProxies(nextProxies);
      applyRemotePartnerState(remoteState);
      setSessionCheckState("valid");
      onNoticeRef.current(null);
      return true;
    } catch (error) {
      if (epoch !== sessionCheckEpoch.current) return false;
      const displayMessage = displayApiErrorMessage(error);
      setPartnerSession(null);
      clearAuthenticatedPartnerState();
      setSessionCheckError(displayMessage);
      if (isSessionAuthFailure(error)) {
        setSessionCheckState("invalid");
        onNoticeRef.current({ tone: "destructive", text: displayMessage });
        void logoutPartnerSession().catch(() => {});
      } else {
        setSessionCheckState("networkError");
      }
      return false;
    }
  }

  function handleAccountStreamClosed(streamName: string, epoch: number) {
    if (epoch !== metadataEpoch.current) return;
    accountStreamClosed.current = true;
    console.error(`${streamName} closed permanently`);
    if (streamCloseCheck.current) return;
    const check = (async () => {
      try {
        const session = await checkPartnerSession();
        if (epoch !== metadataEpoch.current) return;
        if (!session.valid) {
          throw browserError("PARTNER_WEB_API_KEY_INVALID");
        }
        const required = await checkClientRoutingPolicy();
        if (epoch !== metadataEpoch.current) return;
        if (required) {
          setUpdateRequired(true);
          clearAuthenticatedPartnerState();
          return;
        }
        const error = browserError("PARTNER_WEB_API_REQUEST_FAILED");
        setLifecycleError(displayApiErrorMessage(error));
        onErrorRef.current(error);
      } catch (error) {
        if (epoch !== metadataEpoch.current) return;
        const displayMessage = displayApiErrorMessage(error);
        if (isSessionAuthFailure(error)) {
          expirePartnerSession(displayMessage);
        } else {
          setLifecycleError(displayMessage);
          onErrorRef.current(error);
        }
      }
    })().finally(() => {
      if (streamCloseCheck.current === check) streamCloseCheck.current = null;
    });
    streamCloseCheck.current = check;
  }

  async function refreshPartnerLlmAccountLifecycleFromEvent() {
    lifecycleSyncRequested.current = true;
    if (lifecycleEventRefresh.current) return lifecycleEventRefresh.current;
    async function synchronizeRequestedRows(): Promise<PartnerLlmAccountLifecycleView[] | null> {
      let result: PartnerLlmAccountLifecycleView[] | null = null;
      do {
        lifecycleSyncRequested.current = false;
        const generation = ++lifecycleGeneration.current;
        try {
          const rows = await readLifecycleSnapshot();
          if (generation === lifecycleGeneration.current) {
            applyLifecycleRows(rows);
            setLifecycleError(null);
            result = lifecycleProjection.current.rows;
          }
        } catch (error) {
          if (isSessionAuthFailure(error)) {
            expirePartnerSession(displayApiErrorMessage(error));
            return null;
          }
          if (generation === lifecycleGeneration.current) {
            setLifecycleError(displayApiErrorMessage(error));
          }
          throw error;
        }
      } while (lifecycleSyncRequested.current && lifecycleEventRefresh.current === request);
      return result;
    }
    const request = synchronizeRequestedRows();
    lifecycleEventRefresh.current = request;
    try { return await request; }
    finally { if (lifecycleEventRefresh.current === request) lifecycleEventRefresh.current = null; }
  }

  useEffect(() => {
    if (!status?.authenticated) return;
    let closed = false;
    const source = new EventSource("/api/instance-access/stream");
    source.onmessage = (event) => {
      if (closed) return;
      const access = event.data as PartnerInstanceAccess;
      setInstanceAccess(access);
      if (access === "unauthorized") {
        expirePartnerSession(displayApiErrorMessage(browserError("PARTNER_WEB_API_KEY_INVALID")));
        return;
      }
      if (access === "disabled" || access === "rechecking") {
        beginSessionCheck();
      }
    };
    source.onerror = () => {
      if (closed) return;
      if (source.readyState === EventSource.CLOSED) {
        console.error("Instance access event stream closed permanently");
        beginSessionCheck();
        setInstanceAccess(null);
        setSessionCheckState("instanceError");
      }
    };
    return () => {
      closed = true;
      source.close();
      setInstanceAccess(null);
    };
  }, [status?.authenticated, status?.userId]);

  useEffect(() => {
    void loadInitialStatus();
  }, []);

  useEffect(() => {
    const previousAccess = previousInstanceAccess.current;
    previousInstanceAccess.current = instanceAccess;
    if (!status) {
      return;
    }
    if (!status.authenticated) {
      setUpdateRequired(false);
      setPartnerSession(null);
      setSessionCheckState("missing");
      setSessionCheckError(null);
      clearAuthenticatedPartnerState();
      return;
    }
    const recoveredFromUnavailable = previousAccess === "unavailable" && instanceAccess === "available";
    if ((instanceAccess === "available" || instanceAccess === "unavailable")
        && (sessionCheckState === "loading" || sessionCheckState === "missing")) {
      void validatePartnerSession();
    } else if (recoveredFromUnavailable
        && (sessionCheckState === "networkError" || sessionCheckState === "versionError" || sessionCheckState === "instanceError")) {
      void validatePartnerSession();
    }
  }, [instanceAccess, sessionCheckState, status?.authenticated]);

  useEffect(() => {
    if (sessionCheckState !== "valid" || updateRequired || !status?.authenticated || !partnerSession?.userId || partnerSession.isOrgPartnerKey) {
      return;
    }
    let closed = false;
    const epoch = metadataEpoch.current;
    const source = new EventSource("/api/partner-llm-account-events/stream");
    const refreshOnOpen = () => {
      if (closed || epoch !== metadataEpoch.current) return;
      setProbeConnected(true);
      void refreshPartnerLlmAccountLifecycleFromEvent().catch((error) => onErrorRef.current(error));
    };
    const handleError = () => {
      if (closed) return;
      setProbeConnected(false);
      if (source.readyState === EventSource.CLOSED) {
        handleAccountStreamClosed("Partner account event stream", epoch);
      }
    };
    const refreshFromEvent = (event: MessageEvent) => {
      if (closed || epoch !== metadataEpoch.current) return;
      if (receiveProbeProgress(event.data)) return;
      const accountEvent = parsePartnerLlmAccountEvent(event.data);
      if (accountEvent) {
        if (accountEvent.eventId) {
          setPartnerLlmAccountEvents((current) => pushPartnerLlmAccountEvent(current, accountEvent));
        }
        if (accountEvent.lifecycleUpdate) applyPartnerLlmAccountLifecycleUpdate(accountEvent.lifecycleUpdate);
      }
    };
    source.addEventListener("open", refreshOnOpen);
    source.addEventListener("error", handleError);
    source.addEventListener("partnerLlmAccountChanged", refreshFromEvent);
    return () => {
      closed = true;
      source.removeEventListener("open", refreshOnOpen);
      source.removeEventListener("error", handleError);
      source.removeEventListener("partnerLlmAccountChanged", refreshFromEvent);
      source.close();
      clearProbeProgress();
      setProbeConnected(false);
    };
  }, [partnerSession?.userId, partnerSession?.isOrgPartnerKey, sessionCheckState, status?.authenticated, streamReconnectKey, updateRequired]);

  useEffect(() => {
    if (sessionCheckState !== "valid" || updateRequired || !status?.authenticated || !partnerSession?.userId) {
      return;
    }
    let closed = false;
    const epoch = metadataEpoch.current;
    const source = new EventSource("/api/account-command-events/stream");
    const refreshOnOpen = () => {
      if (closed || epoch !== metadataEpoch.current) return;
      void refreshPartnerLlmAccountLifecycleFromEvent().catch((error) => onErrorRef.current(error));
    };
    const handleError = () => {
      if (closed) return;
      if (source.readyState === EventSource.CLOSED) {
        handleAccountStreamClosed("Account command event stream", epoch);
      }
    };
    const refreshLocalOperations = (event: MessageEvent) => {
      if (closed || epoch !== metadataEpoch.current) return;
      try { applyPartnerLlmAccountLifecycleUpdate(JSON.parse(event.data) as PartnerLlmAccountLifecycleUpdate); }
      catch (error) { onErrorRef.current(error); }
    };
    source.addEventListener("open", refreshOnOpen);
    source.addEventListener("error", handleError);
    source.addEventListener("accountCommandChanged", refreshLocalOperations);
    source.addEventListener("accountSyncRequired", refreshOnOpen);
    return () => {
      closed = true;
      source.removeEventListener("open", refreshOnOpen);
      source.removeEventListener("error", handleError);
      source.removeEventListener("accountCommandChanged", refreshLocalOperations);
      source.removeEventListener("accountSyncRequired", refreshOnOpen);
      source.close();
    };
  }, [partnerSession?.userId, partnerSession?.isOrgPartnerKey, sessionCheckState, status?.authenticated, streamReconnectKey, updateRequired]);

  return {
    status,
    instanceAccess,
    lifecycleRows,
    lifecycleError,
    partnerLlmAccountEvents,
    providerChannels,
    privateSpaces,
    proxies,
    partnerSession,
    sessionCheckState,
    sessionCheckError,
    refresh,
    loadInitialStatus,
    refreshPartnerLlmAccountLifecycle: refreshPartnerLlmAccountLifecycleFromEvent,
    applyPartnerLlmAccountLifecycleUpdate,
    upsertPartnerLlmAccountLifecycleRows,
    refreshPartnerLlmAccountLifecycleRow,
    beginSessionCheck,
    validatePartnerSession
  };
}

async function requiredUpdateActive() {
  const snapshot = await clientUpdateStatus();
  return snapshot.resolution?.required === true;
}
