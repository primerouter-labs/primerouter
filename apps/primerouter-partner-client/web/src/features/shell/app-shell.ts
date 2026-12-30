import type { PartnerInstanceAccess, PartnerWebStatus } from "../../api";
import { APP_VIEW, PARTNER_INSTANCE_ACCESS, type AppView } from "../../constants/domain";
import type { Translate } from "../../domain/llm-provider";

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
  if (view === APP_VIEW.CLASH_NODES) return t("proxies:mihomo.title");
  if (view === APP_VIEW.ERRORS) return t("views:errorsTitle");
  if (view === APP_VIEW.PROXIES) return t("views:proxiesTitle");
  if (view === APP_VIEW.TRUST) return t("views:trustTitle");
  switch (view) {
    case APP_VIEW.ACCOUNTS:
      return t("views:accountsTitle");
  }
}

export function viewSubtitle(view: AppView, t: Translate) {
  if (view === APP_VIEW.CLASH_NODES) return t("proxies:mihomo.description");
  if (view === APP_VIEW.ERRORS) return t("views:errorsSubtitle");
  if (view === APP_VIEW.PROXIES) return t("views:proxiesSubtitle");
  if (view === APP_VIEW.TRUST) return t("views:trustSubtitle");
  switch (view) {
    case APP_VIEW.ACCOUNTS:
      return t("views:accountsSubtitle");
  }
}
