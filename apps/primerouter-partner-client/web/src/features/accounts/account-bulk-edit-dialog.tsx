import { useState } from "react";
import { DoorOpen, Loader2, Network } from "lucide-react";
import type { PartnerPrivateSpaceView, PartnerProxyView } from "../../api";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Checkbox } from "../../components/ui/checkbox";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "../../components/ui/dialog";
import { Label } from "../../components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "../../components/ui/select";
import { Switch } from "../../components/ui/switch";
import { AccountEgressModeSelect } from "./account-egress-mode-select";
import type { AccountEgressSource } from "../../api";
import { ACCOUNT_EGRESS_SOURCE, PRIVATE_SPACE_STATUS } from "../../constants/domain";
import type { Translate } from "../../domain/llm-provider";
import { isFailClosedProxy } from "../../domain/proxy-runtime";

export type AccountBulkEditSettings = {
  routingEnabled?: boolean;
  publicRouteEnabled?: boolean;
  privateSpaceIds?: string[];
  proxyId?: string | null;
  egressSource?: AccountEgressSource;
};

type AccountBulkEditDialogProps = {
  open: boolean;
  selectedCount: number;
  routingEditableCount: number;
  privateSpaceConfigurableCount: number;
  egressConfigurableCount: number;
  localLoginSelected: boolean;
  privateSpaces: PartnerPrivateSpaceView[];
  proxies: PartnerProxyView[];
  busy: boolean;
  t: Translate;
  onClose: () => void;
  onSave: (settings: AccountBulkEditSettings) => void;
};

export function AccountBulkEditDialog(props: AccountBulkEditDialogProps) {
  if (!props.open) {
    return null;
  }
  return <AccountBulkEditDialogContent {...props} />;
}

function AccountBulkEditDialogContent({
  selectedCount,
  routingEditableCount,
  privateSpaceConfigurableCount,
  egressConfigurableCount,
  localLoginSelected,
  privateSpaces,
  proxies,
  busy,
  t,
  onClose,
  onSave
}: AccountBulkEditDialogProps) {
  const [applyRouting, setApplyRouting] = useState(false);
  const [routingEnabled, setRoutingEnabled] = useState(true);
  const [applyOfficialMarket, setApplyOfficialMarket] = useState(false);
  const [publicRouteEnabled, setPublicRouteEnabled] = useState(true);
  const [applyPrivateSpaces, setApplyPrivateSpaces] = useState(false);
  const [privateSpaceIds, setPrivateSpaceIds] = useState<Set<string>>(new Set());
  const [applyProxy, setApplyProxy] = useState(false);
  const [egressSource, setEgressSource] = useState<AccountEgressSource>(ACCOUNT_EGRESS_SOURCE.PARTNER_CLIENT);
  const [proxyId, setProxyId] = useState("direct");
  const activePrivateSpaces = privateSpaces.filter((space) => space.status === PRIVATE_SPACE_STATUS.ACTIVE);
  const selectableProxies = proxies.filter(
    (proxy) => proxy.enabled && (!proxy.expiresAtUnix || proxy.expiresAtUnix > Date.now() / 1_000)
      && (!localLoginSelected || isFailClosedProxy(proxy.proxyId, proxies))
  );
  const hasChanges = applyRouting || applyOfficialMarket || applyPrivateSpaces || applyProxy;

  function togglePrivateSpace(id: string, checked: boolean) {
    setPrivateSpaceIds((current) => {
      const next = new Set(current);
      if (checked) next.add(id);
      else next.delete(id);
      return next;
    });
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent
        className="flex max-w-3xl flex-col p-0"
        closeLabel={t("common:close")}
        onEscapeKeyDown={(event) => busy && event.preventDefault()}
        onPointerDownOutside={(event) => busy && event.preventDefault()}
      >
        <DialogHeader className="border-b border-border/70 px-6 py-5 pr-14">
          <DialogTitle>{t("accounts:bulkEditTitle")}</DialogTitle>
          <DialogDescription>
            {t("accounts:bulkEditDescription", { selected: selectedCount })}
          </DialogDescription>
        </DialogHeader>

        <div className="min-h-0 overflow-y-auto">
          <BulkBooleanSetting
            id="bulk-routing"
            checked={applyRouting}
            value={routingEnabled}
            title={t("accounts:routingEnabled")}
            description={t("accounts:routingMinimumOnlineWarning")}
            disabled={busy || routingEditableCount === 0}
            onCheckedChange={setApplyRouting}
            onValueChange={setRoutingEnabled}
          />
          <BulkBooleanSetting
            id="bulk-official-market"
            checked={applyOfficialMarket}
            value={publicRouteEnabled}
            title={t("accounts:officialMarket")}
            description={t("accounts:bulkOfficialMarketDescription", { count: routingEditableCount })}
            disabled={busy || routingEditableCount === 0}
            onCheckedChange={setApplyOfficialMarket}
            onValueChange={setPublicRouteEnabled}
          />

          <section className="border-b border-border/70 px-6 py-5">
            <div className="flex items-start gap-3">
              <Checkbox
                id="bulk-private-spaces"
                className="mt-0.5"
                checked={applyPrivateSpaces}
                disabled={busy || privateSpaceConfigurableCount === 0}
                onCheckedChange={(checked) => setApplyPrivateSpaces(checked === true)}
              />
              <div className="min-w-0 flex-1">
                <Label htmlFor="bulk-private-spaces" className="cursor-pointer text-sm font-medium">
                  {t("accounts:privateSpaces")}
                </Label>
                <p className="mt-1 text-xs leading-5 text-muted-foreground">
                  {t("accounts:bulkPrivateSpacesDescription", {
                    count: privateSpaceConfigurableCount
                  })}
                </p>
                {applyPrivateSpaces ? (
                  activePrivateSpaces.length ? (
                    <div className="mt-4 grid gap-2 sm:grid-cols-2">
                      {activePrivateSpaces.map((space) => (
                        <label
                          key={space.id}
                          className="flex min-w-0 cursor-pointer items-center gap-3 rounded-md border border-border/70 px-3 py-2.5 hover:bg-muted/30"
                        >
                          <Checkbox
                            checked={privateSpaceIds.has(space.id)}
                            disabled={busy}
                            onCheckedChange={(checked) => togglePrivateSpace(space.id, checked === true)}
                          />
                          <span className="min-w-0 flex-1">
                            <span className="block truncate text-sm font-medium">{space.name}</span>
                            <span className="block truncate font-mono text-xs text-muted-foreground">{space.code}</span>
                          </span>
                        </label>
                      ))}
                    </div>
                  ) : (
                    <div className="mt-4 flex items-center gap-2 rounded-md border border-dashed px-3 py-3 text-sm text-muted-foreground">
                      <DoorOpen className="size-4" />
                      {t("accounts:noOwnedPrivateSpaces")}
                    </div>
                  )
                ) : null}
              </div>
            </div>
          </section>

          <section className="px-6 py-5">
            <div className="flex items-start gap-3">
              <Checkbox
                id="bulk-proxy"
                className="mt-0.5"
                checked={applyProxy}
                disabled={busy || egressConfigurableCount === 0}
                onCheckedChange={(checked) => setApplyProxy(checked === true)}
              />
              <div className="min-w-0 flex-1">
                <Label htmlFor="bulk-proxy" className="cursor-pointer text-sm font-medium">
                  {t("accounts:egressMode")}
                </Label>
                <p className="mt-1 text-xs leading-5 text-muted-foreground">
                  {t("accounts:bulkProxyDescription", { count: egressConfigurableCount })}
                </p>
                {applyProxy ? (
                  <div className="grid gap-2">
                  <AccountEgressModeSelect value={egressSource} onChange={setEgressSource} disabled={busy} allowWorker={!localLoginSelected} t={t} />
                  <Select value={proxyId} onValueChange={setProxyId} disabled={busy || egressSource !== ACCOUNT_EGRESS_SOURCE.PROXY}>
                    <SelectTrigger className="mt-4 max-w-xl">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="direct">
                        <span className="flex items-center gap-2"><Network className="size-4" />{t("accounts:noProxy")}</span>
                      </SelectItem>
                      {selectableProxies.map((proxy) => (
                        <SelectItem key={proxy.proxyId} value={proxy.proxyId}>
                          <span className="flex min-w-0 items-center gap-2">
                            <span className="truncate">{proxy.displayName}</span>
                            <Badge tone="neutral">{proxy.protocol.toUpperCase()}</Badge>
                          </span>
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  </div>
                ) : null}
              </div>
            </div>
          </section>
        </div>

        <DialogFooter className="border-t border-border/70 bg-muted/20 px-6 py-4">
          <DialogClose asChild><Button variant="outline" disabled={busy}>{t("common:cancel")}</Button></DialogClose>
          <Button
            disabled={busy || !hasChanges || (applyProxy && egressSource === ACCOUNT_EGRESS_SOURCE.PROXY && proxyId === "direct")}
            onClick={() => onSave({
              routingEnabled: applyRouting ? routingEnabled : undefined,
              publicRouteEnabled: applyOfficialMarket ? publicRouteEnabled : undefined,
              privateSpaceIds: applyPrivateSpaces ? Array.from(privateSpaceIds) : undefined,
              egressSource: applyProxy ? egressSource : undefined,
              proxyId: applyProxy ? (egressSource !== ACCOUNT_EGRESS_SOURCE.PROXY || proxyId === "direct" ? null : proxyId) : undefined
            })}
          >
            {busy ? <Loader2 className="size-4 animate-spin" /> : null}
            {t("accounts:applyBulkChanges")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function BulkBooleanSetting({
  id,
  checked,
  value,
  title,
  description,
  disabled,
  onCheckedChange,
  onValueChange
}: {
  id: string;
  checked: boolean;
  value: boolean;
  title: string;
  description: string;
  disabled: boolean;
  onCheckedChange: (checked: boolean) => void;
  onValueChange: (checked: boolean) => void;
}) {
  return (
    <section className="border-b border-border/70 px-6 py-5">
      <div className="flex items-start gap-3">
        <Checkbox
          id={id}
          className="mt-0.5"
          checked={checked}
          disabled={disabled}
          onCheckedChange={(next) => onCheckedChange(next === true)}
        />
        <div className="min-w-0 flex-1">
          <div className="flex items-start justify-between gap-4">
            <div className="min-w-0">
              <Label htmlFor={id} className="cursor-pointer text-sm font-medium">{title}</Label>
              <p className="mt-1 text-xs leading-5 text-muted-foreground">{description}</p>
            </div>
            <Switch checked={value} disabled={disabled || !checked} onCheckedChange={onValueChange} />
          </div>
        </div>
      </div>
    </section>
  );
}
