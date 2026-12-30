import { ChevronDown, Gauge, Loader2, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "../../components/ui/dropdown-menu";
import { getSpeedModes, saveSpeedModes } from "../../shared/api/client";
import { clientErrorPresentation } from "../../shared/api/errors";
import type { ModelSpeedModes } from "../../shared/api/types";
import { PROVIDER_CODE, SERVICE_TIER } from "../../shared/constants/domain";

const families = [
  { author: PROVIDER_CODE.OPENAI, name: "GPT", modes: [null, SERVICE_TIER.STANDARD, SERVICE_TIER.FAST, SERVICE_TIER.ULTRAFAST] },
  { author: PROVIDER_CODE.ANTHROPIC, name: "Claude", modes: [null, SERVICE_TIER.STANDARD, SERVICE_TIER.FAST] },
] as const;
const ACCELERATED_TIERS: readonly string[] = [SERVICE_TIER.FAST, SERVICE_TIER.ULTRAFAST];

export function ModelSpeedSettings({ allowedSpeeds }: { allowedSpeeds?: Record<string, string[]> }) {
  const { t } = useTranslation("app", { keyPrefix: "agentProviders" });
  const [modes, setModes] = useState<ModelSpeedModes>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();

  useEffect(() => {
    let active = true;
    getSpeedModes()
      .then(result => { if (active) setModes(result); })
      .catch(cause => { if (active) setError(clientErrorPresentation(cause).title); });
    return () => { active = false; };
  }, []);

  async function change(next: ModelSpeedModes) {
    setSaving(true);
    setError(undefined);
    try {
      setModes(await saveSpeedModes(next));
    } catch (cause) {
      setError(clientErrorPresentation(cause).title);
    } finally {
      setSaving(false);
    }
  }

  const label = (mode: ModelSpeedModes[keyof ModelSpeedModes]) => t("speedModes." + (mode ?? "request"));
  const summary = modes ? families.map(({ name, author }) => name + " " + label(modes[author])).join(", ") : "";
  const loading = !modes && !error;
  const allowed = (author: keyof ModelSpeedModes, mode: string | null) =>
    mode == null || mode === SERVICE_TIER.STANDARD || !allowedSpeeds || allowedSpeeds[author]?.includes(mode);
  const restricted = modes && families.some(({ author }) => !allowed(author, modes[author]));
  const accelerated = modes && families.some(({ author }) => ACCELERATED_TIERS.includes(modes[author] ?? ""));

  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          aria-label={[t("modelSpeed"), summary, error].filter(Boolean).join(", ")}
          aria-busy={loading || saving}
          data-accelerated={accelerated}
          className="group data-[accelerated=true]:border-primary/60 data-[accelerated=true]:bg-primary/10 h-8 gap-2 rounded-lg bg-card px-2.5 text-xs shadow-none focus-visible:ring-inset data-[state=open]:border-primary/50 data-[state=open]:bg-accent"
        >
          {error || restricted ? <TriangleAlert className="text-destructive" /> : loading || saving ? (
            <Loader2 className="animate-spin" />
          ) : <Gauge className="text-primary" />}
          <span className="hidden @md:inline">{t("modelSpeed")}</span>
          {modes && families.map(({ name, author }) => (
            <span key={author} className="hidden items-center gap-1.5 border-l pl-2.5 @4xl:inline-flex">
              <span className="text-muted-foreground">{name}</span>
              <span className="font-semibold">{label(modes[author])}</span>
            </span>
          ))}
          <ChevronDown className="size-3.5 text-muted-foreground transition-transform group-data-[state=open]:rotate-180" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        sideOffset={6}
        collisionPadding={8}
        aria-label={t("modelSpeed")}
        className="tool-config-popover max-h-[var(--radix-dropdown-menu-content-available-height)] w-96 max-w-[calc(100vw-1rem)] overflow-y-auto rounded-xl p-0 shadow-lg"
      >
        <div className="space-y-1 px-4 pt-3.5">
          <h3 className="text-sm font-semibold">{t("modelSpeed")}</h3>
          <p className="text-xs leading-5 text-muted-foreground">{t("modelSpeedHint")}</p>
        </div>
        {modes && (
          <div className="grid grid-cols-2 divide-x px-1 py-3" aria-busy={saving}>
            {families.map(({ author, name, modes: options }) => (
              <DropdownMenuRadioGroup
                key={author}
                aria-label={name}
                value={modes[author] ?? "request"}
                className="space-y-0.5 px-2"
              >
                <div className="px-2 pb-1 text-sm font-semibold">{name}</div>
                {options.filter(mode => allowed(author, mode)).map(mode => (
                  <DropdownMenuRadioItem
                    key={mode ?? "request"}
                    value={mode ?? "request"}
                    disabled={saving}
                    onSelect={event => {
                      event.preventDefault();
                      if (modes[author] !== mode) void change({ ...modes, [author]: mode });
                    }}
                    className="min-h-9 cursor-pointer rounded-md text-[13px] data-[state=checked]:bg-accent data-[state=checked]:font-semibold data-[state=checked]:[&_svg]:text-primary focus-visible:ring-1 focus-visible:ring-ring"
                  >
                    {label(mode)}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            ))}
          </div>
        )}
        {loading && <div className="m-4 h-24 animate-pulse rounded-lg bg-muted" />}
        {restricted && <p role="alert" className="px-4 pb-3 text-xs text-destructive">{t("speedRestricted")}</p>}
        {error && <p role="alert" className="px-4 pb-3 pt-2 text-sm text-destructive">{error}</p>}
        {modes?.openai === SERVICE_TIER.FAST || modes?.openai === SERVICE_TIER.ULTRAFAST ? (
          <p className="border-t px-4 py-2.5 text-xs leading-5 text-muted-foreground">{t("codexServiceTierEchoNote")}</p>
        ) : null}
        {modes?.anthropic === SERVICE_TIER.FAST && (
          <p className="border-t px-4 py-2.5 text-xs leading-5 text-muted-foreground">{t("claudeSpeedHint")}</p>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
