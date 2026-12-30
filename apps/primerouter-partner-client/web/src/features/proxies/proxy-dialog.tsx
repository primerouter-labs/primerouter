import { useEffect, useMemo, useState } from "react";
import { FileUp, Network, X } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { Label } from "../../components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { Textarea } from "../../components/ui/textarea";
import type { PartnerProxyProtocol, PartnerProxyView, SavePartnerProxyRequest } from "../../api";
import { PARTNER_PROXY_FALLBACK_MODE, PARTNER_PROXY_PROTOCOL } from "../../constants/domain";
import { isManagedMihomoProxy } from "../../api/desktop-mihomo";

const PROXY_PROTOCOLS: readonly PartnerProxyProtocol[] = Object.values(PARTNER_PROXY_PROTOCOL);
import type { Translate } from "../../domain/llm-provider";

type Props = { proxy: PartnerProxyView | null | undefined; proxies: PartnerProxyView[]; busy: boolean; t: Translate; onClose: () => void; onSave: (request: SavePartnerProxyRequest) => void; onImport?: (lines: string[], autoProbe: boolean) => void };

export function ProxyDialog({ proxy, proxies, busy, t, onClose, onSave, onImport }: Props) {
  const [mode, setMode] = useState<"single" | "batch">("single");
  const [displayName, setDisplayName] = useState("");
  const [protocol, setProtocol] = useState<PartnerProxyProtocol>(PARTNER_PROXY_PROTOCOL.SOCKS5H);
  const [host, setHost] = useState("");
  const [port, setPort] = useState("1080");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [expiresAt, setExpiresAt] = useState("");
  const [expiryWarnDays, setExpiryWarnDays] = useState("7");
  const [fallbackMode, setFallbackMode] = useState<SavePartnerProxyRequest["fallbackMode"]>(PARTNER_PROXY_FALLBACK_MODE.NONE);
  const [fallbackProxyId, setFallbackProxyId] = useState("");
  const [batchInput, setBatchInput] = useState("");
  const [autoProbe, setAutoProbe] = useState(true);
  useEffect(() => {
    setMode("single");
    setDisplayName(proxy?.displayName ?? ""); setProtocol(proxy?.protocol ?? PARTNER_PROXY_PROTOCOL.SOCKS5H);
    setHost(proxy?.host ?? ""); setPort(String(proxy?.port ?? 1080)); setUsername(proxy?.username ?? ""); setPassword("");
    setExpiresAt(proxy?.expiresAtUnix ? toLocalDateTimeValue(proxy.expiresAtUnix * 1000) : "");
    setExpiryWarnDays(String(proxy?.expiryWarnDays ?? 7));
    setFallbackMode(proxy?.fallbackMode ?? PARTNER_PROXY_FALLBACK_MODE.NONE); setFallbackProxyId(proxy?.fallbackProxyId ?? "");
  }, [proxy]);
  const parsedBatch = useMemo(() => parseProxyLines(batchInput, proxies), [batchInput, proxies]);
  if (proxy === undefined) return null;
  const managed = Boolean(proxy && isManagedMihomoProxy(proxy));
  const parsedPort = Number(port);
  const initialExpiresAt = proxy?.expiresAtUnix ? toLocalDateTimeValue(proxy.expiresAtUnix * 1000) : "";
  const keepingExistingExpiredDate = Boolean(
    proxy?.expiresAtUnix
    && proxy.expiresAtUnix * 1000 <= Date.now()
    && expiresAt === initialExpiresAt
  );
  const expiresAtUnix = parseLocalDateTime(expiresAt);
  const parsedExpiryWarnDays = Number(expiryWarnDays);
  const selectedExpiryPreset = expiryPreset(expiresAtUnix);
  const passwordWillExist = Boolean(password) || Boolean(proxy?.passwordConfigured);
  const authValid = !passwordWillExist || Boolean(username.trim());
  const valid = Boolean(displayName.trim()) && Boolean(host.trim()) && Number.isInteger(parsedPort) && parsedPort > 0 && parsedPort <= 65535 && Number.isInteger(parsedExpiryWarnDays) && parsedExpiryWarnDays >= 0 && parsedExpiryWarnDays <= 365 && authValid && (fallbackMode === PARTNER_PROXY_FALLBACK_MODE.NONE || expiresAtUnix !== null) && (fallbackMode !== PARTNER_PROXY_FALLBACK_MODE.PROXY || Boolean(fallbackProxyId));
  return <Dialog open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
    <DialogContent className="max-w-2xl p-0" showCloseButton={false}>
      <div className="flex items-start justify-between border-b px-6 py-5">
        <div><DialogTitle>{proxy ? t("proxies:edit") : t("proxies:add")}</DialogTitle><DialogDescription className="mt-1">{mode === "batch" ? t("proxies:batchImportDescription") : t("proxies:dialogDescription")}</DialogDescription></div>
        <Button size="icon" variant="ghost" onClick={onClose} disabled={busy} aria-label={t("common:close")}><X /></Button>
      </div>
      {!proxy && onImport ? <div className="grid grid-cols-2 border-b bg-muted/10 p-1.5"><button type="button" aria-current={mode === "single" ? "page" : undefined} className={mode === "single" ? "flex h-10 items-center justify-center gap-2 rounded-md bg-background text-sm font-medium shadow-sm" : "flex h-10 items-center justify-center gap-2 rounded-md text-sm text-muted-foreground hover:bg-background/70 hover:text-foreground"} onClick={() => setMode("single")}><Network className="size-4" />{t("proxies:singleAdd")}</button><button type="button" aria-current={mode === "batch" ? "page" : undefined} className={mode === "batch" ? "flex h-10 items-center justify-center gap-2 rounded-md bg-background text-sm font-medium shadow-sm" : "flex h-10 items-center justify-center gap-2 rounded-md text-sm text-muted-foreground hover:bg-background/70 hover:text-foreground"} onClick={() => setMode("batch")}><FileUp className="size-4" />{t("proxies:batchAdd")}</button></div> : null}
      {mode === "single" || proxy ? <form onSubmit={(event) => { event.preventDefault(); if (!busy && valid) onSave({ proxyId: proxy?.proxyId, displayName: displayName.trim(), protocol, host: host.trim(), port: parsedPort, username: username.trim() || null, password: password || null, expiresAtUnix, expiryWarnDays: parsedExpiryWarnDays, fallbackMode, fallbackProxyId: fallbackMode === PARTNER_PROXY_FALLBACK_MODE.PROXY ? fallbackProxyId : null }); }}>
      <div className="grid gap-4 px-6 py-5 sm:grid-cols-2">
        <Field label={t("proxies:name")}><Input value={displayName} maxLength={128} onChange={(e) => setDisplayName(e.currentTarget.value)} /></Field>
        <Field label={t("proxies:protocol")}><Select value={protocol} disabled={managed} onValueChange={(value) => setProtocol(value as PartnerProxyProtocol)}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent>{PROXY_PROTOCOLS.map((value) => <SelectItem key={value} value={value}>{value.toUpperCase()}</SelectItem>)}</SelectContent></Select></Field>
        <Field label={t("proxies:host")}><Input value={host} readOnly={managed} placeholder="proxy.example.com" onChange={(e) => setHost(e.currentTarget.value)} /></Field>
        <Field label={t("proxies:port")}><Input type="text" inputMode="numeric" value={port} readOnly={managed} onChange={(e) => setPort(e.currentTarget.value.replace(/\D/g, ""))} /></Field>
        <Field label={t("proxies:username")} optional={managed ? undefined : t("proxies:optional")}><Input value={username} readOnly={managed} autoComplete="off" placeholder={t("proxies:optionalAuthPlaceholder")} onChange={(e) => setUsername(e.currentTarget.value)} /></Field>
        <Field label={t("proxies:password")} optional={managed ? undefined : t("proxies:optional")}><Input value={password} readOnly={managed} type="password" autoComplete="new-password" placeholder={proxy?.passwordConfigured ? t("proxies:passwordKeep") : t("proxies:optionalAuthPlaceholder")} aria-invalid={!authValid} onChange={(e) => setPassword(e.currentTarget.value)} /></Field>
        <p className={authValid ? "-mt-1 text-xs text-muted-foreground sm:col-span-2" : "-mt-1 text-xs text-destructive sm:col-span-2"}>{managed ? t("proxies:mihomo.managedEndpoint") : authValid ? t("proxies:optionalAuthDescription") : t("proxies:passwordRequiresUsername")}</p>
        <div className="grid gap-2 sm:col-span-2"><Label>{t("proxies:expiresAt")}</Label><div className="flex flex-wrap gap-1.5">{[7,30,90,180,365].map((days) => <Button key={days} type="button" size="sm" variant={selectedExpiryPreset === days ? "default" : "outline"} className="h-7 px-2 text-xs" aria-pressed={selectedExpiryPreset === days} onClick={() => setExpiresAt(toLocalDateTimeValue(Date.now() + days * 86_400_000))}>{t("proxies:expiryPresetDays", { days })}</Button>)}<Button type="button" size="sm" variant={selectedExpiryPreset === "never" ? "default" : "outline"} className="h-7 px-2 text-xs" aria-pressed={selectedExpiryPreset === "never"} onClick={() => { setExpiresAt(""); setFallbackMode(PARTNER_PROXY_FALLBACK_MODE.NONE); }}>{t("proxies:neverExpires")}</Button></div><Input type="datetime-local" value={expiresAt} min={keepingExistingExpiredDate ? undefined : toLocalDateTimeValue(Date.now())} onChange={(event) => setExpiresAt(event.currentTarget.value)} /></div>
        <Field label={t("proxies:expiryWarnDays")}><div className="relative"><Input className="pr-12" type="text" inputMode="numeric" value={expiryWarnDays} onChange={(event) => setExpiryWarnDays(event.currentTarget.value.replace(/\D/g, "").slice(0, 3))} /><span className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-xs text-muted-foreground">{t("proxies:days")}</span></div></Field>
        <Field label={t("proxies:fallbackMode")}><Select value={fallbackMode} onValueChange={(value) => setFallbackMode(value as SavePartnerProxyRequest["fallbackMode"])}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent><SelectItem value={PARTNER_PROXY_FALLBACK_MODE.NONE}>{t("proxies:fallbackNone")}</SelectItem><SelectItem value={PARTNER_PROXY_FALLBACK_MODE.DIRECT}>{t("proxies:fallbackDirect")}</SelectItem><SelectItem value={PARTNER_PROXY_FALLBACK_MODE.PROXY}>{t("proxies:fallbackProxy")}</SelectItem></SelectContent></Select></Field>
        {fallbackMode === PARTNER_PROXY_FALLBACK_MODE.PROXY ? <div className="sm:col-span-2"><Field label={t("proxies:backupProxy")}><Select value={fallbackProxyId} onValueChange={setFallbackProxyId}><SelectTrigger><SelectValue placeholder={t("proxies:selectBackupProxy")} /></SelectTrigger><SelectContent>{proxies.filter((item) => item.enabled && item.proxyId !== proxy?.proxyId).map((item) => <SelectItem key={item.proxyId} value={item.proxyId}>{item.displayName} · {item.protocol.toUpperCase()} · {item.host}:{item.port}</SelectItem>)}</SelectContent></Select></Field></div> : null}
      </div>
      <div className="flex justify-end gap-2 border-t bg-muted/20 px-6 py-4"><Button type="button" variant="outline" onClick={onClose} disabled={busy}>{t("common:cancel")}</Button><Button type="submit" disabled={busy || !valid}>{t("common:save")}</Button></div>
      </form> : <div>
        <div className="space-y-3 px-6 py-5">
          <Textarea className="min-h-56 resize-y font-mono text-xs leading-6" value={batchInput} placeholder={t("proxies:batchImportPlaceholder")} onChange={(event) => setBatchInput(event.currentTarget.value)} />
          <div className="flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
            <span>{t("proxies:batchImportValid", { count: parsedBatch.requests.length })}</span>
            <span>{t("proxies:batchImportInvalid", { count: parsedBatch.invalid })}</span>
            <span>{t("proxies:batchImportDuplicate", { count: parsedBatch.duplicates })}</span>
          </div>
          <label className="flex items-center gap-2 text-sm"><Checkbox checked={autoProbe} onCheckedChange={(checked) => setAutoProbe(checked === true)} />{t("proxies:autoProbeAfterImport")}</label>
        </div>
        <div className="flex justify-end gap-2 border-t bg-muted/20 px-6 py-4"><Button variant="outline" onClick={onClose} disabled={busy}>{t("common:cancel")}</Button><Button disabled={busy || parsedBatch.total === 0} onClick={() => onImport?.(batchInput.split(/\r?\n/), autoProbe)}><FileUp />{t("proxies:importCount", { count: parsedBatch.total })}</Button></div>
      </div>}
    </DialogContent>
  </Dialog>;
}

function Field({ label, optional, children }: { label: string; optional?: string; children: React.ReactNode }) { return <div className="grid gap-2"><Label>{label}{optional ? <span className="ml-1 font-normal text-muted-foreground">({optional})</span> : null}</Label>{children}</div>; }

function toLocalDateTimeValue(timestampMs: number) {
  const date = new Date(timestampMs);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function parseLocalDateTime(value: string) {
  if (!value) return null;
  const timestampMs = new Date(value).getTime();
  return Number.isFinite(timestampMs) ? Math.floor(timestampMs / 1_000) : null;
}

function expiryPreset(expiresAtUnix: number | null): number | "never" | null {
  if (expiresAtUnix === null) return "never";
  const remainingDays = (expiresAtUnix * 1_000 - Date.now()) / 86_400_000;
  return [7, 30, 90, 180, 365].find((days) => Math.abs(remainingDays - days) < 1 / 1_440) ?? null;
}

function parseProxyLines(input: string, existingProxies: PartnerProxyView[]) {
  const requests: SavePartnerProxyRequest[] = [];
  const seen = new Set(existingProxies.map((proxy) => proxyKey(proxy.protocol, proxy.host, proxy.port, proxy.username ?? "")));
  let invalid = 0;
  let duplicates = 0;
  let total = 0;
  for (const rawLine of input.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    total += 1;
    try {
      const url = new URL(line.includes("://") ? line : `http://${line}`);
      const protocol = url.protocol.slice(0, -1).toLowerCase() as PartnerProxyProtocol;
      const port = Number(url.port || defaultPort(protocol));
      if (!PROXY_PROTOCOLS.includes(protocol) || !url.hostname || /\s/.test(url.hostname) || (!url.hostname.includes('.') && url.hostname !== 'localhost' && !url.hostname.includes(':')) || !Number.isInteger(port) || port < 1 || port > 65535) throw new Error("invalid proxy");
      const username = decodeURIComponent(url.username || "");
      const key = proxyKey(protocol, url.hostname, port, username);
      if (seen.has(key)) { duplicates += 1; continue; }
      seen.add(key);
      requests.push({ displayName: `${url.hostname}:${port}`, protocol, host: url.hostname, port, username: username || null, password: decodeURIComponent(url.password || "") || null, expiresAtUnix: null, expiryWarnDays: 7, fallbackMode: PARTNER_PROXY_FALLBACK_MODE.NONE, fallbackProxyId: null });
    } catch { invalid += 1; }
  }
  return { requests, invalid, duplicates, total };
}

function proxyKey(protocol: PartnerProxyProtocol, host: string, port: number, username: string) {
  return `${protocol}|${host.toLowerCase()}|${port}|${username}`;
}

function defaultPort(protocol: PartnerProxyProtocol) {
  return protocol === PARTNER_PROXY_PROTOCOL.HTTPS ? 443 : protocol === PARTNER_PROXY_PROTOCOL.HTTP ? 80 : 1080;
}
