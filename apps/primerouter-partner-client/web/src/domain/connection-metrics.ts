import type { PartnerLlmAccountLifecycleView } from "../api";

export function currentConnectionMetrics(row: PartnerLlmAccountLifecycleView) {
  const remote = row.remote;
  const sample = remote?.connectionMetrics;
  if (!remote || !row.remoteFactsCurrent || !sample) return null;
  if (row.local && row.local.egressSource !== remote.configuredEgressSource) return null;
  const measuredAt = sample.connectMeasuredAtUnixMillis;
  if (measuredAt == null || !Number.isFinite(measuredAt) || measuredAt <= 0) return null;
  return { ...sample, connectMeasuredAtUnixMillis: measuredAt };
}
