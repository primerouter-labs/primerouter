import { browserFailure } from './browser-status';
import { requestJson } from "./http";
import type {
  ClientConnectionStatus,
  ClientPolicySyncStatus,
  ClientLocalKeyRouteOptions,
  ClientSession,
  ClientRequestRecord,
  ClientUpdateSnapshot,
  StoredClientUser,
  TeeTrustPolicyUpdate,
  TeeTrustStatus,
  TrustReleaseHistoryPage,
  TrustReleaseHistoryQuery
} from "./types";

export async function getConnectionStatus(): Promise<ClientConnectionStatus> {
  return requestJson<ClientConnectionStatus>("/_primerouter/client/connection");
}

export async function getClientBuild(): Promise<ClientUpdateSnapshot["build"]> {
  return requestJson<ClientUpdateSnapshot["build"]>("/_primerouter/client/build");
}

export async function getClientUpdate(): Promise<ClientUpdateSnapshot> {
  return requestJson<ClientUpdateSnapshot>("/_primerouter/client/update");
}

export async function checkClientUpdate(): Promise<ClientUpdateSnapshot> {
  return requestJson<ClientUpdateSnapshot>("/_primerouter/client/update/check", { method: "POST" });
}

export async function installClientUpdate(): Promise<ClientUpdateSnapshot> {
  return requestJson<ClientUpdateSnapshot>("/_primerouter/client/update/install", { method: "POST" });
}

export async function saveClientUpdatePreferences(autoUpdateEnabled: boolean): Promise<ClientUpdateSnapshot> {
  return requestJson<ClientUpdateSnapshot>("/_primerouter/client/update/preferences", {
    method: "POST",
    body: JSON.stringify({ autoUpdateEnabled })
  });
}

export async function currentClientSession(): Promise<ClientSession> {
  return requestJson<ClientSession>("/_primerouter/client/session");
}

export async function loginClientSession(clientApiKey: string): Promise<ClientSession> {
  return requestJson<ClientSession>("/_primerouter/client/session", {
    method: "POST",
    body: JSON.stringify({ clientApiKey })
  });
}

export async function logoutClientSession(): Promise<void> {
  await requestJson<{ loggedOut: boolean }>("/_primerouter/client/session", {
    method: "DELETE"
  });
}

export async function clearLocalClientData(): Promise<void> {
  await requestJson<{ cleared: boolean }>("/_primerouter/client/local-data", {
    method: "DELETE"
  });
}

function keySessionHeaders(): Record<string, string> {
  const capability = (window as Window & { __PRIMEROUTER_DESKTOP_CAPABILITY__?: string }).__PRIMEROUTER_DESKTOP_CAPABILITY__;
  return capability ? { "x-primerouter-desktop": capability } : {};
}

export function addClientKey(clientApiKey: string): Promise<ClientSession> {
  return requestJson("/_primerouter/client/session/add", {
    method: "POST", headers: keySessionHeaders(), body: JSON.stringify({ clientApiKey }),
  });
}

export function forgetClientKey({ userId, apiKeyId }: StoredClientUser): Promise<{ removed: true }> {
  return requestJson("/_primerouter/client/session/saved", {
    method: "DELETE", headers: keySessionHeaders(), body: JSON.stringify({ userId, apiKeyId }),
  });
}

export async function storedClientUsers(): Promise<StoredClientUser[]> {
  return requestJson<StoredClientUser[]>("/_primerouter/client/session/users", { headers: keySessionHeaders() });
}

export async function switchClientSession(userId: string, apiKeyId: string): Promise<ClientSession> {
  return requestJson<ClientSession>("/_primerouter/client/session/switch", {
    headers: keySessionHeaders(),
    method: "POST",
    body: JSON.stringify({ userId, apiKeyId })
  });
}

export function getAgentGatewayCredential(): Promise<{ credential: string; apiKeyId: string }> {
  return requestJson("/_primerouter/client/agent-credential", { method: "POST" });
}

export function getSpeedModes(): Promise<import("./types").ModelSpeedModes> {
  return requestJson("/_primerouter/client/speed-modes");
}

export function saveSpeedModes(modes: import("./types").ModelSpeedModes): Promise<import("./types").ModelSpeedModes> {
  return requestJson("/_primerouter/client/speed-modes", {
    method: "PUT",
    body: JSON.stringify(modes)
  });
}

export async function getLocalKeyRouteOptions(): Promise<ClientLocalKeyRouteOptions> {
  const options = await requestJson<ClientLocalKeyRouteOptions>("/_primerouter/client/route-options");
  if (!Array.isArray(options.routes) || !Array.isArray(options.privateSpaces) || !Array.isArray(options.imageSpecs)
      || options.routes.some((route) => !Array.isArray(route.models)
        || (route.sourceType === "PRIVATE_CHANNEL" && !route.privateSpaceId?.trim()))) {
    throw browserFailure("USER_CLIENT_WEB_API_RESPONSE_ENVELOPE_INVALID");
  }
  return options;
}

export async function listRequestRecords(query: import("./types").DiagnosticQuery): Promise<import("./types").DiagnosticPage> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) if (value !== undefined && value !== "") params.set(key, String(value));
  return requestJson("/_primerouter/client/requests?" + params.toString());
}
export function getRequestRecord(id: string): Promise<ClientRequestRecord> { return requestJson("/_primerouter/client/requests/" + encodeURIComponent(id)); }
export function getDiagnosticOptions(): Promise<import("./types").DiagnosticOptions> { return requestJson("/_primerouter/client/requests/options"); }

export async function listUsageRecords(query: import("./types").UsageQuery): Promise<import("./types").UsagePage> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) if (value !== undefined && value !== "") params.set(key, String(value));
  return requestJson("/_primerouter/client/usage?" + params.toString());
}
export function getUsageDetail(id: string, refresh = false): Promise<import("./types").UsageDetail> { return requestJson("/_primerouter/client/usage/" + encodeURIComponent(id) + (refresh ? "?refresh=true" : "")); }
export function requestUsageSync(force = false): Promise<import("./types").UsageSyncStatus> {
  return requestJson("/_primerouter/client/usage/sync?force=" + String(force), {method:"POST"});
}

export async function syncClientPolicy(): Promise<ClientPolicySyncStatus> {
  return requestJson<ClientPolicySyncStatus>("/_primerouter/client/policy-sync", { method: "POST" });
}

export async function getTeeTrustStatus(): Promise<TeeTrustStatus> {
  return requestJson<TeeTrustStatus>("/_primerouter/client/trust");
}

export async function getTrustReleaseHistoryPage(query: TrustReleaseHistoryQuery): Promise<TrustReleaseHistoryPage> {
  const params = new URLSearchParams();
  params.set("kind", query.kind);
  if (query.status) params.set("status", query.status);
  params.set("pageNo", String(query.pageNo));
  params.set("pageSize", String(query.pageSize));
  return requestJson<TrustReleaseHistoryPage>("/_primerouter/client/trust/history?" + params.toString());
}

export async function saveTeeTrustPolicy(update: TeeTrustPolicyUpdate): Promise<TeeTrustStatus> {
  return requestJson<TeeTrustStatus>("/_primerouter/client/trust/policy", {
    method: "PUT",
    body: JSON.stringify(update)
  });
}

export type {
  ClientWorkspaceModel,
  ClientConnectionStatus,
  ClientEnterpriseCatalogSummary,
  ClientEnterpriseMemberBudget,
  ClientLocalKeyModelOption,
  ClientLocalKeyImageSpecOption,
  ClientLocalKeyRouteOption,
  ClientLocalKeyRouteOptions,
  ClientPrivateSpaceIdentity,
  ClientLocalKeyRouteSource,
  ClientSession,
  ClientRequestRecord,
  ClientRequestStatus,
  ClientUpdateSnapshot,
  LocalKeyRouteScope,
  ClientCpaReleaseHistoryItem,
  ClientCpaRuntimeStatus,
  ClientTeeReleaseHistoryItem,
  CpaTrustPolicy,
  PriceSummary,
  TeeTrustMode,
  TeeTrustPolicy,
  TeeTrustPolicyUpdate,
  TeeTrustProfile,
  TeeTrustProfileState,
  TeeTrustRegistryStatus,
  TeeTrustStatus,
  TrustReleaseHistoryItem,
  TrustReleaseHistoryKind,
  TrustReleaseHistoryPage,
  TrustReleaseHistoryQuery,
  TrustReleaseHistoryStatusFilter,
  UpstreamDomainPolicy,
  UsageReceiptUpstream,
  StoredClientUser
} from "./types";
export function getClientContent():Promise<import("./types").ClientContentDocument>{return requestJson("/_primerouter/client/content");}
export function getClientNotices(locale:string):Promise<import("./types").ClientNotice[]>{return requestJson("/_primerouter/client/content/announcements?locale="+encodeURIComponent(locale));}
