import { Building2, CheckCircle2, History, KeyRound, Layers3, Monitor, ShieldAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import type { ClientEnterpriseCatalogSummary, ClientEnterpriseMemberBudget, TeeTrustStatus } from "../../shared/api/types";
import type { CcSwitchApp } from "../../shared/lib/cc-switch";
import { isOrgLocallyConfirmed } from "../../shared/lib/outbound-domains";
import { WorkspaceConnection } from "./WorkspaceConnection";
import { WorkspaceModels } from "./WorkspaceModels";

type Props = {
  enterprise: ClientEnterpriseCatalogSummary;
  keyName?: string | null;
  keyPreview: string;
  bindAddr: string;
  busy: boolean;
  trustStatus?: TeeTrustStatus | null;
  onOpenOrgConfirm?: () => void;
  onImportCcSwitch: (app: CcSwitchApp) => void;
  onOpenNativeAgents?: () => void;
  onOpenUsage: () => void;
};

export function EnterpriseWorkspacePanel({
  enterprise, keyName, keyPreview, bindAddr, busy, trustStatus, onOpenOrgConfirm, onImportCcSwitch, onOpenNativeAgents, onOpenUsage
}: Props) {
  const { t } = useTranslation("app");
  const orgId = enterprise.orgId?.trim() || "";
  const orgConfirmed = Boolean(
    orgId &&
      trustStatus &&
      isOrgLocallyConfirmed(orgId, trustStatus.upstreamDomainPolicy)
  );
  const showOrgConfirmPrompt = Boolean(enterprise.managedByOrg && orgId && trustStatus && !orgConfirmed && onOpenOrgConfirm);

  return (
    <div className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain">
      <div className="@container mx-auto w-full max-w-[1480px] px-3 pb-6 sm:px-5">
        <header className="flex flex-wrap items-start justify-between gap-3 border-b py-4">
          <div className="flex min-w-0 items-start gap-3">
            <span className="grid size-10 shrink-0 place-items-center rounded-md bg-primary/10 text-primary">
              <KeyRound className="size-5" />
            </span>
            <div className="min-w-0">
              <h2 className="text-base font-semibold">{t("enterprise.detailsTitle")}</h2>
              <div className="mt-2 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                {keyName && <span className="font-medium text-foreground [overflow-wrap:anywhere]">{keyName}</span>}
                <code>{keyPreview}</code>
                {enterprise.orgName && <span className="inline-flex min-w-0 items-center gap-1 [overflow-wrap:anywhere]">
                  <Building2 className="size-3.5 shrink-0" />{enterprise.orgName}
                </span>}
                <span className="inline-flex min-w-0 items-center gap-1.5 rounded-md border px-2 py-1 [overflow-wrap:anywhere]">
                  <Layers3 className="size-3.5 shrink-0" />{enterprise.workspaceName}
                </span>
              </div>
            </div>
          </div>
          <div className="flex max-w-full flex-wrap items-center gap-2">
            <Button size="sm" variant="outline" className="h-8 gap-1.5 text-xs" onClick={onOpenUsage}>
              <History />{t("nav.requests")}
            </Button>
            {onOpenNativeAgents && <Button size="sm" variant="outline" className="h-8 gap-1.5 text-xs" onClick={onOpenNativeAgents} disabled={busy}>
              <Monitor />{t("localKeys.nativeAgent")}
            </Button>}
            <WorkspaceConnection enterprise={enterprise} bindAddr={bindAddr} busy={busy}
              onImport={onOpenNativeAgents ? onImportCcSwitch : undefined} />
          </div>
        </header>
        {showOrgConfirmPrompt ? (
          <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs">
            <div className="flex min-w-0 items-start gap-2.5">
              <ShieldAlert className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />
              <div className="min-w-0 space-y-0.5">
                <div className="font-semibold text-amber-800 dark:text-amber-300">
                  {t("enterprise.outboundTrustPendingTitle")}
                </div>
                <p className="leading-5 text-muted-foreground">
                  {t("enterprise.outboundTrustPendingDescription", {
                    org: enterprise.orgName ? `${enterprise.orgName} (${orgId})` : orgId
                  })}
                </p>
              </div>
            </div>
            <Button size="sm" disabled={busy} onClick={onOpenOrgConfirm}>
              <CheckCircle2 className="size-3.5" />
              {t("enterprise.confirmOrgAction")}
            </Button>
          </div>
        ) : null}
        <div className="grid min-w-0 items-start gap-3 pt-4 @min-[44rem]:grid-cols-[15rem_minmax(0,1fr)] @min-[64rem]:grid-cols-[17rem_minmax(0,1fr)]">
          <UsageLimits enterprise={enterprise} orgConfirmed={orgConfirmed} hasTrustStatus={Boolean(trustStatus && orgId)} />
          <WorkspaceModels enterprise={enterprise} />
        </div>
      </div>
    </div>
  );
}

function UsageLimits({
  enterprise,
  orgConfirmed,
  hasTrustStatus
}: {
  enterprise: ClientEnterpriseCatalogSummary;
  orgConfirmed: boolean;
  hasTrustStatus: boolean;
}) {
  const { t, i18n } = useTranslation("app");
  const { workspaceName, apiKeyExpiresAtMs, memberBudget } = enterprise;
  return (
    <aside className="min-w-0 overflow-hidden rounded-xl border bg-card/50">
      <div className="border-b p-3 sm:p-4">
        <h3 className="text-sm font-semibold">{t("enterprise.limitsTitle")}</h3>
      </div>
      <div className="space-y-3 p-3 text-xs sm:space-y-4 sm:p-4">
        <dl className="grid grid-cols-2 gap-3 @min-[44rem]:grid-cols-1">
          <div className="min-w-0">
            <dt className="text-muted-foreground">{t("enterprise.workspace")}</dt>
            <dd className="mt-1 font-medium [overflow-wrap:anywhere]">{workspaceName}</dd>
          </div>
          <div>
            <dt className="text-muted-foreground">{t("enterprise.expires")}</dt>
            <dd className="mt-1 tabular-nums">
              {apiKeyExpiresAtMs == null ? t("enterprise.neverExpires")
                : new Date(apiKeyExpiresAtMs).toLocaleString(i18n.resolvedLanguage, { hour12: false })}
            </dd>
          </div>
          {hasTrustStatus ? (
            <div className="min-w-0">
              <dt className="text-muted-foreground">{t("enterprise.outboundTrustLabel")}</dt>
              <dd className="mt-1">
                {orgConfirmed ? (
                  <Badge variant="outline" className="border-emerald-500/30 bg-emerald-500/10 text-[11px] text-emerald-700 dark:text-emerald-400">
                    {t("enterprise.outboundTrustConfirmed")}
                  </Badge>
                ) : (
                  <Badge variant="outline" className="border-amber-500/30 bg-amber-500/10 text-[11px] text-amber-800 dark:text-amber-300">
                    {t("enterprise.outboundTrustPendingBadge")}
                  </Badge>
                )}
              </dd>
            </div>
          ) : null}
        </dl>
        {memberBudget && <MemberLimits budget={memberBudget} />}
      </div>
    </aside>
  );
}

function MemberLimits({ budget }: { budget: ClientEnterpriseMemberBudget }) {
  const { t, i18n } = useTranslation("app");
  const usd = new Intl.NumberFormat(i18n.resolvedLanguage, { style: "currency", currency: "USD", maximumFractionDigits: 4 });
  const number = new Intl.NumberFormat(i18n.resolvedLanguage);
  const { memberRemainingUsd, memberRemainingRequests, memberBudgetPeriod } = budget;
  const limited = memberRemainingUsd != null || memberRemainingRequests != null;
  return (
    <section className="space-y-3 border-t pt-3">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h4 className="font-medium">{t("enterprise.personalQuota")}</h4>
        <span className="text-muted-foreground">
          {limited ? t("enterprise.periods." + memberBudgetPeriod) : t("enterprise.unlimited")}
        </span>
      </div>
      {limited && <dl className="space-y-2">
        {memberRemainingUsd != null && (
          <div className="flex flex-wrap justify-between gap-1">
            <dt className="text-muted-foreground">{t("enterprise.memberRemainingShort")}</dt>
            <dd className="font-medium tabular-nums">{usd.format(Number(memberRemainingUsd))}</dd>
          </div>
        )}
        {memberRemainingRequests != null && (
          <div className="flex flex-wrap justify-between gap-1">
            <dt className="text-muted-foreground">{t("enterprise.remainingRequests")}</dt>
            <dd className="font-medium tabular-nums">{number.format(memberRemainingRequests)}</dd>
          </div>
        )}
      </dl>}
    </section>
  );
}
