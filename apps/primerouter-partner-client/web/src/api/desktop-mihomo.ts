import { isFailureRecord, type FailureRecord } from "../i18n/generated/resolve-error";
import { invoke, isTauri } from "@tauri-apps/api/core";

export type DesktopMihomoConfig = {
  configPath: string;
  controllerUrl: string;
  secretConfigured: boolean;
  version: string;
  nodes: Array<{ id: string; name: string; kind: string; provider: string | null; sourceName: string | null; serverAddress: string | null; probeRevision: string | null }>;
  nodeProbes: DesktopMihomoNodeProbe[];
  nodeDelays?: DesktopMihomoNodeDelay[];
  entries: Array<{ nodeId: string; nodeName: string; port: number; username: string; active: boolean; available: boolean }>;
  engineRunning: boolean;
  operationHistory: import("./operation-history").OperationHistory;
};

export type DesktopMihomoNodeProbe = {
  nodeId: string;
  status: "success" | "timeout" | "failed" | "dnsFailed" | "unavailable" | "unsupported";
  elapsedMillis: number | null;
  connectedIp: string | null;
  checkedAtUnix: number;
  revision: string | null;
};

export type DesktopMihomoNodeDelay = {
  nodeId: string;
  status: DesktopMihomoNodeProbe["status"];
  elapsedMillis: number | null;
  checkedAtUnix: number;
  revision: string | null;
  testUrl: string;
};

export type DesktopMihomoProxy = {
  displayName: string;
  protocol: "socks5h";
  host: "127.0.0.1";
  port: number;
  username: string;
  password: string;
  expiresAtUnix: null;
  expiryWarnDays: 7;
  fallbackMode: "none";
  fallbackProxyId: null;
};

export const desktopMihomoAvailable = () => isTauri();
export const loadDesktopMihomo = (configPath?: string) =>
  invoke<DesktopMihomoConfig>("desktop_mihomo_load", configPath ? { configPath } : {});
export const pickDesktopMihomoConfig = () =>
  invoke<string | null>("desktop_mihomo_pick_config");
export const probeDesktopMihomoNode = (nodeId: string) =>
  invoke<DesktopMihomoNodeProbe>("desktop_mihomo_probe_node", { nodeId });
export const probeDesktopMihomoDelay = (nodeId: string) =>
  invoke<DesktopMihomoNodeDelay>("desktop_mihomo_probe_delay", { nodeId });
export const importDesktopMihomo = (nodes: string[]) =>
  invoke<DesktopMihomoProxy[]>("desktop_mihomo_import", { request: { nodes } });

export const isManagedMihomoProxy = (proxy: { username: string | null }) =>
  proxy.username?.startsWith("primerouter-mihomo-") === true;

export function desktopMihomoFailure(error: unknown): FailureRecord | null {
  return isFailureRecord(error) ? error : null;
}
