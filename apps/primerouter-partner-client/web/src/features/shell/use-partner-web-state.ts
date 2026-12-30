import { applyAccountLifecycleSnapshot, applyAccountLifecycleUpdate, emptyAccountLifecycleProjection } from "../../domain/account-lifecycle-updates";
import { browserError } from "../../api";
import {
  PARTNER_INSTANCE_ACCESS,
  PARTNER_SSE_EVENT,
  SESSION_CHECK_STATE,
  type SessionCheckState,
} from "../../constants/domain";
import { PartnerWebErrorCode } from "../../constants/error-codes";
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

export { SESSION_CHECK_STATE, type SessionCheckState };

const PARTNER_SESSION_SNAPSHOT_KEY = "partner_web_session_snapshot_v1";

type PartnerSessionSnapshot = {
  status: PartnerWebStatus;
  partnerSession: PartnerSessionView | null;
};

function readPartnerSnapshot(): PartnerSessionSnapshot | null {
  try {
    const raw = window.sessionStorage.getItem(PARTNER_SESSION_SNAPSHOT_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<PartnerSessionSnapshot> | null;
    if (!parsed?.status || typeof parsed.status.authenticated !== "boolean" || !parsed.status.authenticated) {
      return null;
    }
    return {
      status: parsed.status,
      partnerSession: parsed.partnerSession ?? null,
    };
  } catch {
    return null;
  }
}

function writePartnerSnapshot(status: PartnerWebStatus | null, partnerSession: PartnerSessionView | null) {
  try {
    if (!status?.authenticated) {
      window.sessionStorage.removeItem(PARTNER_SESSION_SNAPSHOT_KEY);
      return;
    }
    window.sessionStorage.setItem(
      PARTNER_SESSION_SNAPSHOT_KEY,
      JSON.stringify({ status, partnerSession } satisfies PartnerSessionSnapshot),
    );
  } catch {
    // Ignore storage quota or private-mode restrictions.
  }
}

function clearPartnerSnapshot() {
  try {
    window.sessionStorage.removeItem(PARTNER_SESSION_SNAPSHOT_KEY);
  } catch {
    // Ignore storage restrictions.
  }
}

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
  metadataEpoch: number;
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
  const initialSnapshotRef = useRef<PartnerSessionSnapshot | null | undefined>(undefined);
  if (initialSnapshotRef.current === undefined) {
    initialSnapshotRef.current = readPartnerSnapshot();
  }
  const initialSnapshot = initialSnapshotRef.current;

  const [status, setStatus] = useState<PartnerWebStatus | null>(() => initialSnapshot?.status ?? null);
  const [lifecycleRows, setLifecycleRows] = useState<PartnerLlmAccountLifecycleView[]>([]);
  const [lifecycleError, setLifecycleError] = useState<string | null>(null);
  const [partnerLlmAccountEvents, setPartnerLlmAccountEvents] = useState<PartnerLlmAccountEventView[]>([]);
  const [providerChannels, setLlmProviderChannels] = useState<LlmProviderChannelTreeView[]>([]);
  const [privateSpaces, setPrivateSpaces] = useState<PartnerPrivateSpaceView[]>([]);
  const [proxies, setProxies] = useState<PartnerProxyView[]>([]);
  const [partnerSession, setPartnerSession] = useState<PartnerSessionView | null>(() => initialSnapshot?.partnerSession ?? null);
  const [instanceAccess, setInstanceAccess] = useState<PartnerInstanceAccess | null>(null);
  const [updateRequired, setUpdateRequired] = useState(false);
  const [streamReconnectKey, setStreamReconnectKey] = useState(0);
  const [sessionCheckState, setSessionCheckState] = useState<SessionCheckState>(() =>
    initialSnapshot?.status.authenticated ? SESSION_CHECK_STATE.VALID : SESSION_CHECK_STATE.LOADING
  );
  const [sessionCheckError, setSessionCheckError] = useState<string | null>(null);
  const [initialLoading, setInitialLoading] = useState<boolean>(true);
  const onNoticeRef = useRef(onNotice);
  onNoticeRef.current = onNotice;
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  const statusRef = useRef<PartnerWebStatus | null>(status);
  statusRef.current = status;
  const partnerSessionRef = useRef<PartnerSessionView | null>(partnerSession);
  partnerSessionRef.current = partnerSession;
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

  async function readRemotePartnerState(session = partnerSessionRef.current): Promise<RemotePartnerState> {
    const generation = ++lifecycleGeneration.current;
    const epoch = metadataEpoch.current;
    if (session?.isOrgPartnerKey) {
      const [snapshot, events, channels, customChannels] = await Promise.all([
        readLifecycleSnapshot(), readPartnerLlmAccountEvents(), providerChannelTree(), listOrgCustomChannels(),
      ]);
      return {
        generation,
        metadataEpoch: epoch,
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
      metadataEpoch: epoch,
      nextLifecycleRows,
      nextEvents,
      nextLlmProviderChannelTree: metadata.channels,
      nextPrivateSpaces: metadata.spaces,
      nextLifecycleError: null
    };
  }

  function applyRemotePartnerState(remoteState: RemotePartnerState) {
    if (remoteState.metadataEpoch !== metadataEpoch.current) return;
    setPartnerLlmAccountEvents(remoteState.nextEvents.slice(0, MAX_PARTNER_LLM_ACCOUNT_EVENTS));
    setLlmProviderChannels(remoteState.nextLlmProviderChannelTree);
    setPrivateSpaces(remoteState.nextPrivateSpaces);
    if (remoteState.generation !== lifecycleGeneration.current) return;
    if (remoteState.nextLifecycleRows) {
      applyLifecycleRows(remoteState.nextLifecycleRows);
    } else {
      lifecycleProjection.current = emptyAccountLifecycleProjection();
      setLifecycleRows([]);
    }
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
    if (!nextStatus.authenticated) {
      clearPartnerSnapshot();
      setUpdateRequired(false);
      setPartnerSession(null);
      setSessionCheckState(SESSION_CHECK_STATE.MISSING);
      setSessionCheckError(null);
      setInitialLoading(false);
      clearAuthenticatedPartnerState();
      return;
    }
    const cachedSession = partnerSessionRef.current?.userId === nextStatus.userId ? partnerSessionRef.current : null;
    writePartnerSnapshot(nextStatus, cachedSession);
    if (options.loadRemoteState === false) {
      return;
    }
    if (
      instanceAccess === PARTNER_INSTANCE_ACCESS.DISABLED
      || instanceAccess === PARTNER_INSTANCE_ACCESS.RECHECKING
      || instanceAccess === PARTNER_INSTANCE_ACCESS.UNAUTHORIZED
    ) {
      clearAuthenticatedPartnerState();
      return;
    }
    if (!cachedSession) {
      await validatePartnerSession(nextStatus);
      return;
    }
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
        applyRemotePartnerState(await readRemotePartnerState(cachedSession));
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
  }

  function expirePartnerSession(displayMessage: string) {
    clearPartnerSnapshot();
    beginSessionCheck(SESSION_CHECK_STATE.INVALID);
    setSessionCheckError(displayMessage);
    setInitialLoading(false);
    onNoticeRef.current({ tone: "destructive", text: displayMessage });
    void logoutPartnerSession().catch(() => {});
  }

  function beginSessionCheck(state: SessionCheckState = SESSION_CHECK_STATE.LOADING) {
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
    const hasAuthenticatedShell = Boolean(statusRef.current?.authenticated);
    if (!hasAuthenticatedShell) {
      setSessionCheckState(SESSION_CHECK_STATE.LOADING);
      setSessionCheckError(null);
    }
    setInitialLoading(true);
    try {
      const nextStatus = await getPartnerWebStatus();
      setStatus(nextStatus);
      if (!nextStatus.authenticated) {
        clearPartnerSnapshot();
        setUpdateRequired(false);
        setPartnerSession(null);
        setSessionCheckState(SESSION_CHECK_STATE.MISSING);
        setSessionCheckError(null);
        setInitialLoading(false);
        clearAuthenticatedPartnerState();
        return;
      }
      const sameUserSession = partnerSessionRef.current?.userId === nextStatus.userId
        ? partnerSessionRef.current
        : null;
      if (!sameUserSession && partnerSessionRef.current) {
        setPartnerSession(null);
        clearAuthenticatedPartnerState();
      }
      writePartnerSnapshot(nextStatus, sameUserSession);
      setSessionCheckState(SESSION_CHECK_STATE.VALID);
      setSessionCheckError(null);
      await validatePartnerSession(nextStatus);
    } catch (error) {
      setInitialLoading(false);
      if (!statusRef.current) {
        setSessionCheckState(SESSION_CHECK_STATE.NETWORK_ERROR);
        setSessionCheckError(displayApiErrorMessage(error));
        onErrorRef.current(error);
      } else {
        setLifecycleError(displayApiErrorMessage(error));
        onErrorRef.current(error);
      }
    }
  }

  async function validatePartnerSession(knownStatus = statusRef.current) {
    const epoch = ++sessionCheckEpoch.current;
    accountStreamClosed.current = false;
    streamCloseCheck.current = null;
    setSessionCheckError(null);
    if (knownStatus?.authenticated) {
      setSessionCheckState(SESSION_CHECK_STATE.VALID);
    }
    try {
      const versionPromise = checkClientRoutingPolicy()
        .then((required) => ({ ok: true as const, required }))
        .catch((error) => ({ ok: false as const, error }));
      const proxiesPromise = partnerProxies()
        .then((list) => ({ ok: true as const, list }))
        .catch((error) => ({ ok: false as const, error }));

      const session = await checkPartnerSession();
      if (epoch !== sessionCheckEpoch.current) return false;
      if (!session.valid) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_API_KEY_INVALID);
      }
      setPartnerSession(session);
      if (knownStatus?.authenticated) {
        writePartnerSnapshot(knownStatus, session);
      }

      const remotePromise = readRemotePartnerState(session)
        .then((state) => ({ ok: true as const, state }))
        .catch((error) => ({ ok: false as const, error }));

      const [versionResult, proxiesResult, remoteResult] = await Promise.all([
        versionPromise,
        proxiesPromise,
        remotePromise,
      ]);
      if (epoch !== sessionCheckEpoch.current) return false;

      if (!versionResult.ok) {
        const displayMessage = displayApiErrorMessage(versionResult.error);
        setLifecycleError(displayMessage);
        onNoticeRef.current({ tone: "destructive", text: displayMessage });
      } else if (versionResult.required) {
        setUpdateRequired(true);
        clearAuthenticatedPartnerState();
        setSessionCheckState(SESSION_CHECK_STATE.VALID);
        setInitialLoading(false);
        return true;
      } else {
        setUpdateRequired(false);
      }

      if (proxiesResult.ok) {
        setProxies(proxiesResult.list);
      }

      if (!remoteResult.ok) {
        if (isSessionAuthFailure(remoteResult.error)) {
          expirePartnerSession(displayApiErrorMessage(remoteResult.error));
          return false;
        }
        const displayMessage = displayApiErrorMessage(remoteResult.error);
        setLifecycleError(displayMessage);
        setSessionCheckState(SESSION_CHECK_STATE.VALID);
        setInitialLoading(false);
        return false;
      }

      applyRemotePartnerState(remoteResult.state);
      setSessionCheckState(SESSION_CHECK_STATE.VALID);
      setInitialLoading(false);
      if (versionResult.ok) {
        onNoticeRef.current(null);
      }
      return true;
    } catch (error) {
      if (epoch !== sessionCheckEpoch.current) return false;
      const displayMessage = displayApiErrorMessage(error);
      setInitialLoading(false);
      if (isSessionAuthFailure(error)) {
        expirePartnerSession(displayMessage);
        return false;
      }
      setSessionCheckError(displayMessage);
      setLifecycleError(displayMessage);
      onNoticeRef.current({ tone: "destructive", text: displayMessage });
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
          throw browserError(PartnerWebErrorCode.PARTNER_WEB_API_KEY_INVALID);
        }
        const required = await checkClientRoutingPolicy();
        if (epoch !== metadataEpoch.current) return;
        if (required) {
          setUpdateRequired(true);
          clearAuthenticatedPartnerState();
          return;
        }
        const error = browserError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED);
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
      if (access === PARTNER_INSTANCE_ACCESS.UNAUTHORIZED) {
        expirePartnerSession(displayApiErrorMessage(browserError(PartnerWebErrorCode.PARTNER_WEB_API_KEY_INVALID)));
        return;
      }
      if (access === PARTNER_INSTANCE_ACCESS.DISABLED || access === PARTNER_INSTANCE_ACCESS.RECHECKING) {
        clearAuthenticatedPartnerState();
      }
    };
    source.onerror = () => {
      if (closed) return;
      if (source.readyState === EventSource.CLOSED) {
        console.error("Instance access event stream closed permanently");
        setInstanceAccess(null);
        const error = browserError(PartnerWebErrorCode.PARTNER_WEB_API_REQUEST_FAILED);
        setLifecycleError(displayApiErrorMessage(error));
        onErrorRef.current(error);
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
    if (!status?.authenticated) {
      return;
    }
    const recoveredFromRestricted =
      (
        previousAccess === PARTNER_INSTANCE_ACCESS.DISABLED
        || previousAccess === PARTNER_INSTANCE_ACCESS.RECHECKING
        || previousAccess === PARTNER_INSTANCE_ACCESS.UNAVAILABLE
      )
      && instanceAccess === PARTNER_INSTANCE_ACCESS.AVAILABLE;
    if (recoveredFromRestricted) {
      void validatePartnerSession(status);
    }
  }, [instanceAccess, status?.authenticated]);

  useEffect(() => {
    if (sessionCheckState !== SESSION_CHECK_STATE.VALID || updateRequired || !status?.authenticated || !partnerSession?.userId || partnerSession.isOrgPartnerKey) {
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
    source.addEventListener(PARTNER_SSE_EVENT.PARTNER_LLM_ACCOUNT_CHANGED, refreshFromEvent);
    return () => {
      closed = true;
      source.removeEventListener("open", refreshOnOpen);
      source.removeEventListener("error", handleError);
      source.removeEventListener(PARTNER_SSE_EVENT.PARTNER_LLM_ACCOUNT_CHANGED, refreshFromEvent);
      source.close();
      clearProbeProgress();
      setProbeConnected(false);
    };
  }, [partnerSession?.userId, partnerSession?.isOrgPartnerKey, sessionCheckState, status?.authenticated, streamReconnectKey, updateRequired]);

  useEffect(() => {
    if (sessionCheckState !== SESSION_CHECK_STATE.VALID || updateRequired || !status?.authenticated || !partnerSession?.userId) {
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
    source.addEventListener(PARTNER_SSE_EVENT.ACCOUNT_COMMAND_CHANGED, refreshLocalOperations);
    source.addEventListener(PARTNER_SSE_EVENT.ACCOUNT_SYNC_REQUIRED, refreshOnOpen);
    return () => {
      closed = true;
      source.removeEventListener("open", refreshOnOpen);
      source.removeEventListener("error", handleError);
      source.removeEventListener(PARTNER_SSE_EVENT.ACCOUNT_COMMAND_CHANGED, refreshLocalOperations);
      source.removeEventListener(PARTNER_SSE_EVENT.ACCOUNT_SYNC_REQUIRED, refreshOnOpen);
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
    initialLoading,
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
