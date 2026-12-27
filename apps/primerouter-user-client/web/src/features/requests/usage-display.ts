import type { UsageChargeBreakdown, UsageRecord } from "../../shared/api/types";
import { MODERATION_FEE_STATUS, RELAY_REQUEST_STATUS } from "../../shared/constants/domain";

export function usageUpstreamCredits(
  breakdown?: UsageChargeBreakdown | null,
  usageJson?: unknown,
): number | null {
  const fromBreakdown = breakdown?.lineItems.reduce((sum, item) => {
    if (item.type !== "UPSTREAM_CREDITS" && item.unit !== "credit") return sum;
    const value = Number(item.quantity);
    return Number.isFinite(value) && value > 0 ? sum + value : sum;
  }, 0);
  if (fromBreakdown != null && fromBreakdown > 0) {
    return Math.round(fromBreakdown * 1e6) / 1e6;
  }
  const parsedUsage = typeof usageJson === "string"
    ? (() => { try { return JSON.parse(usageJson) as unknown; } catch { return null; } })()
    : usageJson;
  const events = parsedUsage && typeof parsedUsage === "object" && "events" in parsedUsage && Array.isArray((parsedUsage as { events?: unknown }).events)
    ? (parsedUsage as { events: Array<{ type?: unknown; quantity?: unknown }> }).events
    : null;
  if (!events) return null;
  const fromUsage = events.reduce((sum, event) => {
    if (event?.type !== "upstream_credits") return sum;
    const value = Number(event.quantity);
    return Number.isFinite(value) && value > 0 ? sum + value : sum;
  }, 0);
  return fromUsage > 0 ? Math.round(fromUsage * 1e6) / 1e6 : null;
}

export function observedUpstreamEndpoint(record: UsageRecord) {
  return record.upstreamEndpoint?.startsWith("unix://cpa-sidecar/") ? "" : record.upstreamEndpoint;
}

export function observedUpstreamTransport(record: UsageRecord) {
  return record.upstreamTransport?.family === "cpa_sidecar_uds" ? null : record.upstreamTransport;
}

export function upstreamResponseFormatName(contentType: string) {
  if (contentType === "text/event-stream") return "SSE";
  if (contentType === "application/json") return "JSON";
  return contentType;
}

export function isDefaultReasoningEffort(value: string | null | undefined) {
  const effort = value?.trim().toUpperCase();
  return effort === "UNSPECIFIED" || effort === "DEFAULT";
}

export function reasoningEffortLabel(value: string | null | undefined, defaultLabel: string, unknownLabel: string) {
  if (isDefaultReasoningEffort(value)) return defaultLabel;
  const effort = value?.trim().toLowerCase();
  return !effort || effort === "unknown" ? unknownLabel : effort;
}

export const USAGE_STATUSES: readonly string[] = [
  RELAY_REQUEST_STATUS.RECEIVED,
  RELAY_REQUEST_STATUS.CHARGE_PENDING,
  RELAY_REQUEST_STATUS.ATTESTED_WORKER_FORWARDING,
  RELAY_REQUEST_STATUS.WAITING_USAGE_RECEIPT,
  RELAY_REQUEST_STATUS.ROUTE_STALE,
  RELAY_REQUEST_STATUS.COMPLETED,
  RELAY_REQUEST_STATUS.NOT_CHARGED,
  RELAY_REQUEST_STATUS.CHARGE_FAILED,
  RELAY_REQUEST_STATUS.FAILED,
  RELAY_REQUEST_STATUS.CANCELLED,
];
export const LIVE_STATUSES = new Set<string>([
  RELAY_REQUEST_STATUS.RECEIVED,
  RELAY_REQUEST_STATUS.CHARGE_PENDING,
  RELAY_REQUEST_STATUS.ATTESTED_WORKER_FORWARDING,
  RELAY_REQUEST_STATUS.WAITING_USAGE_RECEIPT,
]);
export function usageTone(
  status: string,
): "success" | "destructive" | "secondary" | "outline" {
  if (status === RELAY_REQUEST_STATUS.COMPLETED) return "success";
  if (status === RELAY_REQUEST_STATUS.FAILED || status === RELAY_REQUEST_STATUS.CHARGE_FAILED || status === RELAY_REQUEST_STATUS.ROUTE_STALE) return "destructive";
  if (status === RELAY_REQUEST_STATUS.CANCELLED) return "secondary";
  if (LIVE_STATUSES.has(status)) return "outline";
  return "secondary";
}
export function agentLabel(source: string | null | undefined, unknown: string, version?: string | null) {
  const names: Record<string, string> = {
    CODEX: "Codex CLI",
    CODEX_DESKTOP: "Codex Desktop",
    CODEX_IDE: "Codex IDE",
    CLAUDE_CODE: "Claude Code CLI",
    CLAUDE_DESKTOP: "Claude Desktop",
    CLAUDE_CODE_IDE: "Claude Code IDE",
    CLAUDE_AGENT_SDK: "Claude Agent SDK",
    PI: "Pi",
    WORKBUDDY: "WorkBuddy",
    OPENCODE: "OpenCode",
  };
  const name = names[source ?? ""] ?? (source && source !== "UNKNOWN" ? source : unknown);
  return version && source && source !== "UNKNOWN" ? `${name} ${version}` : name;
}
export function usageNumber(value: number | null | undefined, locale: string) {
  return value == null ? "-" : value.toLocaleString(locale);
}
export function usageDurationMillis(value: number | null | undefined) {
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? `${(value / 1000).toFixed(2)} s`
    : "-";
}
export function formatOutputRate(
  record: Pick<UsageRecord, "inboundEndpoint" | "outputTokens" | "totalDurationMillis" | "imageCount" | "outputImageTokens" | "imageGenerationOutputTokens">,
  locale: string,
) {
  const { outputTokens, totalDurationMillis } = record;
  if (record.inboundEndpoint.startsWith("/v1/images/") ||
      (record.imageCount ?? 0) > 0 || (record.outputImageTokens ?? 0) > 0 ||
      (record.imageGenerationOutputTokens ?? 0) > 0) return "—";
  if (outputTokens == null || !Number.isFinite(outputTokens) || outputTokens <= 0 ||
      totalDurationMillis == null || !Number.isFinite(totalDurationMillis) || totalDurationMillis <= 0) return "—";
  const rate = outputTokens / (totalDurationMillis / 1000);
  return `${rate.toLocaleString(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 })} tok/s`;
}
export function compactUsageId(value: string) {
  return value.length <= 15 ? value : `${value.slice(0, 8)}...${value.slice(-4)}`;
}
export function usageTime(
  value: string | number | null | undefined,
  locale: string,
) {
  if (value == null) return "-";
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? "-"
    : date.toLocaleString(locale, {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      });
}
export function usageMoney(
  value: number | string | null | undefined,
  locale: string,
) {
  if (value == null) return "-";
  const raw = usageDecimal(value);
  if (!/^-?\d+(?:\.\d+)?$/.test(raw)) return raw;
  const [integer, fraction = ""] = raw.split(".");
  const decimals = fraction.replace(/0+$/, "");
  return (
    "$" +
    (raw.startsWith("-") && BigInt(integer) === 0n ? "-" : "") +
    BigInt(integer).toLocaleString(locale) +
    (decimals ? (locale.startsWith("ru") ? "," : ".") + decimals : "")
  );
}
// Shift decimal digits directly so per-token prices never pass through floating point.
export function usageDecimal(value: number | string | null | undefined, places = 0): string {
  if (value == null) return "-";
  const raw = String(value).trim();
  const match = raw.match(/^([+-]?)(\d+)(?:\.(\d*))?(?:e([+-]?\d+))?$/i);
  if (!match) return raw || "-";
  const exponent = Number(match[4] ?? 0) + places;
  if (!Number.isSafeInteger(exponent) || Math.abs(exponent) > 400) return raw;
  const digits = match[2] + (match[3] ?? "");
  const position = match[2].length + exponent;
  const expanded = position <= 0 ? `0.${"0".repeat(-position)}${digits}`
    : position >= digits.length ? digits + "0".repeat(position - digits.length)
    : `${digits.slice(0, position)}.${digits.slice(position)}`;
  const [whole, fraction = ""] = expanded.split(".");
  const normalized = whole.replace(/^0+(?=\d)/, "");
  const decimals = fraction.replace(/0+$/, "");
  const result = normalized + (decimals ? `.${decimals}` : "");
  return match[1] === "-" && result !== "0" ? `-${result}` : result;
}
export function usagePercent(value: number | string | null | undefined) {
  return value == null ? "-" : `${usageDecimal(value, 2)}%`;
}
export function freeUsage(record: UsageRecord) {
  return record.transactionStatus === "SUCCEEDED" &&
    usageDecimal(record.totalChargedAmount ?? record.amount) === "0" &&
    (!record.moderation || record.moderation.feeStatus === MODERATION_FEE_STATUS.NOT_CHARGED || record.moderation.feeStatus === MODERATION_FEE_STATUS.WAIVED);
}
export function cacheRate(record: Pick<UsageRecord, "inputTextTokens" | "inputImageTokens" | "cacheReadTokens" | "cacheCreationTokens" | "cacheCreation5mTokens" | "cacheCreation1hTokens">) {
  const visible =
    record.inputTextTokens != null || record.inputImageTokens != null
      ? (record.inputTextTokens ?? 0) + (record.inputImageTokens ?? 0)
      : null;
  const read = record.cacheReadTokens;
  if (visible == null || read == null) return "-";
  const created = Math.max(
    record.cacheCreationTokens ?? 0,
    (record.cacheCreation5mTokens ?? 0) + (record.cacheCreation1hTokens ?? 0),
  );
  const total = visible + read + created;
  return total > 0
    ? `${((100 * read) / total).toFixed(1).replace(/\.0$/, "")}%`
    : "-";
}
export function prettyValue(value: unknown): string {
  if (value == null || value === "") return "-";
  if (typeof value === "string") {
    try {
      return JSON.stringify(JSON.parse(value), null, 2);
    } catch {
      return value;
    }
  }
  return JSON.stringify(value, null, 2);
}
