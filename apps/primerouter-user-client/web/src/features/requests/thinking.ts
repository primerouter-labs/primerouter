export function thinkingLabel(value: { mode?: string | null } | null | undefined, t: (key: string) => string) {
  if (value == null) return t("thinkingUnrecorded");
  const mode = value.mode;
  const label = mode === "enabled" ? t("thinkingEnabled") : mode === "disabled" ? t("thinkingDisabled") : mode === "adaptive" ? t("thinkingAdaptive") : mode || t("thinkingDefault");
  return label;
}

export function thinkingSummary(value: { mode?: string | null } | null | undefined, t: (key: string) => string) {
  switch (value?.mode) {
    case "enabled": return t("thinkingEnabledSummary");
    case "disabled": return t("thinkingDisabledSummary");
    case "adaptive": return t("thinkingAdaptiveSummary");
    default: return null;
  }
}
