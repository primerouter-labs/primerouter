import { isTauri } from "@tauri-apps/api/core";
import i18n from "../../i18n";

export function gatewayUrl(bindAddr: string | undefined): string {
  if (!isTauri()) return window.location.origin;
  return `http://${bindAddr || "127.0.0.1:18000"}`;
}

export type GatewayEndpoint = {
  label: string;
  method?: string;
  url: string;
};

export type GatewayEndpointGroup = {
  title: string;
  endpoints: GatewayEndpoint[];
};

export function gatewayRootUrls(bindAddr: string | undefined): GatewayEndpoint[] {
  if (!isTauri()) return [{ label: i18n.t("app:webAgent.endpoint"), url: window.location.origin }];
  const { host, port } = parseBindAddr(bindAddr);
  return concreteHosts(host).map((nextHost) => ({
    label: hostLabel(nextHost),
    url: `http://${formatUrlHost(nextHost)}:${port}`
  }));
}

export function gatewayProtocolGroups(bindAddr: string | undefined): GatewayEndpointGroup[] {
  const root = gatewayRootUrls(bindAddr)[0]?.url ?? gatewayUrl(bindAddr);
  return [
    {
      title: i18n.t("app:gateway.generation"),
      endpoints: [
        { label: "Responses", method: "POST", url: `${root}/v1/responses` },
        { label: "Chat Completions", method: "POST", url: `${root}/v1/chat/completions` },
        { label: "Messages", method: "POST", url: `${root}/v1/messages` }
      ]
    },
    {
      title: i18n.t("app:gateway.auxiliary"),
      endpoints: [
        { label: "Responses Input Tokens", method: "POST", url: `${root}/v1/responses/input_tokens` },
        { label: "Messages Count Tokens", method: "POST", url: `${root}/v1/messages/count_tokens` }
      ]
    },
    {
      title: i18n.t("app:gateway.models"),
      endpoints: [
        { label: "Models", method: "GET", url: `${root}/v1/models` },
        { label: "Model Detail", method: "GET", url: `${root}/v1/models/{model}` }
      ]
    },
    {
      title: i18n.t("app:gateway.multimodalRealtime"),
      endpoints: [
        { label: "Images Generations", method: "POST", url: `${root}/v1/images/generations` },
        { label: "Images Edits", method: "POST", url: `${root}/v1/images/edits` }
      ]
    }
  ];
}

function parseBindAddr(bindAddr: string | undefined): { host: string; port: string } {
  const value = (bindAddr || "127.0.0.1:18000").trim();
  if (value.startsWith("[")) {
    const end = value.indexOf("]");
    if (end > 0) {
      const port = value.slice(end + 1).replace(/^:/, "") || "18000";
      return { host: value.slice(1, end), port };
    }
  }

  const colonCount = value.split(":").length - 1;
  if (colonCount === 1) {
    const [host, port] = value.split(":");
    return { host: host || "127.0.0.1", port: port || "18000" };
  }

  if (colonCount > 1) {
    return { host: value, port: "18000" };
  }

  return { host: value || "127.0.0.1", port: "18000" };
}

function concreteHosts(host: string): string[] {
  const normalized = host.trim().toLowerCase();
  if (normalized === "0.0.0.0" || normalized === "::" || normalized === "[::]") {
    return unique(["127.0.0.1", "localhost", "::1"]);
  }
  if (normalized === "127.0.0.1") {
    return unique(["127.0.0.1", "localhost"]);
  }
  if (normalized === "::1" || normalized === "[::1]") {
    return unique(["::1", "localhost"]);
  }
  if (normalized === "localhost") {
    return unique(["localhost", "127.0.0.1", "::1"]);
  }
  return unique([host]);
}

function formatUrlHost(host: string): string {
  const value = host.replace(/^\[/, "").replace(/\]$/, "");
  return value.includes(":") ? `[${value}]` : value;
}

function hostLabel(host: string): string {
  const normalized = host.trim().toLowerCase();
  if (normalized === "localhost") {
    return i18n.t("app:gateway.hostname");
  }
  if (normalized === "127.0.0.1" || normalized === "::1") {
    return i18n.t("app:gateway.loopback");
  }
  return i18n.t("app:gateway.bindAddress");
}

function unique(values: string[]): string[] {
  return Array.from(new Set(values.filter(Boolean)));
}
