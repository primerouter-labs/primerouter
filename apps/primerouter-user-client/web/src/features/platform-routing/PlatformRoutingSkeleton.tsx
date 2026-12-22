import { useTranslation } from "react-i18next";
import { Skeleton } from "../../components/ui/skeleton";

export function PlatformRoutingSkeleton() {
  const { t } = useTranslation("app");
  return (
    <div role="status" className="min-h-0 min-w-0 flex-1 overflow-hidden px-3 py-2 sm:px-5">
      <span className="sr-only">{t("platformRouting.loading")}</span>
      <div className="@container mx-auto grid w-full min-w-0 max-w-[1440px] gap-3" aria-hidden="true">
        <div className="flex items-center justify-between gap-3 border-b pb-2">
          <Skeleton className="h-10 w-44 rounded-lg" />
          <div className="hidden gap-2 @min-[42rem]:flex">
            <Skeleton className="h-8 w-24" />
            <Skeleton className="h-8 w-20" />
          </div>
          <Skeleton className="h-6 w-20 rounded-full" />
        </div>
        <div className="flex items-center gap-4 overflow-hidden">
          <Skeleton className="h-9 w-48 shrink-0 rounded-lg" />
          <Skeleton className="h-7 w-24 shrink-0" />
          <Skeleton className="hidden h-4 w-20 @min-[26rem]:block" />
          <Skeleton className="hidden h-4 w-24 @min-[34rem]:block" />
        </div>
        <div className="grid min-w-0 items-start gap-3 md:grid-cols-[15rem_minmax(0,1fr)] xl:grid-cols-[17rem_minmax(0,1fr)]">
          <div className="min-w-0 rounded-xl border bg-card/50">
            <div className="grid gap-3 border-b p-3">
              <div className="flex items-center justify-between">
                <Skeleton className="h-4 w-20" />
                <Skeleton className="h-3 w-10" />
              </div>
              <Skeleton className="h-8" />
            </div>
            <div className="grid gap-2 p-2">
              {["w-24", "w-28", "w-20"].map(width => (
                <div key={width} className="flex gap-2 rounded-lg p-3 first:bg-muted/50 max-md:not-first:hidden">
                  <Skeleton className="size-5 shrink-0" />
                  <div className="grid flex-1 gap-2">
                    <Skeleton className={`h-3.5 ${width}`} />
                    <Skeleton className="h-3 w-2/3" />
                    <Skeleton className="h-3 w-5/6" />
                  </div>
                </div>
              ))}
            </div>
          </div>
          <div className="min-w-0 rounded-xl border bg-card/50">
            <div className="grid gap-3 border-b p-3">
              <div className="flex items-center gap-3">
                <Skeleton className="h-5 w-28" />
                <Skeleton className="h-3 w-36" />
              </div>
              <Skeleton className="h-8 w-52" />
            </div>
            <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,13rem),1fr))] gap-2.5 p-3">
              {Array.from({ length: 8 }, (_, index) => (
                <div key={index} className="grid min-w-0 gap-3 rounded-lg border bg-background/60 p-3">
                  <Skeleton className={index % 2 ? "h-4 w-2/3" : "h-4 w-1/2"} />
                  <Skeleton className="h-3 w-5/6" />
                  <Skeleton className="h-3 w-3/5" />
                  <div className="grid grid-cols-3 gap-3 border-t pt-3">
                    {[0, 1, 2].map(slot => <Skeleton key={slot} className="h-7" />)}
                  </div>
                  <Skeleton className="h-3 w-1/2" />
                </div>
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
