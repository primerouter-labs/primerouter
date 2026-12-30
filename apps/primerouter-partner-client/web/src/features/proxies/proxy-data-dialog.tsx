import { useEffect, useRef, useState } from "react";
import { AlertTriangle, FileJson, FileUp, X } from "lucide-react";
import type { PartnerProxyDataFile } from "../../api";
import { browserError, PartnerWebApiError } from "../../api";
import { PartnerWebErrorCode } from "../../constants/error-codes";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../../components/ui/dialog";
import { readClashNodes } from "./clash-import";
import { Input } from "../../components/ui/input";
import type { Translate } from "../../domain/llm-provider";

type Props = {
  open: boolean;
  busy: boolean;
  t: Translate;
  onClose: () => void;
  onImport: (data: PartnerProxyDataFile) => void;
};

export function ProxyDataDialog({ open, busy, t, onClose, onImport }: Props) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [fileName, setFileName] = useState("");
  const [data, setData] = useState<PartnerProxyDataFile | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (open) {
      setFileName("");
      setData(null);
      setError(null);
      if (inputRef.current) inputRef.current.value = "";
    }
  }, [open]);
  const [nodes, setNodes] = useState<ReturnType<typeof readClashNodes> | null>(null);
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState(new Set<string>());
  const [protocol, setProtocol] = useState("");
  useEffect(() => {
    if (!open) setNodes(null);
  }, [open]);
  if (!open) return null;
  const visible = nodes?.filter(
    (row) =>
      (!protocol || row.type === protocol) &&
      [row.name, row.type, row.proxy?.host].some((field) => field?.toLowerCase().includes(query.trim().toLowerCase())),
  );
  const ids = visible?.flatMap((row) => (row.proxy ? [row.proxy.proxyId] : [])) ?? [];
  const all = ids.length > 0 && ids.every((id) => chosen.has(id));
  function toggle(list: string[], on: boolean) {
    setChosen((prev) => {
      const next = new Set(prev);
      for (const id of list)
        if (on) next.add(id);
        else next.delete(id);
      return next;
    });
  }
  const selection = nodes
    ? {
        version: 1,
        exportedAtUnix: Math.floor(Date.now() / 1000),
        proxies: nodes.flatMap((row) => (row.proxy && chosen.has(row.proxy.proxyId) ? [row.proxy] : [])),
      }
    : data;

  async function readFile(file: File | undefined) {
    setData(null);
    setError(null);
    setFileName(file?.name ?? "");
    setNodes(null);
    setChosen(new Set());
    setQuery("");
    setProtocol("");
    if (!file) return;
    try {
      if (/\.ya?ml$/i.test(file.name)) {
        const parsed = readClashNodes(await file.text());
        setNodes(parsed);
        return;
      }
      const parsed = JSON.parse(await file.text()) as Partial<PartnerProxyDataFile>;
      if (parsed.version !== 1 || !Array.isArray(parsed.proxies)) {
        throw browserError(PartnerWebErrorCode.PARTNER_WEB_PROXY_DATA_INVALID);
      }
      setData(parsed as PartnerProxyDataFile);
    } catch (cause) {
      setError(
        displayApiErrorMessage(
          cause instanceof PartnerWebApiError ? cause : browserError(PartnerWebErrorCode.PARTNER_WEB_PROXY_DATA_INVALID, {}, { cause }),
        ),
      );
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next && !busy) onClose();
      }}
    >
      <DialogContent className="max-w-xl p-0" showCloseButton={false}>
        <div className="flex items-start justify-between gap-4 border-b px-6 py-5">
          <div>
            <DialogTitle>{t("proxies:dataImportTitle")}</DialogTitle>
            <DialogDescription className="mt-1">{t("proxies:dataImportDescription")}</DialogDescription>
          </div>
          <Button size="icon" variant="ghost" onClick={onClose} disabled={busy} aria-label={t("common:close")}>
            <X />
          </Button>
        </div>
        <div className="max-h-[64vh] space-y-4 overflow-y-auto px-6 py-5">
          <div className="flex gap-2 rounded-md border border-amber-300/70 bg-amber-50 px-3 py-2.5 text-xs leading-5 text-amber-900 dark:border-amber-800 dark:bg-amber-950/30 dark:text-amber-200">
            <AlertTriangle className="mt-0.5 size-4 shrink-0" />
            {t("proxies:dataSensitiveWarning")}
          </div>
          <button
            type="button"
            className="flex w-full items-center justify-between gap-4 rounded-md border border-dashed px-4 py-4 text-left hover:bg-muted/30"
            onClick={() => inputRef.current?.click()}
          >
            <span className="flex min-w-0 items-center gap-3">
              <FileJson className="size-5 shrink-0 text-muted-foreground" />
              <span className="min-w-0">
                <span className="block truncate text-sm font-medium">{fileName || t("proxies:chooseDataFile")}</span>
                <span className="mt-0.5 block text-xs text-muted-foreground">JSON · Clash / Mihomo YAML</span>
              </span>
            </span>
            <span className="shrink-0 text-xs font-medium text-primary">{t("proxies:chooseFile")}</span>
          </button>
          <input
            ref={inputRef}
            type="file"
            accept="application/json,.json,.yml,.yaml"
            className="hidden"
            onChange={(event) => void readFile(event.currentTarget.files?.[0])}
          />
          {nodes && (
            <>
              <div className="flex gap-2">
                <Input
                  type="search"
                  value={query}
                  placeholder={t("proxies:nodeFilter")}
                  onChange={(e) => setQuery(e.target.value)}
                />
                <select
                  className="rounded-md border bg-background px-2 text-sm"
                  value={protocol}
                  aria-label={t("proxies:allProtocols")}
                  onChange={(e) => setProtocol(e.target.value)}
                >
                  <option value="">{t("proxies:allProtocols")}</option>
                  {[...new Set(nodes.map((n) => n.type))].filter(Boolean).map((type) => (
                    <option key={type}>{type}</option>
                  ))}
                </select>
              </div>
              <div className="rounded-lg border text-sm">
                <label className="flex items-center gap-3 border-b bg-muted/40 px-3 py-2">
                  <input
                    type="checkbox"
                    checked={all}
                    disabled={!ids.length}
                    onChange={(e) => toggle(ids, e.target.checked)}
                  />
                  {t("proxies:matching", { count: ids.length })}
                </label>
                <div className="max-h-56 divide-y overflow-auto">
                  {visible?.map(({ proxy, name, type, issue }, i) => (
                    <label key={i} className="flex items-center gap-3 px-3 py-2 hover:bg-muted/30">
                      <input
                        type="checkbox"
                        disabled={!proxy}
                        checked={!!proxy && chosen.has(proxy.proxyId)}
                        onChange={(e) => proxy && toggle([proxy.proxyId], e.target.checked)}
                      />
                      <span className="min-w-0 flex-1 break-all">
                        {name}
                        <span className="block text-xs text-muted-foreground">
                          {type}
                          {proxy && " · " + proxy.host + ":" + proxy.port}
                        </span>
                      </span>
                      {issue && <span className="text-xs text-muted-foreground">{t(`proxies:nodeIssue.${issue}`)}</span>}
                    </label>
                  ))}
                  {!visible?.length && <p className="p-4 text-muted-foreground">{t("proxies:noNodes")}</p>}
                </div>
              </div>
              <p className="text-xs text-muted-foreground">{t("proxies:selectedNodes", { count: chosen.size })}</p>
            </>
          )}
          {data ? (
            <div className="rounded-md bg-muted/40 px-3 py-2 text-sm">
              {t("proxies:dataImportPreview", { count: data.proxies.length })}
            </div>
          ) : null}
          {error ? <div className="text-sm text-destructive">{error}</div> : null}
        </div>
        <div className="flex justify-end gap-2 border-t bg-muted/20 px-6 py-4">
          <Button variant="outline" onClick={onClose} disabled={busy}>
            {t("common:cancel")}
          </Button>
          <Button disabled={busy || !selection?.proxies.length} onClick={() => selection && onImport(selection)}>
            <FileUp />
            {t("proxies:dataImportConfirm")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
