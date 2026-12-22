import { Activity, AlertTriangle, Database, Server } from "lucide-react";
import { formatInteger } from "../../domain/account-lifecycle";
import { type AccountCounts } from "../../domain/account-workbench";
import {
  partnerLlmAccountEventDetail,
  partnerLlmAccountEventLabel
} from "../../domain/partner-llm-account-events";
import type { PartnerLlmAccountEventView } from "../../api";
import type { Translate } from "../../domain/llm-provider";
import { AccountOverviewTile } from "./account-overview-tile";

type AccountInventoryOverviewProps = {
  counts: AccountCounts;
  events: PartnerLlmAccountEventView[];
  t: Translate;
  formatFailureReason: (message: string) => string;
};

export function AccountInventoryOverview({
  counts,
  events,
  t,
  formatFailureReason
}: AccountInventoryOverviewProps) {
  const latestEvent = events[0] ?? null;

  return (
    <div className="grid gap-2 md:grid-cols-2">
      <AccountOverviewTile
        icon={<Database className="size-4" />}
        label={t("accounts:inventory")}
        value={formatInteger(counts.total)}
        detail={t("accounts:inventoryDetail", { local: counts.local, remote: counts.remote })}
      />
      <AccountOverviewTile
        icon={<Server className="size-4" />}
        label={t("accounts:availableNow")}
        value={formatInteger(counts.active)}
        detail={t("accounts:inventoryDetail", { local: counts.local, remote: counts.remote })}
        tone={counts.active ? "success" : "neutral"}
      />
      <AccountOverviewTile
        icon={<AlertTriangle className="size-4" />}
        label={t("accounts:needsAttention")}
        value={formatInteger(counts.attention)}
        detail={t("accounts:needsAttentionDetail", { degraded: counts.degraded, localOnly: counts.localOnly })}
        tone={counts.attention ? "warning" : "success"}
      />
      <AccountOverviewTile
        icon={<Activity className="size-4" />}
        label={t("accounts:liveEvents")}
        value={formatInteger(events.length)}
        detail={latestEvent
          ? partnerLlmAccountEventDetail(latestEvent, t, formatFailureReason) ||
            partnerLlmAccountEventLabel(latestEvent, t)
          : t("accounts:activityEmptyCompact")}
        tone={events.length ? "success" : "neutral"}
      />
    </div>
  );
}
