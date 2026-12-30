import { THINKING_MODE } from "../../shared/constants/domain";

export function thinkingLabel(value: { mode?: string | null } | null | undefined, t: (key: string) => string) {
  if (value == null) return t("thinkingUnrecorded");
  const mode = value.mode;
  const label = mode === THINKING_MODE.ENABLED ? t("thinkingEnabled") : mode === THINKING_MODE.DISABLED ? t("thinkingDisabled") : mode === THINKING_MODE.ADAPTIVE ? t("thinkingAdaptive") : mode || t("thinkingDefault");
  return label;
}

export function thinkingSummary(value: { mode?: string | null } | null | undefined, t: (key: string) => string) {
  switch (value?.mode) {
    case THINKING_MODE.ENABLED: return t("thinkingEnabledSummary");
    case THINKING_MODE.DISABLED: return t("thinkingDisabledSummary");
    case THINKING_MODE.ADAPTIVE: return t("thinkingAdaptiveSummary");
    default: return null;
  }
}
