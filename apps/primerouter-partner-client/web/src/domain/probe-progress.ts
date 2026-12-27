import {
  PARTNER_ACCOUNT_EVENT_TYPE,
  type ProbeStage as KnownProbeStage,
  type ProbeStepState,
} from "../constants/domain";

export type ProbeStage = KnownProbeStage | (string & {});
export type ProbeStep = { stage: ProbeStage; state: ProbeStepState | (string & {}); errorCode?: string | null; message?: string | null; upstreamStatusCode?: number | null; upstreamBody?: string | null };
export type ProbeProgress = { requestId: string; sequence: number; attempt: number; completed: boolean; outcome?: string | null; items: ProbeStep[] };
const listeners = new Set<{ accountId: string; requestId: string; receive: (value: ProbeProgress) => void }>();
const latest = new Map<string, { accountId: string; value: ProbeProgress }>();
export function receiveProbeProgress(data: string): boolean {
  try {
    const event = JSON.parse(data);
    if (event?.eventType !== PARTNER_ACCOUNT_EVENT_TYPE.PROBE_PROGRESS) return false;
    const p = event.probeProgress as ProbeProgress | undefined;
    if (!p || typeof p.requestId !== "string" || typeof event.accountId !== "string"
      || !Number.isSafeInteger(p.sequence) || !Array.isArray(p.items)) return true;
    const prior = latest.get(p.requestId);
    if (prior && (prior.accountId !== event.accountId || prior.value.sequence >= p.sequence)) return true;
    latest.set(p.requestId, { accountId: event.accountId, value: p });
    for (const listener of listeners) if (listener.accountId === event.accountId && listener.requestId === p.requestId) listener.receive(p);
    return true;
  } catch { return false; }
}
export function clearProbeProgress() { latest.clear(); }
let connected = false;
const connectionListeners = new Set<(value: boolean) => void>();
export function setProbeConnected(value: boolean) { connected = value; for (const listener of connectionListeners) listener(value); }
export function subscribeProbeConnection(listener: (value: boolean) => void) { connectionListeners.add(listener); listener(connected); return () => { connectionListeners.delete(listener); }; }
export function subscribeProbeProgress(accountId: string, requestId: string, receive: (value: ProbeProgress) => void) {
  const listener = { accountId, requestId, receive };
  listeners.add(listener);
  const prior = latest.get(requestId);
  if (prior?.accountId === accountId) receive(prior.value);
  return () => { listeners.delete(listener); };
}
