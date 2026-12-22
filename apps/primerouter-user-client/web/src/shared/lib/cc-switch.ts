import { gatewayRootUrls } from "./format";
import i18n from "../../i18n";

export const CC_SWITCH_IMPORT_TARGETS = [
  { app: "claude", label: "Claude Code" },
  { app: "codex", label: "Codex" }
] as const;
export type CcSwitchApp = typeof CC_SWITCH_IMPORT_TARGETS[number]["app"];

export function buildCcSwitchProviderImportUrl(
  connection: { label: string; credential: string },
  bindAddr: string,
  app: CcSwitchApp,
  overrideGatewayRoot?: string | null
): string {
  const params = new URLSearchParams({
    resource: "provider",
    app,
    name: `PrimeRouter · ${connection.label}`,
    endpoint: agentEndpoint(bindAddr, app, overrideGatewayRoot),
    apiKey: connection.credential,
    icon: app === "claude" ? "claude" : "openai",
    notes: i18n.t("app:localKeys.ccSwitchNotes", { label: connection.label })
  });
  return `ccswitch://v1/import?${params.toString()}`;
}

export function agentEndpoint(bindAddr: string, app: CcSwitchApp, overrideGatewayRoot?: string | null): string {
  const customRoot = overrideGatewayRoot?.trim().replace(/\/+$/, "");
  const root = customRoot || gatewayRootUrls(bindAddr)[0].url;
  if (app === "codex") {
    return root.endsWith("/v1") ? root : `${root}/v1`;
  }
  return root.endsWith("/v1") ? root.slice(0, -3) : root;
}
