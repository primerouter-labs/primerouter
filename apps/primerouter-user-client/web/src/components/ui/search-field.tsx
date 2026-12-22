import { Search } from "lucide-react";
import { Input } from "./input";

export function SearchField({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  return <label className="relative block min-w-0">
    <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
    <Input aria-label={label} placeholder={label} value={value} onChange={event => onChange(event.target.value)} className="h-8 bg-background pl-8 text-xs md:text-xs" />
  </label>;
}
