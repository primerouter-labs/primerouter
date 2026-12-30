import { gatewayRootUrls } from "./format";
import i18n from "../../i18n";
import { CC_SWITCH_APP, PROVIDER_CODE, type CcSwitchApp } from "../constants/domain";

export type { CcSwitchApp };

export const CC_SWITCH_IMPORT_TARGETS = [
  { app: CC_SWITCH_APP.CLAUDE, label: "Claude Code" },
  { app: CC_SWITCH_APP.CODEX, label: "Codex" }
] as const;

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
    icon: app === CC_SWITCH_APP.CLAUDE ? CC_SWITCH_APP.CLAUDE : PROVIDER_CODE.OPENAI,
    notes: i18n.t("app:localKeys.ccSwitchNotes", { label: connection.label })
  });
  return `ccswitch://v1/import?${params.toString()}`;
}

export function agentEndpoint(bindAddr: string, app: CcSwitchApp, overrideGatewayRoot?: string | null): string {
  const customRoot = overrideGatewayRoot?.trim().replace(/\/+$/, "");
  const root = customRoot || gatewayRootUrls(bindAddr)[0].url;
  if (app === CC_SWITCH_APP.CODEX) {
    return root.endsWith("/v1") ? root : `${root}/v1`;
  }
  return root.endsWith("/v1") ? root.slice(0, -3) : root;
}
