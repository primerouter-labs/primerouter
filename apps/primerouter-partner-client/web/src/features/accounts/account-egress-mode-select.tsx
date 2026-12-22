import { Laptop, Network, Server } from "lucide-react";
import type { AccountEgressSource } from "../../api";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import type { Translate } from "../../domain/llm-provider";

export function AccountEgressModeSelect({ value, onChange, disabled, allowWorker = true, t }: {
  value: AccountEgressSource | null;
  onChange: (value: AccountEgressSource) => void;
  disabled?: boolean;
  allowWorker?: boolean;
  t: Translate;
}) {
  return <Select value={value ?? ""} onValueChange={(next) => onChange(next as AccountEgressSource)} disabled={disabled}>
    <SelectTrigger aria-label={t("accounts:egressMode")}><SelectValue placeholder={t("accounts:egressModeRequired")} /></SelectTrigger>
    <SelectContent>
      <SelectItem value="PARTNER_CLIENT"><span className="flex items-center gap-2"><Laptop className="size-4" />{t("accounts:egressModePartner")}</span></SelectItem>
      {allowWorker && <SelectItem value="ATTESTED_WORKER"><span className="flex items-center gap-2"><Server className="size-4" />{t("accounts:egressModeWorker")}</span></SelectItem>}
      <SelectItem value="PROXY"><span className="flex items-center gap-2"><Network className="size-4" />{t("accounts:egressModeProxy")}</span></SelectItem>
    </SelectContent>
  </Select>;
}
