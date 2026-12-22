import { parse } from "yaml";
import type { PartnerProxyDataItem, PartnerProxyProtocol } from "../../api";

type ImportNode = {
  name: string;
  type: string;
  issue?: "unsupported" | "invalid" | "duplicate";
  proxy?: PartnerProxyDataItem;
};

export function readClashNodes(text: string): ImportNode[] {
  const config = parse(text, { merge: true, logLevel: "error" });
  if (!Array.isArray(config?.proxies)) throw new Error("Missing proxies");
  const seen = new Set<string>();
  return config.proxies.map((node: Record<string, unknown>) => {
    const type = String(node?.type ?? "").toLowerCase();
    const host = typeof node?.server === "string" ? node.server.trim() : "";
    const port = Number(node?.port);
    const name = String(node?.name ?? host);
    const row = { name, type };
    const protocol = type === "http" && node.tls === true ? "https" : type;
    if (
      !["http", "https", "socks5", "socks5h"].includes(protocol) ||
      (protocol.startsWith("socks") && node.tls) ||
      node["dialer-proxy"] ||
      node["skip-cert-verify"] ||
      node.sni ||
      node.headers
    ) {
      return { ...row, issue: "unsupported" };
    }
    const username = node.username == null ? null : String(node.username);
    const password = node.password == null ? null : String(node.password);
    if (
      !host ||
      /[\s/@]/.test(host) ||
      !Number.isInteger(port) ||
      port < 1 ||
      port > 65535 ||
      !name.trim() ||
      (password && !username)
    )
      return { ...row, issue: "invalid" };
    const identity = JSON.stringify([protocol, host.toLowerCase(), port, username]);
    if (seen.has(identity)) return { ...row, issue: "duplicate" };
    seen.add(identity);
    return {
      ...row,
      proxy: {
        proxyId: crypto.randomUUID(),
        displayName: name,
        protocol: protocol as PartnerProxyProtocol,
        host,
        port,
        username,
        password,
        enabled: true,
        expiresAtUnix: null,
        expiryWarnDays: 7,
        fallbackMode: "none",
        fallbackProxyId: null,
      },
    };
  });
}
