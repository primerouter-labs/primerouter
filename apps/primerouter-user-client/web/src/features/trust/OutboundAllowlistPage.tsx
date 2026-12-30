import { useMemo, useState } from "react";
import {
  Building2,
  CheckCircle2,
  Globe,
  Layers,
  Loader2,
  RefreshCcw,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  X
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { SearchField } from "../../components/ui/search-field";
import { cn } from "../../lib/utils";
import type {
  ClientEnterpriseCatalogSummary,
  TeeTrustPolicyUpdate,
  TeeTrustStatus
} from "../../shared/api/types";
import {
  OUTBOUND_ALLOWLIST_FILTER,
  PROVIDER_CODE,
  PROVIDER_CODE_ALIAS,
  type OutboundAllowlistFilter,
} from "../../shared/constants/domain";
import {
  OFFICIAL_PROVIDER_DOMAIN_PRESETS,
  appendConfirmedOrgId,
  appendProviderConfirmedDomains,
  isOrgLocallyConfirmed,
  normalizeDomainList,
  normalizedUpstreamDomainPolicy,
  unapprovedDomainsForProvider
} from "../../shared/lib/outbound-domains";
import { ClientEmptyState, ClientSurface } from "../../shared/ui/Workspace";

export type OutboundDomainCatalogChannel = {
  id: string;
  providerCode: string;
  providerName: string;
  channelName: string;
  allowedUpstreamDomains: string[];
};

type CardFilter = OutboundAllowlistFilter;

type ProviderCardItem = {
  providerCode: string;
  label: string;
  isOfficialPreset: boolean;
  presetDomains: string[];
  userDomains: string[];
  pendingDomains: string[];
  channels: Array<{
    id: string;
    name: string;
    pendingDomains: string[];
  }>;
};

type ProviderAccent = {
  monogram: string;
  tileClass: string;
};

const PROVIDER_ACCENTS: Record<string, ProviderAccent> = {
  [PROVIDER_CODE.ANTHROPIC]: {
    monogram: "A",
    tileClass: "border-orange-500/25 bg-orange-500/10 text-orange-700 dark:border-orange-400/25 dark:bg-orange-400/15 dark:text-orange-300"
  },
  [PROVIDER_CODE.OPENAI]: {
    monogram: "O",
    tileClass: "border-emerald-500/25 bg-emerald-500/10 text-emerald-700 dark:border-emerald-400/25 dark:bg-emerald-400/15 dark:text-emerald-300"
  },
  [PROVIDER_CODE.ANTIGRAVITY]: {
    monogram: "G",
    tileClass: "border-sky-500/25 bg-sky-500/10 text-sky-700 dark:border-sky-400/25 dark:bg-sky-400/15 dark:text-sky-300"
  },
  [PROVIDER_CODE.GOOGLE]: {
    monogram: "G",
    tileClass: "border-sky-500/25 bg-sky-500/10 text-sky-700 dark:border-sky-400/25 dark:bg-sky-400/15 dark:text-sky-300"
  },
  [PROVIDER_CODE.DEEPSEEK]: {
    monogram: "D",
    tileClass: "border-indigo-500/25 bg-indigo-500/10 text-indigo-700 dark:border-indigo-400/25 dark:bg-indigo-400/15 dark:text-indigo-300"
  },
  [PROVIDER_CODE.KIRO]: {
    monogram: "K",
    tileClass: "border-violet-500/25 bg-violet-500/10 text-violet-700 dark:border-violet-400/25 dark:bg-violet-400/15 dark:text-violet-300"
  }
};

function canonicalProviderKey(raw: string): string {
  const key = raw.trim().toLowerCase();
  if (key === PROVIDER_CODE_ALIAS.CLAUDE) return PROVIDER_CODE.ANTHROPIC;
  if (key === PROVIDER_CODE_ALIAS.CHATGPT) return PROVIDER_CODE.OPENAI;
  if (key === PROVIDER_CODE.GOOGLE) return PROVIDER_CODE.ANTIGRAVITY;
  if (key === PROVIDER_CODE_ALIAS.KIRO_CPA) return PROVIDER_CODE.KIRO;
  return key;
}

export function OutboundAllowlistPage({
  status,
  busy,
  enterprise,
  catalogChannels,
  onRefresh,
  onSavePolicy
}: {
  status: TeeTrustStatus | null;
  busy: boolean;
  enterprise?: ClientEnterpriseCatalogSummary | null;
  catalogChannels?: OutboundDomainCatalogChannel[];
  onRefresh: () => void;
  onSavePolicy: (update: TeeTrustPolicyUpdate) => Promise<void>;
}) {
  const { t } = useTranslation("app");
  const [filter, setFilter] = useState<CardFilter>(OUTBOUND_ALLOWLIST_FILTER.ALL);
  const [search, setSearch] = useState("");

  const userPolicy = useMemo(
    () => normalizedUpstreamDomainPolicy(status?.upstreamDomainPolicy),
    [status?.upstreamDomainPolicy]
  );

  // Unify built-in official presets, accessible channels, and locally confirmed exceptions by provider.
  const providerCards = useMemo<ProviderCardItem[]>(() => {
    const cards = new Map<string, ProviderCardItem>();

    for (const preset of OFFICIAL_PROVIDER_DOMAIN_PRESETS) {
      cards.set(preset.providerCode, {
        providerCode: preset.providerCode,
        label: preset.label,
        isOfficialPreset: true,
        presetDomains: [...preset.domains],
        userDomains: [],
        pendingDomains: [],
        channels: []
      });
    }

    const ensureCard = (rawCode: string, fallbackLabel?: string) => {
      const code = canonicalProviderKey(rawCode);
      let existing = cards.get(code);
      if (!existing) {
        existing = {
          providerCode: code,
          label: fallbackLabel?.trim() || rawCode.trim(),
          isOfficialPreset: false,
          presetDomains: [],
          userDomains: [],
          pendingDomains: [],
          channels: []
        };
        cards.set(code, existing);
      }
      return existing;
    };

    for (const [rawCode, domains] of Object.entries(userPolicy.confirmedDomainsByProvider)) {
      const card = ensureCard(rawCode);
      card.userDomains = normalizeDomainList([...card.userDomains, ...domains]);
    }

    for (const channel of catalogChannels ?? []) {
      const card = ensureCard(channel.providerCode, channel.providerName);
      const pending = unapprovedDomainsForProvider(
        channel.providerCode,
        channel.allowedUpstreamDomains,
        userPolicy
      );
      card.channels.push({
        id: channel.id,
        name: channel.channelName,
        pendingDomains: pending
      });
      if (pending.length > 0) {
        card.pendingDomains = normalizeDomainList([...card.pendingDomains, ...pending]);
      }
    }

    return Array.from(cards.values()).sort((a, b) => {
      if (a.pendingDomains.length > 0 !== b.pendingDomains.length > 0) {
        return a.pendingDomains.length > 0 ? -1 : 1;
      }
      if (a.isOfficialPreset !== b.isOfficialPreset) {
        return a.isOfficialPreset ? -1 : 1;
      }
      const orderA = OFFICIAL_PROVIDER_DOMAIN_PRESETS.findIndex((p) => p.providerCode === a.providerCode);
      const orderB = OFFICIAL_PROVIDER_DOMAIN_PRESETS.findIndex((p) => p.providerCode === b.providerCode);
      if (orderA !== -1 && orderB !== -1) return orderA - orderB;
      return a.label.localeCompare(b.label);
    });
  }, [catalogChannels, userPolicy]);

  const confirmedRuleCount = useMemo(() => {
    const providerRuleCount = Object.values(userPolicy.confirmedDomainsByProvider).reduce(
      (sum, domains) => sum + domains.length,
      0
    );
    return userPolicy.confirmedDomains.length + providerRuleCount + userPolicy.confirmedOrgIds.length;
  }, [userPolicy]);

  const totalAllowedRootDomains = useMemo(() => {
    const all = new Set<string>();
    for (const card of providerCards) {
      for (const d of card.presetDomains) all.add(d);
      for (const d of card.userDomains) all.add(d);
    }
    for (const d of userPolicy.confirmedDomains) all.add(d);
    return all.size;
  }, [providerCards, userPolicy]);

  const currentOrgId = enterprise?.orgId?.trim() || "";
  const currentOrgNeedsConfirm = Boolean(
    enterprise?.managedByOrg &&
      currentOrgId &&
      status &&
      !isOrgLocallyConfirmed(currentOrgId, userPolicy)
  );

  const pendingProviderCount = useMemo(
    () => providerCards.filter((card) => card.pendingDomains.length > 0).length,
    [providerCards]
  );
  const totalPendingCount = pendingProviderCount + (currentOrgNeedsConfirm ? 1 : 0);

  const officialCardCount = useMemo(
    () => providerCards.filter((card) => card.isOfficialPreset).length,
    [providerCards]
  );
  const confirmedCardCount = useMemo(
    () => providerCards.filter((card) => card.userDomains.length > 0 || !card.isOfficialPreset).length,
    [providerCards]
  );

  const visibleCards = useMemo(() => {
    const q = search.trim().toLowerCase();
    return providerCards.filter((card) => {
      if (filter === OUTBOUND_ALLOWLIST_FILTER.OFFICIAL && !card.isOfficialPreset) return false;
      if (filter === OUTBOUND_ALLOWLIST_FILTER.CONFIRMED && card.userDomains.length === 0 && card.isOfficialPreset) return false;
      if (filter === OUTBOUND_ALLOWLIST_FILTER.PENDING && card.pendingDomains.length === 0) return false;
      if (!q) return true;
      return (
        card.label.toLowerCase().includes(q) ||
        card.providerCode.toLowerCase().includes(q) ||
        card.presetDomains.some((d) => d.includes(q)) ||
        card.userDomains.some((d) => d.includes(q)) ||
        card.pendingDomains.some((d) => d.includes(q)) ||
        card.channels.some((c) => c.name.toLowerCase().includes(q))
      );
    });
  }, [providerCards, filter, search]);

  function saveNextPolicy(next: ReturnType<typeof normalizedUpstreamDomainPolicy>) {
    void onSavePolicy({ upstreamDomainPolicy: next });
  }

  function handleRemoveGlobalDomain(domain: string) {
    saveNextPolicy({
      ...userPolicy,
      confirmedDomains: userPolicy.confirmedDomains.filter((item) => item !== domain)
    });
  }

  function handleRemoveProviderDomain(providerCode: string, domain: string) {
    const nextByProvider: Record<string, string[]> = {};
    for (const [key, domains] of Object.entries(userPolicy.confirmedDomainsByProvider)) {
      if (canonicalProviderKey(key) === providerCode) {
        const remaining = domains.filter((item) => item !== domain);
        if (remaining.length > 0) nextByProvider[key] = remaining;
      } else {
        nextByProvider[key] = domains;
      }
    }
    saveNextPolicy({
      ...userPolicy,
      confirmedDomainsByProvider: nextByProvider
    });
  }

  function handleRemoveOrgId(orgId: string) {
    saveNextPolicy({
      ...userPolicy,
      confirmedOrgIds: userPolicy.confirmedOrgIds.filter((item) => item !== orgId)
    });
  }

  function handleConfirmCurrentOrg() {
    if (!currentOrgId) return;
    const next = appendConfirmedOrgId(userPolicy, currentOrgId);
    saveNextPolicy(normalizedUpstreamDomainPolicy(next));
  }

  function handleConfirmProviderDomains(providerCode: string, domains: string[]) {
    const next = appendProviderConfirmedDomains(userPolicy, providerCode, domains);
    saveNextPolicy(normalizedUpstreamDomainPolicy(next));
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <ClientSurface className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {/* Hero Header */}
        <div className="border-b bg-gradient-to-b from-card via-card to-muted/15 px-5 py-4">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="flex min-w-0 items-start gap-3.5">
              <div
                className={cn(
                  "mt-0.5 flex size-10 shrink-0 items-center justify-center rounded-xl border shadow-xs",
                  totalPendingCount > 0
                    ? "border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300"
                    : "border-emerald-500/25 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400"
                )}
              >
                {totalPendingCount > 0 ? <ShieldAlert className="size-5" /> : <ShieldCheck className="size-5" />}
              </div>
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-base font-semibold tracking-tight text-foreground">
                    {t("nav.outboundAllowlist")}
                  </h2>
                  {totalPendingCount > 0 ? (
                    <span className="inline-flex items-center gap-1.5 rounded-full border border-amber-500/30 bg-amber-500/12 px-2.5 py-0.5 text-[11px] font-medium text-amber-800 dark:text-amber-300">
                      <span className="size-1.5 rounded-full bg-amber-500" />
                      {t("trust.outboundDomains.pendingChannelsBadge", { count: totalPendingCount })}
                    </span>
                  ) : (
                    <span className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/25 bg-emerald-500/10 px-2.5 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-400">
                      <span className="size-1.5 rounded-full bg-emerald-500" />
                      {t("trust.outboundDomains.lockActiveBadge")}
                    </span>
                  )}
                </div>
                <p className="max-w-2xl text-xs leading-5 text-muted-foreground">
                  {t("trust.outboundDomains.pageDescription")}
                </p>
              </div>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <Button
                type="button"
                size="sm"
                variant="outline"
                className="h-8 gap-1.5 px-3 text-xs text-muted-foreground shadow-none"
                disabled={busy}
                onClick={onRefresh}
              >
                <RefreshCcw className={cn("size-3.5", busy && "animate-spin")} />
                {t("common.sync")}
              </Button>
            </div>
          </div>
        </div>

        {/* Summary Posture Metrics Strip */}
        <div className="grid grid-cols-2 gap-px border-b bg-border/60 sm:grid-cols-4">
          <div className="bg-card/85 px-5 py-3">
            <div className="text-[11px] font-medium text-muted-foreground">
              {t("trust.outboundDomains.statProtectionLabel")}
            </div>
            <div className="mt-1 flex items-center gap-1.5 text-sm font-semibold text-foreground">
              <span
                className={cn(
                  "size-2 shrink-0 rounded-full",
                  totalPendingCount > 0 ? "bg-amber-500" : "bg-emerald-500"
                )}
              />
              <span className="truncate">
                {totalPendingCount > 0
                  ? t("trust.outboundDomains.statProtectionPending")
                  : t("trust.outboundDomains.statProtectionEnforced")}
              </span>
            </div>
          </div>
          <div className="bg-card/85 px-5 py-3">
            <div className="text-[11px] font-medium text-muted-foreground">
              {t("trust.outboundDomains.statProvidersLabel")}
            </div>
            <div className="mt-0.5 flex items-baseline gap-1.5">
              <span className="text-lg font-semibold tabular-nums text-foreground">
                {providerCards.length}
              </span>
              <span className="text-[11px] text-muted-foreground">
                {t("trust.outboundDomains.statProvidersHint", { count: officialCardCount })}
              </span>
            </div>
          </div>
          <div className="bg-card/85 px-5 py-3">
            <div className="text-[11px] font-medium text-muted-foreground">
              {t("trust.outboundDomains.statDomainsLabel")}
            </div>
            <div className="mt-0.5 flex items-baseline gap-1.5">
              <span className="text-lg font-semibold tabular-nums text-foreground">
                {totalAllowedRootDomains}
              </span>
              <span className="text-[11px] text-muted-foreground">
                {t("trust.outboundDomains.statDomainsHint")}
              </span>
            </div>
          </div>
          <div className="bg-card/85 px-5 py-3">
            <div className="text-[11px] font-medium text-muted-foreground">
              {t("trust.outboundDomains.statExceptionsLabel")}
            </div>
            <div className="mt-0.5 flex items-baseline gap-1.5">
              <span className="text-lg font-semibold tabular-nums text-foreground">
                {confirmedRuleCount}
              </span>
              <span className="text-[11px] text-muted-foreground">
                {confirmedRuleCount === 0
                  ? t("trust.outboundDomains.presetsOnlyBadge")
                  : t("trust.outboundDomains.statExceptionsHint")}
              </span>
            </div>
          </div>
        </div>

        {/* Filter & Search Bar */}
        <div className="flex flex-wrap items-center justify-between gap-2.5 border-b bg-background/40 px-5 py-2.5">
          <div
            role="group"
            aria-label={t("trust.outboundDomains.filterLabel")}
            className="inline-flex flex-wrap items-center gap-0.5 rounded-lg bg-muted/80 p-0.5"
          >
            {(
              [
                { id: OUTBOUND_ALLOWLIST_FILTER.ALL, label: t("trust.outboundDomains.filterAll"), count: providerCards.length },
                { id: OUTBOUND_ALLOWLIST_FILTER.OFFICIAL, label: t("trust.outboundDomains.filterOfficial"), count: officialCardCount },
                ...(confirmedCardCount > 0
                  ? [{ id: OUTBOUND_ALLOWLIST_FILTER.CONFIRMED, label: t("trust.outboundDomains.filterCustom"), count: confirmedCardCount }]
                  : []),
                ...(pendingProviderCount > 0
                  ? [{ id: OUTBOUND_ALLOWLIST_FILTER.PENDING, label: t("trust.outboundDomains.filterPending"), count: pendingProviderCount }]
                  : [])
              ] as const
            ).map((item) => {
              const active = filter === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setFilter(item.id)}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-all",
                    active
                      ? "bg-card text-foreground shadow-xs"
                      : "text-muted-foreground hover:text-foreground",
                    item.id === OUTBOUND_ALLOWLIST_FILTER.PENDING && !active && "text-amber-700 dark:text-amber-400"
                  )}
                >
                  <span>{item.label}</span>
                  <span
                    className={cn(
                      "rounded-full px-1.5 py-0.25 text-[10px] tabular-nums",
                      active ? "bg-muted text-foreground" : "text-muted-foreground/80",
                      item.id === OUTBOUND_ALLOWLIST_FILTER.PENDING && "bg-amber-500/15 text-amber-800 dark:text-amber-300"
                    )}
                  >
                    {item.count}
                  </span>
                </button>
              );
            })}
          </div>

          <div className="w-full sm:w-64">
            <SearchField
              label={t("trust.outboundDomains.searchPlaceholder")}
              value={search}
              onChange={setSearch}
            />
          </div>
        </div>

        {/* Scrollable Canvas */}
        <div className="min-h-0 flex-1 overflow-y-auto bg-background/30">
          {!status && busy ? (
            <div className="grid place-items-center py-20">
              <Loader2 className="size-6 animate-spin text-muted-foreground" />
            </div>
          ) : (
            <div className="space-y-5 p-5">
              {/* Pending Enterprise Org Confirmation Banner */}
              {currentOrgNeedsConfirm ? (
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/35 bg-amber-500/[0.07] px-4 py-3.5 text-xs shadow-xs">
                  <div className="flex min-w-0 items-start gap-2.5">
                    <ShieldAlert className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />
                    <div className="min-w-0 space-y-0.5">
                      <div className="font-semibold text-amber-900 dark:text-amber-200">
                        {t("trust.outboundDomains.currentOrgPendingTitle")}
                      </div>
                      <p className="leading-5 text-muted-foreground">
                        {t("trust.outboundDomains.currentOrgPendingDescription", {
                          org: enterprise?.orgName ? `${enterprise.orgName} (${currentOrgId})` : currentOrgId
                        })}
                      </p>
                    </div>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy || !status}
                    onClick={handleConfirmCurrentOrg}
                  >
                    <CheckCircle2 className="size-3.5" />
                    {t("trust.outboundDomains.confirmCurrentOrgAction")}
                  </Button>
                </div>
              ) : null}

              {/* Unified Provider Allowlist Grid */}
              {visibleCards.length > 0 ? (
                <div className="grid gap-4 md:grid-cols-2">
                  {visibleCards.map((card) => {
                    const accent = PROVIDER_ACCENTS[card.providerCode];
                    const hasPending = card.pendingDomains.length > 0;
                    const dedupedUserDomains = card.userDomains.filter(
                      (domain) => !card.presetDomains.includes(domain)
                    );
                    return (
                      <article
                        key={card.providerCode}
                        className={cn(
                          "flex flex-col justify-between overflow-hidden rounded-xl border bg-card/95 shadow-xs transition-all hover:shadow-sm",
                          hasPending
                            ? "border-amber-500/45 ring-1 ring-amber-500/15"
                            : "border-border/75 hover:border-border"
                        )}
                      >
                        <div className="space-y-3.5 p-4">
                          {/* Card Header */}
                          <div className="flex items-start justify-between gap-3">
                            <div className="flex min-w-0 items-center gap-3">
                              <div
                                className={cn(
                                  "flex size-9 shrink-0 items-center justify-center rounded-lg border text-sm font-semibold",
                                  accent
                                    ? accent.tileClass
                                    : "border-border bg-muted/60 text-muted-foreground"
                                )}
                              >
                                {accent ? accent.monogram : <Globe className="size-4" />}
                              </div>
                              <div className="min-w-0">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <h3 className="truncate text-sm font-semibold text-foreground">
                                    {card.label}
                                  </h3>
                                  {hasPending ? (
                                    <Badge
                                      variant="outline"
                                      className="border-amber-500/35 bg-amber-500/12 px-1.5 py-0 text-[10px] font-medium text-amber-800 dark:text-amber-300"
                                    >
                                      {t("trust.outboundDomains.pendingBadge")}
                                    </Badge>
                                  ) : card.isOfficialPreset ? (
                                    <Badge
                                      variant="outline"
                                      className="border-emerald-500/25 bg-emerald-500/8 px-1.5 py-0 text-[10px] font-normal text-emerald-700 dark:text-emerald-400"
                                    >
                                      {t("trust.outboundDomains.officialPresetBadge")}
                                    </Badge>
                                  ) : (
                                    <Badge
                                      variant="outline"
                                      className="border-primary/30 bg-primary/10 px-1.5 py-0 text-[10px] font-normal text-foreground"
                                    >
                                      {t("trust.outboundDomains.customProviderBadge")}
                                    </Badge>
                                  )}
                                </div>
                                <div className="mt-0.5 font-mono text-[11px] text-muted-foreground">
                                  {card.providerCode}
                                </div>
                              </div>
                            </div>
                          </div>

                          {/* Allowed Root Domains */}
                          <div className="flex flex-wrap gap-1.5">
                            {card.presetDomains.map((domain) => (
                              <span
                                key={`preset:${domain}`}
                                title={t("trust.outboundDomains.legendPreset")}
                                className="inline-flex items-center gap-1.5 rounded-lg border border-border/75 bg-background/85 px-2.5 py-1 font-mono text-xs text-foreground/90"
                              >
                                <span className="size-1.5 shrink-0 rounded-full bg-emerald-500/80" />
                                <span>{domain}</span>
                              </span>
                            ))}

                            {dedupedUserDomains.map((domain) => (
                              <span
                                key={`user:${domain}`}
                                title={t("trust.outboundDomains.legendCustom")}
                                className="inline-flex items-center gap-1 rounded-lg border border-primary/35 bg-primary/10 py-1 pl-2.5 pr-1 font-mono text-xs text-foreground"
                              >
                                <Sparkles className="size-3 shrink-0 text-primary" />
                                <span>{domain}</span>
                                <button
                                  type="button"
                                  disabled={busy || !status}
                                  aria-label={t("trust.outboundDomains.removeItem", {
                                    value: `${card.providerCode}: ${domain}`
                                  })}
                                  onClick={() => handleRemoveProviderDomain(card.providerCode, domain)}
                                  className="ml-0.5 rounded-md p-0.5 text-muted-foreground transition-colors hover:bg-primary/15 hover:text-foreground disabled:opacity-50"
                                >
                                  <X className="size-3" />
                                </button>
                              </span>
                            ))}

                            {card.pendingDomains.map((domain) => (
                              <span
                                key={`pending:${domain}`}
                                title={t("trust.outboundDomains.pendingBadge")}
                                className="inline-flex items-center gap-1.5 rounded-lg border border-amber-500/45 bg-amber-500/12 px-2.5 py-1 font-mono text-xs text-amber-900 dark:text-amber-200"
                              >
                                <ShieldAlert className="size-3 shrink-0 text-amber-600 dark:text-amber-400" />
                                <span>{domain}</span>
                              </span>
                            ))}
                          </div>

                          {/* Inline Pending Action Bar (only when unapproved domains exist) */}
                          {hasPending && status ? (
                            <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-500/[0.06] px-3 py-2 text-xs">
                              <span className="text-amber-900/90 dark:text-amber-200/90">
                                {t("trust.outboundDomains.providerPendingHint", {
                                  count: card.pendingDomains.length
                                })}
                              </span>
                              <Button
                                type="button"
                                size="sm"
                                className="h-6 px-2.5 text-[11px]"
                                disabled={busy}
                                onClick={() =>
                                  handleConfirmProviderDomains(card.providerCode, card.pendingDomains)
                                }
                              >
                                <CheckCircle2 className="size-3" />
                                {t("trust.outboundDomains.confirmAction")}
                              </Button>
                            </div>
                          ) : null}
                        </div>

                        {/* Consistent Subtle Linked Channels Footer */}
                        <div className="flex flex-wrap items-center gap-1.5 border-t border-border/60 bg-muted/25 px-4 py-2 text-[11px] text-muted-foreground">
                          <Layers className="size-3 shrink-0 opacity-70" />
                          {card.channels.length > 0 ? (
                            <>
                              <span className="shrink-0">{t("trust.outboundDomains.linkedChannelsLabel")}</span>
                              <div className="flex flex-wrap items-center gap-1.5">
                                {card.channels.map((channel) => (
                                  <span
                                    key={channel.id}
                                    className={cn(
                                      "inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[11px]",
                                      channel.pendingDomains.length > 0
                                        ? "border-amber-500/35 bg-amber-500/10 text-amber-800 dark:text-amber-300"
                                        : "border-border/60 bg-background/70 text-foreground/80"
                                    )}
                                  >
                                    <span
                                      className={cn(
                                        "size-1.5 rounded-full",
                                        channel.pendingDomains.length > 0
                                          ? "bg-amber-500"
                                          : "bg-emerald-500/80"
                                      )}
                                    />
                                    {channel.name}
                                  </span>
                                ))}
                              </div>
                            </>
                          ) : (
                            <span>{t("trust.outboundDomains.noLinkedChannels")}</span>
                          )}
                        </div>
                      </article>
                    );
                  })}
                </div>
              ) : (
                <ClientEmptyState
                  title={t("trust.outboundDomains.emptyFilteredTitle")}
                  description={t("trust.outboundDomains.emptyFilteredDescription")}
                  action={
                    filter !== OUTBOUND_ALLOWLIST_FILTER.ALL || search ? (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        onClick={() => {
                          setFilter(OUTBOUND_ALLOWLIST_FILTER.ALL);
                          setSearch("");
                        }}
                      >
                        {t("trust.outboundDomains.resetFilterAction")}
                      </Button>
                    ) : undefined
                  }
                />
              )}

              {/* Global Confirmed Root Domains (only shown if already configured, with revoke) */}
              {userPolicy.confirmedDomains.length > 0 ? (
                <section className="overflow-hidden rounded-xl border border-border/75 bg-card/95 shadow-xs">
                  <div className="flex items-center gap-2 border-b bg-muted/20 px-4 py-3">
                    <Globe className="size-4 text-muted-foreground" />
                    <h3 className="text-xs font-semibold text-foreground">
                      {t("trust.outboundDomains.globalDomainsTitle")}
                    </h3>
                    <Badge variant="outline" className="text-[10px] font-normal">
                      {t("trust.outboundDomains.allProvidersBadge")}
                    </Badge>
                  </div>
                  <div className="flex flex-wrap gap-1.5 p-4">
                    {userPolicy.confirmedDomains.map((domain) => (
                      <span
                        key={domain}
                        className="inline-flex items-center gap-1 rounded-lg border border-primary/35 bg-primary/10 py-1 pl-2.5 pr-1 font-mono text-xs text-foreground"
                      >
                        <Sparkles className="size-3 shrink-0 text-primary" />
                        <span>{domain}</span>
                        <button
                          type="button"
                          disabled={busy || !status}
                          aria-label={t("trust.outboundDomains.removeItem", { value: domain })}
                          onClick={() => handleRemoveGlobalDomain(domain)}
                          className="ml-0.5 rounded-md p-0.5 text-muted-foreground transition-colors hover:bg-primary/15 hover:text-foreground disabled:opacity-50"
                        >
                          <X className="size-3" />
                        </button>
                      </span>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Confirmed Enterprise Organizations (only shown if confirmed on this device, with revoke) */}
              {userPolicy.confirmedOrgIds.length > 0 ? (
                <section className="overflow-hidden rounded-xl border border-border/75 bg-card/95 shadow-xs">
                  <div className="flex items-center gap-2 border-b bg-muted/20 px-4 py-3">
                    <Building2 className="size-4 text-muted-foreground" />
                    <h3 className="text-xs font-semibold text-foreground">
                      {t("trust.outboundDomains.orgIdsTitle")}
                    </h3>
                  </div>
                  <div className="flex flex-wrap gap-1.5 p-4">
                    {userPolicy.confirmedOrgIds.map((orgId) => (
                      <span
                        key={orgId}
                        className="inline-flex items-center gap-1 rounded-lg border border-border bg-background/80 py-1 pl-2.5 pr-1 font-mono text-xs text-foreground"
                      >
                        <Building2 className="size-3 shrink-0 text-muted-foreground" />
                        <span>{orgId}</span>
                        <button
                          type="button"
                          disabled={busy || !status}
                          aria-label={t("trust.outboundDomains.removeItem", { value: orgId })}
                          onClick={() => handleRemoveOrgId(orgId)}
                          className="ml-0.5 rounded-md p-0.5 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:opacity-50"
                        >
                          <X className="size-3" />
                        </button>
                      </span>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Subtle Legend Footer */}
              <div className="flex flex-wrap items-center gap-x-5 gap-y-1.5 px-1 pt-1 text-[11px] text-muted-foreground">
                <span className="inline-flex items-center gap-1.5">
                  <span className="size-1.5 rounded-full bg-emerald-500/80" />
                  {t("trust.outboundDomains.legendPreset")}
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <Sparkles className="size-3 text-primary" />
                  {t("trust.outboundDomains.legendCustom")}
                </span>
              </div>
            </div>
          )}
        </div>
      </ClientSurface>
    </div>
  );
}
