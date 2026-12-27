import { useEffect, useState } from "react";
import { Check, ChevronDown, Loader2, Play, Plus, Search } from "lucide-react";
import {
  partnerProxies,
  probePartnerProxy,
  savePartnerProxy,
  type AccountEgress,
  type PartnerProxyView,
  type SavePartnerProxyRequest,
} from "../../api";
import { ACCOUNT_EGRESS_SOURCE, PARTNER_PROXY_FALLBACK_MODE } from "../../constants/domain";
import { isManagedMihomoProxy } from "../../api/desktop-mihomo";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { Label } from "../../components/ui/label";
import type { Translate } from "../../domain/llm-provider";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { isFailClosedProxy, proxyExitSummary } from "../../domain/proxy-runtime";
import { ProxyDialog } from "../proxies/proxy-dialog";
import { AccountEgressModeSelect } from "./account-egress-mode-select";

export type EgressFields = {
  egress: AccountEgress;
  onEgressChange: (next: AccountEgress) => void;
};

export function needsProxy({ egressSource, proxyId }: AccountEgress) {
  return (egressSource === ACCOUNT_EGRESS_SOURCE.PROXY || egressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY) && !proxyId;
}

export function AccountEgressFields({
  egress,
  onEgressChange,
  busy,
  t,
  localLogin = false,
  oauth = false,
}: EgressFields & {
  t: Translate;
  busy: boolean;
  localLogin?: boolean;
  oauth?: boolean;
}) {
  const [items, setItems] = useState<PartnerProxyView[]>([]);
  const [query, setQuery] = useState("");
  const [adding, setAdding] = useState(false);
  const [testing, setTesting] = useState("");
  const [loading, setLoading] = useState(false);
  const [open, setOpen] = useState(false);
  const [error, setError] = useState("");
  const mode = egress.egressSource === ACCOUNT_EGRESS_SOURCE.PARTNER_PROXY ? ACCOUNT_EGRESS_SOURCE.PROXY : egress.egressSource;
  const target = items.find((item) => item.proxyId === egress.proxyId);
  const selectable = (p: PartnerProxyView, all: PartnerProxyView[]) =>
    p.enabled &&
    (!p.expiresAtUnix || p.expiresAtUnix > Date.now() / 1000) &&
    (!localLogin || isFailClosedProxy(p.proxyId, all));
  const filtered = items.filter(
    (item) =>
      selectable(item, items) &&
      [
        item.displayName,
        item.host,
        item.observedExitIp,
        item.country,
        item.countryCode,
        item.city,
        item.region,
        item.protocol,
      ].some((field) => field?.toLowerCase().includes(query.trim().toLowerCase())),
  );
  useEffect(() => {
    if (mode !== ACCOUNT_EGRESS_SOURCE.PROXY) return;
    let active = true;
    setLoading(true);
    void partnerProxies()
      .then((list) => {
        if (!active) return;
        setItems(list);
        if (egress.proxyId && !list.some((item) => item.proxyId === egress.proxyId && selectable(item, list)))
          onEgressChange({ egressSource: ACCOUNT_EGRESS_SOURCE.PROXY });
      })
      .catch((cause) => {
        if (active) setError(displayApiErrorMessage(cause));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [mode, localLogin]);
  const disabled = busy || loading || !!testing;
  function choose(proxy: PartnerProxyView) {
    onEgressChange({ egressSource: ACCOUNT_EGRESS_SOURCE.PROXY, proxyId: proxy.proxyId });
    setOpen(false);
    setQuery("");
    setError("");
  }
  async function add(request: SavePartnerProxyRequest) {
    setLoading(true);
    try {
      const created = await savePartnerProxy(request);
      const list = await partnerProxies();
      setItems(list);
      setAdding(false);
      if (selectable(created, list)) choose(created);
      else setError(t("accounts:unusableProxy"));
    } catch (e) {
      setAdding(false);
      setError(displayApiErrorMessage(e));
    } finally {
      setLoading(false);
    }
  }
  async function test(id: string) {
    setTesting(id);
    setError("");
    try {
      const result = await probePartnerProxy(id);
      setItems(await partnerProxies());
      if (!result.success) setError(result.message || t("proxies:notObserved"));
    } catch (e) {
      setError(displayApiErrorMessage(e));
    } finally {
      setTesting("");
    }
  }
  return (
    <div className="grid min-w-0 gap-2">
      <Label>{t("accounts:tableProxy")}</Label>
      <AccountEgressModeSelect
        t={t}
        value={mode}
        allowWorker={!localLogin}
        disabled={disabled}
        onChange={(egressSource) => {
          onEgressChange({ egressSource });
          setOpen(egressSource === ACCOUNT_EGRESS_SOURCE.PROXY);
          setQuery("");
          setError("");
        }}
      />
      {mode === ACCOUNT_EGRESS_SOURCE.PROXY && (
        <>
          <div className="flex min-w-0 items-center gap-2">
            <Button
              type="button"
              variant="outline"
              className="h-auto min-h-9 min-w-0 flex-1 justify-between text-left"
              disabled={disabled}
              aria-expanded={open}
              onClick={() => setOpen(!open)}
            >
              <span className="min-w-0 truncate">{target?.displayName ?? t("accounts:pickProxy")}</span>
              {loading ? <Loader2 className="animate-spin" /> : <ChevronDown />}
            </Button>
            <Button type="button" variant="outline" disabled={disabled} onClick={() => setAdding(true)}>
              <Plus />
              {t("proxies:add")}
            </Button>
          </div>
          {open && (
            <div className="overflow-hidden rounded-md border bg-background">
              <div className="relative m-2">
                <Search className="absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
                <Input
                  type="search"
                  className="pl-9"
                  placeholder={t("accounts:proxyFilter")}
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                />
              </div>
              <div className="max-h-44 divide-y overflow-y-auto border-t">
                {!loading && !filtered.length && (
                  <p className="p-3 text-sm text-muted-foreground">{t("accounts:noUsableProxy")}</p>
                )}
                {filtered.map((p) => (
                  <div key={p.proxyId} className="flex items-center gap-2 px-3 hover:bg-muted/50">
                    <button
                      type="button"
                      disabled={disabled}
                      onClick={() => choose(p)}
                      className="flex min-w-0 flex-1 items-center gap-2 py-2 text-left"
                    >
                      {target?.proxyId === p.proxyId && <Check className="size-4 text-primary" />}
                      <span className="min-w-0 text-sm font-medium">
                        <span className="block truncate">
                          {p.displayName} · {p.protocol.toUpperCase()}
                        </span>
                        <span className="block truncate text-xs font-normal text-muted-foreground">
                          {proxyExitSummary(p)}
                          {p.latencyMs != null ? " · " + p.latencyMs + " ms" : ""}
                        </span>
                      </span>
                    </button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      aria-label={t("proxies:testConnection")}
                      title={t("proxies:testConnection")}
                      onClick={() => void test(p.proxyId)}
                      disabled={disabled}
                    >
                      {testing === p.proxyId ? <Loader2 className="animate-spin" /> : <Play />}
                    </Button>
                  </div>
                ))}
              </div>
            </div>
          )}
          {target && (
            <p className="break-words text-xs text-muted-foreground">
              {isManagedMihomoProxy(target) ? t("accounts:egressModePartner") : t("accounts:egressModeWorker")} →{" "}
              {target.displayName} · {proxyExitSummary(target) || t("proxies:notObserved")} ·{" "}
              {t("proxies:fallbackMode")}{" "}
              {target.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.PROXY
                ? target.fallbackProxyName
                : target.fallbackMode === PARTNER_PROXY_FALLBACK_MODE.DIRECT
                  ? t("proxies:fallbackDirect")
                  : t("proxies:fallbackNone")}
            </p>
          )}
          {adding && (
            <ProxyDialog
              t={t}
              busy={loading}
              proxy={null}
              proxies={items}
              onClose={() => setAdding(false)}
              onSave={(request) => void add(request)}
            />
          )}
        </>
      )}
      <p className="text-xs leading-5 text-muted-foreground">
        {localLogin
          ? t("accounts:syncExitHint")
          : mode === ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT
            ? t("accounts:partnerExitHint")
            : mode === ACCOUNT_EGRESS_SOURCE.ATTESTED_WORKER
              ? t("accounts:workerExitHint")
              : t("accounts:egressProxyDescription")}
        {oauth && " " + t("accounts:authorizationExit")}
      </p>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
