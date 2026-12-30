import type { PartnerInstanceAccess, PartnerWebStatus } from "../../api";
import { PARTNER_INSTANCE_ACCESS } from "../../constants/domain";
import type { Translate } from "../../domain/llm-provider";
import type { AppView } from "./app-route";

export function statusTone(status: PartnerWebStatus | null, instanceAccess?: PartnerInstanceAccess | null) {
  if (!status) {
    return "neutral" as const;
  }
  if (!status.authenticated || instanceAccess === PARTNER_INSTANCE_ACCESS.UNAVAILABLE) {
    return "warning" as const;
  }
  return "success" as const;
}

export function statusText(status: PartnerWebStatus | null, t: Translate, instanceAccess?: PartnerInstanceAccess | null) {
  if (!status) {
    return t("common:loading");
  }
  if (!status.authenticated) {
    return t("status:apiKeyRequired");
  }
  if (instanceAccess === PARTNER_INSTANCE_ACCESS.UNAVAILABLE) {
    return t("status:controlReconnecting");
  }
  return t("status:ready");
}

export function viewTitle(view: AppView, t: Translate) {
  if (view === "clash-nodes") return t("proxies:mihomo.title");
  if (view === "errors") return t("views:errorsTitle");
  if (view === "proxies") return t("views:proxiesTitle");
  if (view === "trust") return t("views:trustTitle");
  switch (view) {
    case "accounts":
      return t("views:accountsTitle");
  }
}

export function viewSubtitle(view: AppView, t: Translate) {
  if (view === "clash-nodes") return t("proxies:mihomo.description");
  if (view === "errors") return t("views:errorsSubtitle");
  if (view === "proxies") return t("views:proxiesSubtitle");
  if (view === "trust") return t("views:trustSubtitle");
  switch (view) {
    case "accounts":
      return t("views:accountsSubtitle");
  }
}
