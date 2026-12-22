import { useEffect, useState } from "react";
import { getUploadWorkers, type UploadWorker } from "../../api";
import { Label } from "../../components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui/select";
import { displayApiErrorMessage } from "../../domain/partner-web-errors";
import type { Translate } from "../../domain/llm-provider";

export function UploadWorkerSelect({ value, onChange, disabled, t }: {
  value: string | null; onChange: (value: string | null) => void; disabled: boolean; t: Translate;
}) {
  const [workers, setWorkers] = useState<UploadWorker[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    let active = true;
    void getUploadWorkers().then(items => { if (active) setWorkers(items); })
      .catch(cause => { if (active) setError(displayApiErrorMessage(cause)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [t]);
  return <div className="min-w-0 space-y-2">
    <Label>{t("upload:targetWorker")}</Label>
    <Select value={value ?? undefined} onValueChange={onChange} disabled={disabled || loading}>
      <SelectTrigger aria-label={t("upload:targetWorker")}><SelectValue placeholder={t("upload:workerSelect")} /></SelectTrigger>
      <SelectContent>
        {workers.map((worker, index) => <SelectItem key={worker.workerName} value={worker.workerName} disabled={!worker.available}>
          {t("upload:workerLabel", { number: index + 1 })} · {t(worker.available ? "upload:workerAvailable" : "upload:workerUnavailable")}
        </SelectItem>)}
      </SelectContent>
    </Select>
    {error ? <p className="break-words text-xs text-destructive">{error}</p> : null}
  </div>;
}
