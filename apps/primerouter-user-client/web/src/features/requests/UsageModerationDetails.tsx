import { useTranslation } from "react-i18next";
import type { UsageModeration } from "../../shared/api/types";
import { MODERATION_FEE_STATUS, SKIPPED_REQUEST_MODERATION_STATUSES } from "../../shared/constants/domain";
import { Badge } from "../../components/ui/badge";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "../../components/ui/table";
import { usageMoney, usageNumber, usagePercent } from "./usage-display";
import { UsageChargeDetails } from "./UsageChargeDetails";

export function hasModerationDetails(review: UsageModeration): boolean {
  return !SKIPPED_REQUEST_MODERATION_STATUSES.includes(review.status)
    || review.types.length > 0
    || review.promptRecorded
    || review.modelLatencyMillis != null
    || review.usageIncomplete
    || review.feeStatus !== MODERATION_FEE_STATUS.NOT_CHARGED
    || (review.feeDetails?.length ?? 0) > 0;
}

export function UsageModerationDetails({
  review,
}: {
  review: UsageModeration | null | undefined;
}) {
  const { t, i18n } = useTranslation("usage");
  const locale = i18n.resolvedLanguage ?? "zh";
  if (!review)
    return <p className="text-sm text-muted-foreground">{t("noReview")}</p>;
  const label = (group: string, value: string) =>
    t(`${group}.${value}`, { defaultValue: value });
  if (!hasModerationDetails(review)) {
    return <div className="flex flex-wrap gap-2"><Badge variant="secondary">{t("reviewNotRequired")}</Badge>{review.upstreamBlocked ? <Badge variant="destructive">{t("upstreamBlocked")}</Badge> : null}</div>;
  }
  const fields = [
    [t("reviewResult"), label("reviewStatuses", review.status)],
    [t("reviewViolation"), label("reviewViolations", review.violationStatus)],
    [
      t("reviewType"),
      review.types.map((value) => label("reviewTypes", value)).join(" · ") ||
        "-",
    ],
    [
      t("reviewLatency"),
      review.modelLatencyMillis != null
        ? `${usageNumber(review.modelLatencyMillis, locale)} ms`
        : "-",
    ],
    [t("promptRecorded"), t(review.promptRecorded ? "yes" : "no")],
    [
      t("reviewUsage"),
      `${usageNumber(review.inputTokens, locale)} / ${usageNumber(review.outputTokens, locale)} / ${usageNumber(review.totalTokens, locale)}`,
    ],
    [t("reviewFee"), usageMoney(review.feeAmount, locale)],
    [t("moderationCharged"), usageMoney(review.chargedAmount, locale)],
    [t("billingStatus"), label("reviewFees", review.feeStatus)],
  ];
  return (
    <>
      {review.upstreamBlocked ? (
        <Badge variant="destructive" className="mb-4">
          {t("upstreamBlocked")}
        </Badge>
      ) : null}
      <dl className="grid gap-x-8 gap-y-4 sm:grid-cols-2 lg:grid-cols-3">
        {fields.map(([key, value]) => (
          <div key={key} className="min-w-0">
            <dt className="mb-1 text-xs text-muted-foreground">{key}</dt>
            <dd className="break-words text-sm font-medium tabular-nums">
              {value}
            </dd>
          </div>
        ))}
      </dl>
      {review.usageIncomplete ? (
        <p className="mt-4 text-xs text-muted-foreground">
          {t("usageIncomplete")}
        </p>
      ) : null}
      {review.feeWaiverReasons?.length ? (
        <div className="mt-4 border-t pt-3">
          <div className="mb-1 text-xs text-muted-foreground">
            {t("waiverReasons")}
          </div>
          <p className="text-sm">
            {review.feeWaiverReasons
              .map((value) => label("reviewWaivers", value))
              .join(" · ")}
          </p>
        </div>
      ) : null}
      {review.feeDetails?.length ? (
        <div className="mt-6 border-t pt-4">
          <h3 className="mb-3 text-sm font-medium">{t("reviewFeeDetails")}</h3>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{t("model")}</TableHead>
                <TableHead>{t("reviewSource")}</TableHead>
                <TableHead className="text-right">
                  {t("billingRatio")}
                </TableHead>
                <TableHead className="text-right">{t("amount")}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {review.feeDetails.map((line, index) => (
                <TableRow key={index}>
                  <TableCell className="font-mono text-xs">
                    {line.model}
                  </TableCell>
                  <TableCell className="text-xs">
                    {line.reviewSource
                      ? label("reviewSources", line.reviewSource)
                      : "-"}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {usagePercent(line.billingMultiplier)}
                  </TableCell>
                  <TableCell className="text-right font-mono text-xs">
                    {usageMoney(line.amount, locale)}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          <div className="mt-4 divide-y">
            {review.feeDetails.map((line, index) => <div key={`${line.model}-${index}`} className="py-4 first:pt-0">
              {line.chargeBreakdown ? <UsageChargeDetails breakdown={line.chargeBreakdown} title={line.model} /> : <p className="text-xs text-muted-foreground">{line.model} · {t("noCharges")}</p>}
              {line.upstreamDomain ? <div className="px-4 py-2 text-xs text-muted-foreground">{t("routeEvidence.upstreamDomain")}: {line.upstreamDomain}</div> : null}
            </div>)}
          </div>
        </div>
      ) : null}
    </>
  );
}
