export function formatUpstreamBody(value: string, status?: number | null) {
  try {
    const parsed: unknown = JSON.parse(value);
    const response = status != null && isJsonObject(parsed) && !("status" in parsed)
      ? { ...parsed, status }
      : parsed;
    return JSON.stringify(response, null, 2);
  } catch {
    return value;
  }
}

function isJsonObject(value: unknown): value is Record<string, unknown> {
  return value != null && typeof value === "object" && !Array.isArray(value);
}
