import { useEffect, useState } from "react";
import { SlidersHorizontal, X } from "lucide-react";
import type { PartnerProxyBatchUpdateRequest, PartnerProxyView } from "../../api";
import { PARTNER_PROXY_FALLBACK_MODE, type PartnerProxyFallbackMode } from "../../constants/domain";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { Label } from "../../components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import type { Translate } from "../../domain/llm-provider";

type Props = { open: boolean; proxies: PartnerProxyView[]; selectedIds: string[]; busy: boolean; t: Translate; onClose: () => void; onSave: (request: PartnerProxyBatchUpdateRequest) => void };
type ToggleChoice = "keep" | "enabled" | "disabled";
type ExpiryChoice = "keep" | "never" | "date";
type FallbackChoice = "keep" | PartnerProxyFallbackMode;

export function ProxyBatchUpdateDialog({ open, proxies, selectedIds, busy, t, onClose, onSave }: Props) {
  const [enabled, setEnabled] = useState<ToggleChoice>("keep");
  const [expiry, setExpiry] = useState<ExpiryChoice>("keep");
  const [expiresAt, setExpiresAt] = useState("");
  const [changeWarn, setChangeWarn] = useState(false);
  const [warnDays, setWarnDays] = useState("7");
  const [fallback, setFallback] = useState<FallbackChoice>("keep");
  const [fallbackProxyId, setFallbackProxyId] = useState("");
  useEffect(() => { if (open) { setEnabled("keep"); setExpiry("keep"); setExpiresAt(""); setChangeWarn(false); setWarnDays("7"); setFallback("keep"); setFallbackProxyId(""); } }, [open]);
  if (!open) return null;
  const parsedWarn = Number(warnDays);
  const valid = selectedIds.length > 0 && (enabled !== "keep" || expiry !== "keep" || changeWarn || fallback !== "keep") && (!changeWarn || Number.isInteger(parsedWarn) && parsedWarn >= 0 && parsedWarn <= 365) && (expiry !== "date" || Boolean(expiresAt)) && (fallback !== PARTNER_PROXY_FALLBACK_MODE.PROXY || Boolean(fallbackProxyId));
  function submit() {
    if (!valid) return;
    onSave({
      proxyIds: selectedIds,
      ...(enabled !== "keep" ? { enabled: enabled === "enabled" } : {}),
      ...(expiry !== "keep" ? { setExpiresAt: true, expiresAtUnix: expiry === "never" ? null : Math.floor(new Date(expiresAt).getTime() / 1000) } : {}),
      ...(changeWarn ? { expiryWarnDays: parsedWarn } : {}),
      ...(fallback !== "keep" ? { fallbackMode: fallback, fallbackProxyId: fallback === PARTNER_PROXY_FALLBACK_MODE.PROXY ? fallbackProxyId : null } : {})
    });
  }
  return <Dialog open onOpenChange={(next) => { if (!next && !busy) onClose(); }}><DialogContent className="max-w-xl p-0" showCloseButton={false}>
    <div className="flex items-start justify-between gap-4 border-b px-6 py-5"><div><DialogTitle>{t("proxies:batchUpdateTitle")}</DialogTitle><DialogDescription className="mt-1">{t("proxies:batchUpdateDescription", { count: selectedIds.length })}</DialogDescription></div><Button size="icon" variant="ghost" onClick={onClose} disabled={busy}><X /></Button></div>
    <div className="grid gap-4 overflow-y-auto px-6 py-5 sm:grid-cols-2">
      <Field label={t("proxies:batchEnabled")}><Select value={enabled} onValueChange={(value) => setEnabled(value as ToggleChoice)}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent><SelectItem value="keep">{t("proxies:keepExisting")}</SelectItem><SelectItem value="enabled">{t("proxies:enable")}</SelectItem><SelectItem value="disabled">{t("proxies:disable")}</SelectItem></SelectContent></Select></Field>
      <Field label={t("proxies:expiresAt")}><Select value={expiry} onValueChange={(value) => setExpiry(value as ExpiryChoice)}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent><SelectItem value="keep">{t("proxies:keepExisting")}</SelectItem><SelectItem value="never">{t("proxies:neverExpires")}</SelectItem><SelectItem value="date">{t("proxies:setExpiryDate")}</SelectItem></SelectContent></Select></Field>
      {expiry === "date" ? <div className="sm:col-span-2"><Input type="datetime-local" min={toLocalDateTimeValue(Date.now())} value={expiresAt} onChange={(event) => setExpiresAt(event.currentTarget.value)} /></div> : null}
      <label className="flex items-center gap-2 text-sm sm:col-span-2"><Checkbox checked={changeWarn} onCheckedChange={(checked) => setChangeWarn(checked === true)} />{t("proxies:changeWarnDays")}</label>
      {changeWarn ? <Field label={t("proxies:expiryWarnDays")}><Input type="text" inputMode="numeric" value={warnDays} onChange={(event) => setWarnDays(event.currentTarget.value.replace(/\D/g, "").slice(0, 3))} /></Field> : null}
      <Field label={t("proxies:fallbackMode")}><Select value={fallback} onValueChange={(value) => setFallback(value as FallbackChoice)}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent><SelectItem value="keep">{t("proxies:keepExisting")}</SelectItem><SelectItem value={PARTNER_PROXY_FALLBACK_MODE.NONE}>{t("proxies:fallbackNone")}</SelectItem><SelectItem value={PARTNER_PROXY_FALLBACK_MODE.DIRECT}>{t("proxies:fallbackDirect")}</SelectItem><SelectItem value={PARTNER_PROXY_FALLBACK_MODE.PROXY}>{t("proxies:fallbackProxy")}</SelectItem></SelectContent></Select></Field>
      {fallback === PARTNER_PROXY_FALLBACK_MODE.PROXY ? <div className="sm:col-span-2"><Field label={t("proxies:backupProxy")}><Select value={fallbackProxyId} onValueChange={setFallbackProxyId}><SelectTrigger><SelectValue placeholder={t("proxies:selectBackupProxy")} /></SelectTrigger><SelectContent>{proxies.filter((proxy) => proxy.enabled && !selectedIds.includes(proxy.proxyId)).map((proxy) => <SelectItem key={proxy.proxyId} value={proxy.proxyId}>{proxy.displayName} · {proxy.host}:{proxy.port}</SelectItem>)}</SelectContent></Select></Field></div> : null}
    </div>
    <div className="flex justify-end gap-2 border-t bg-muted/20 px-6 py-4"><Button variant="outline" onClick={onClose} disabled={busy}>{t("common:cancel")}</Button><Button disabled={busy || !valid} onClick={submit}><SlidersHorizontal />{t("proxies:applyBatchUpdate")}</Button></div>
  </DialogContent></Dialog>;
}

function Field({ label, children }: { label: string; children: React.ReactNode }) { return <div className="grid gap-2"><Label>{label}</Label>{children}</div>; }

function toLocalDateTimeValue(timestampMs: number) {
  const date = new Date(timestampMs);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
