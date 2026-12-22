import { type ChangeEvent, type DragEvent, useId, useMemo } from "react";
import { Database, FileJson, Loader2, UploadCloud, X } from "lucide-react";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "../../components/ui/dialog";
import { Label } from "../../components/ui/label";
import { Textarea } from "../../components/ui/textarea";
import type { LlmProviderChannelTreeView } from "../../api";
import { parseCredentialImport } from "../../domain/credential-parser";
import type { Translate } from "../../domain/llm-provider";
import { channelAllowedOutboundDomains, normalizeDomainList, presetDomainsForProvider } from "../../domain/outbound-domains";
import type { CredentialPreviewState } from "./account-composer";

import { AccountEgressFields, needsProxy, type EgressFields } from "./account-egress-fields";
import { OutboundDomainNotice } from "./outbound-domain-notice";

type AccountFileImportDialogProps = EgressFields & {
  t: Translate;
  busy: boolean;
  authenticated: boolean;
  providerChannels: LlmProviderChannelTreeView[];
  jsonText: string;
  fileName: string;
  credentialPreview: CredentialPreviewState;
  onClose: () => void;
  onJsonTextChange: (value: string) => void;
  onFileNameChange: (value: string) => void;
  onSaveLocal: () => void;
  onSaveAndUpload: () => void;
};

export function AccountFileImportDialog({
  t,
  busy,
  authenticated,
  providerChannels,
  jsonText,
  fileName,
  credentialPreview,
  onClose,
  onJsonTextChange,
  onFileNameChange,
  egress,
  onEgressChange,
  onSaveLocal,
  onSaveAndUpload
}: AccountFileImportDialogProps) {
  const fileInputId = useId();
  const textareaId = useId();
  const canSave = !needsProxy(egress) && Boolean(jsonText.trim() && credentialPreview.count > 0 && !credentialPreview.error);
  const previewDomains = useMemo(() => {
    if (!jsonText.trim() || credentialPreview.error || credentialPreview.count <= 0) return [];
    try {
      const requests = parseCredentialImport(jsonText, t);
      const domains: string[] = [];
      for (const req of requests) {
        const provider = providerChannels.find(
          (entry) => entry.llmProviderCode.trim().toLowerCase() === (req.llmProviderCode ?? "").trim().toLowerCase()
        );
        const matching = provider?.channels.filter(
          (channel) =>
            (!req.channelId || channel.channelId === req.channelId) &&
            (!req.channelCode || channel.channelCode === req.channelCode) &&
            (!req.authMode || channel.credentialAuthModes.includes(req.authMode))
        ) ?? [];
        if (matching.length > 0) {
          for (const channel of matching) {
            domains.push(...channelAllowedOutboundDomains(channel));
          }
        } else if (req.llmProviderCode) {
          domains.push(...presetDomainsForProvider(req.llmProviderCode));
        }
      }
      return normalizeDomainList(domains);
    } catch {
      return [];
    }
  }, [jsonText, credentialPreview.count, credentialPreview.error, providerChannels, t]);

  async function readFiles(files: File[]) {
    if (!files.length) {
      return;
    }
    onFileNameChange(files.map((file) => file.name).join(", "));
    const contents = await Promise.all(files.map((file) => file.text()));
    onJsonTextChange(contents.length === 1 ? contents[0] : `[${contents.join(",")}]`);
  }

  async function readFile(event: ChangeEvent<HTMLInputElement>) {
    const input = event.currentTarget;
    await readFiles(Array.from(input.files ?? []));
    input.value = "";
  }

  async function dropFiles(event: DragEvent<HTMLLabelElement>) {
    event.preventDefault();
    await readFiles(
      Array.from(event.dataTransfer.files).filter((file) => /\.(json|txt)$/i.test(file.name))
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        className="flex max-h-[calc(100dvh-2rem)] w-[calc(100%-2rem)] max-w-2xl flex-col p-0"
        showCloseButton={false}
        onEscapeKeyDown={(event) => {
          if (busy) event.preventDefault();
        }}
        onPointerDownOutside={(event) => {
          if (busy) event.preventDefault();
        }}
      >
        <div className="flex min-h-16 shrink-0 items-center justify-between gap-3 border-b border-border/70 px-5 py-4 sm:px-6">
          <div className="min-w-0">
            <DialogTitle>{t("upload:fileImport")}</DialogTitle>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">{t("upload:fileImportDescription")}</p>
          </div>
          <Button size="icon" variant="ghost" aria-label={t("common:close")} onClick={onClose} disabled={busy}>
            <X className="size-4" />
          </Button>
        </div>

        <div className="grid min-h-0 flex-1 gap-4 overflow-y-auto p-5 sm:p-6">
          <label
            htmlFor={fileInputId}
            className="flex min-h-28 cursor-pointer items-center justify-between gap-4 rounded-md border border-dashed border-border bg-muted/25 px-5 py-4 transition-colors hover:border-primary/55 hover:bg-muted/40"
            onDragOver={(event) => event.preventDefault()}
            onDrop={(event) => void dropFiles(event)}
          >
            <span className="flex min-w-0 items-center gap-3">
              <span className="flex size-10 shrink-0 items-center justify-center rounded-md border bg-background text-muted-foreground">
                <FileJson className="size-5" />
              </span>
              <span className="min-w-0">
                <span className="block truncate text-sm font-medium text-foreground">
                  {fileName || t("upload:chooseImportFile")}
                </span>
                <span className="mt-1 block text-xs text-muted-foreground">
                  {t("upload:importFileFormats")}
                </span>
              </span>
            </span>
            <span className="shrink-0 rounded-md border bg-background px-3 py-2 text-xs font-medium text-foreground">
              {t("upload:chooseFile")}
            </span>
            <input
              id={fileInputId}
              className="sr-only"
              type="file"
              accept="application/json,.json,.txt"
              multiple
              onChange={readFile}
            />
          </label>

          <div className="grid content-start gap-1.5">
            <Label htmlFor={textareaId}>{t("upload:fileImportPaste")}</Label>
            <Textarea
              id={textareaId}
              className="min-h-36 resize-y font-mono text-xs"
              spellCheck={false}
              placeholder={t("upload:fileImportPastePlaceholder")}
              value={jsonText}
              onChange={(event) => {
                onFileNameChange("");
                onJsonTextChange(event.target.value);
              }}
            />
          </div>

          <AccountEgressFields egress={egress} onEgressChange={onEgressChange} t={t} busy={busy}/>
          <p className="text-xs text-muted-foreground">{t("accounts:batchExit")}</p>
          {credentialPreview.error ? (
            <div className="rounded-md border border-destructive/30 bg-destructive/10 px-3 py-2 text-xs leading-5 text-destructive">
              {credentialPreview.error}
            </div>
          ) : credentialPreview.count > 0 ? (
            <div className="grid gap-2.5 rounded-md border border-border/80 bg-muted/30 p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-foreground">
                  {t("accounts:importPreview")}
                </span>
                <Badge tone="neutral">
                  {t("accounts:previewAccountCount", { count: credentialPreview.count })}
                </Badge>
              </div>
              <ul className="grid gap-1.5">
                {credentialPreview.items.map((item) => (
                  <li
                    key={item.key}
                    className="flex items-center justify-between gap-3 rounded-sm bg-background/80 px-2.5 py-1.5 text-xs"
                  >
                    <span className="min-w-0 truncate font-medium text-foreground">
                      {item.displayName}
                    </span>
                    <span className="shrink-0 text-muted-foreground">
                      {item.kind}
                    </span>
                  </li>
                ))}
              </ul>
              {credentialPreview.count > credentialPreview.items.length ? (
                <p className="text-xs text-muted-foreground">
                  {t("accounts:previewMoreAccounts", {
                    count: credentialPreview.count - credentialPreview.items.length
                  })}
                </p>
              ) : null}
              <OutboundDomainNotice domains={previewDomains} t={t} compact />
            </div>
          ) : null}
        </div>

        <div className="flex shrink-0 flex-col-reverse gap-2 border-t border-border/70 bg-muted/20 px-5 py-4 sm:flex-row sm:justify-end sm:px-6">
          <Button variant="outline" onClick={onClose} disabled={busy}>
            {t("common:cancel")}
          </Button>
          <Button variant="outline" onClick={onSaveLocal} disabled={busy || !canSave}>
            <Database className="size-4" />
            {t("upload:saveLocal")}
          </Button>
          <Button onClick={onSaveAndUpload} disabled={busy || !canSave || !authenticated}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <UploadCloud className="size-4" />}
            {t("upload:saveAndUpload")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
