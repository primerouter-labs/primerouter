import type {
  PartnerLlmAccountErrorEvent,
  PartnerLlmAccountModelCapabilityView,
  PartnerLlmAccountProblem,
  PartnerLlmAccountServingReason
} from "../../api";
import {
  ACCOUNT_PROBLEM_KIND,
  ACCOUNT_PROBLEM_SCOPE_TYPE,
  SERVING_REASON_DIMENSION,
  SERVING_REASON_EFFECT,
  SERVING_REASON_SOURCE,
  SERVING_REASON_SUFFIX,
} from "../../constants/domain";
import { ACCOUNT_SERVING_REASON_CODE, ApiErrorCode } from "../../constants/error-codes";
import { BizCodes } from "../../i18n/generated/biz-codes";
import type { Translate } from "../../domain/llm-provider";
import {
  displayErrorCode,
  displayErrorIdentity,
  tryDisplayErrorCode,
  tryDisplayErrorIdentity
} from "../../domain/partner-web-errors";
import { formatUpstreamBody } from "./format-upstream-body";

export function isIdentityVerificationErrorCode(
  errorCode: string | null | undefined,
  bizCode?: number | null
): boolean {
  return errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_IDENTITY_VERIFICATION_REQUIRED
    || errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_CLAUDE_IDENTITY_VERIFICATION_REQUIRED
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_IDENTITY_VERIFICATION_REQUIRED
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_CLAUDE_IDENTITY_VERIFICATION_REQUIRED;
}

export function isTosViolationErrorCode(
  errorCode: string | null | undefined,
  bizCode?: number | null
): boolean {
  return errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_TOS_VIOLATION;
}

export function isAccountAccessBlockErrorCode(
  errorCode: string | null | undefined,
  bizCode?: number | null
): boolean {
  return isTosViolationErrorCode(errorCode, bizCode)
    || errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_WORKSPACE_DEACTIVATED
    || errorCode === ApiErrorCode.ATTESTED_WORKER_OAUTH_REFRESH_ACCOUNT_ON_HOLD
    || errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED
    || errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED
    || errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED
    || errorCode === ApiErrorCode.PARTNER_CLIENT_OAUTH_PROVIDER_ACCESS_RESTRICTED
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_WORKSPACE_DEACTIVATED
    || bizCode === BizCodes.ATTESTED_WORKER_OAUTH_REFRESH_ACCOUNT_ON_HOLD
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_OAUTH_ORGANIZATION_NOT_ALLOWED
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_API_KEY_AUTHENTICATION_DISABLED
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_CLAUDE_SUBSCRIPTION_ACCESS_DISABLED;
}

export function isUnclassifiedErrorCode(
  errorCode: string | null | undefined,
  bizCode?: number | null
): boolean {
  return errorCode === ApiErrorCode.ATTESTED_WORKER_UPSTREAM_ERROR_UNCLASSIFIED
    || bizCode === BizCodes.ATTESTED_WORKER_UPSTREAM_ERROR_UNCLASSIFIED;
}

export function isIdentityVerificationProblem(
  problem: Pick<PartnerLlmAccountProblem, "kind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!problem) return false;
  return problem.kind === ACCOUNT_PROBLEM_KIND.IDENTITY_VERIFICATION
    || isIdentityVerificationErrorCode(problem.errorCode, problem.bizCode);
}

export function isIdentityVerificationReason(
  reason: PartnerLlmAccountServingReason | null | undefined
): boolean {
  if (!reason) return false;
  return isIdentityVerificationProblem(reason.evidence)
    || isIdentityVerificationErrorCode(reason.code, reason.evidence?.bizCode);
}

export function isIdentityVerificationErrorEvent(
  event: Pick<PartnerLlmAccountErrorEvent, "problemKind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!event) return false;
  return event.problemKind === ACCOUNT_PROBLEM_KIND.IDENTITY_VERIFICATION
    || isIdentityVerificationErrorCode(event.errorCode, event.bizCode);
}

export function isTosViolationProblem(
  problem: Pick<PartnerLlmAccountProblem, "kind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!problem) return false;
  return isTosViolationErrorCode(problem.errorCode, problem.bizCode);
}

export function isTosViolationReason(
  reason: PartnerLlmAccountServingReason | null | undefined
): boolean {
  if (!reason) return false;
  return isTosViolationProblem(reason.evidence)
    || isTosViolationErrorCode(reason.code, reason.evidence?.bizCode);
}

export function isTosViolationErrorEvent(
  event: Pick<PartnerLlmAccountErrorEvent, "problemKind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!event) return false;
  return isTosViolationErrorCode(event.errorCode, event.bizCode);
}

export function isAccountAccessBlockProblem(
  problem: Pick<PartnerLlmAccountProblem, "kind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!problem) return false;
  return problem.kind === ACCOUNT_PROBLEM_KIND.ACCESS
    || isAccountAccessBlockErrorCode(problem.errorCode, problem.bizCode);
}

export function isAccountAccessBlockReason(
  reason: PartnerLlmAccountServingReason | null | undefined
): boolean {
  if (!reason) return false;
  return isAccountAccessBlockProblem(reason.evidence)
    || isAccountAccessBlockErrorCode(reason.code, reason.evidence?.bizCode);
}

export function isAccountAccessBlockErrorEvent(
  event: Pick<PartnerLlmAccountErrorEvent, "problemKind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!event) return false;
  return event.problemKind === ACCOUNT_PROBLEM_KIND.ACCESS
    || isAccountAccessBlockErrorCode(event.errorCode, event.bizCode);
}

export function isUnclassifiedProblem(
  problem: Pick<PartnerLlmAccountProblem, "kind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!problem) return false;
  return problem.kind === ACCOUNT_PROBLEM_KIND.UNCLASSIFIED
    || isUnclassifiedErrorCode(problem.errorCode, problem.bizCode);
}

export function isUnclassifiedReason(
  reason: PartnerLlmAccountServingReason | null | undefined
): boolean {
  if (!reason) return false;
  return isUnclassifiedProblem(reason.evidence)
    || isUnclassifiedErrorCode(reason.code, reason.evidence?.bizCode);
}

export function isUnclassifiedErrorEvent(
  event: Pick<PartnerLlmAccountErrorEvent, "problemKind" | "errorCode" | "bizCode"> | null | undefined
): boolean {
  if (!event) return false;
  return event.problemKind === ACCOUNT_PROBLEM_KIND.UNCLASSIFIED
    || isUnclassifiedErrorCode(event.errorCode, event.bizCode);
}

export function cleanText(value: string | null | undefined): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length ? trimmed : null;
}

export function normalizeComparableText(value: string | null | undefined): string {
  const cleaned = cleanText(value);
  if (!cleaned) return "";
  return cleaned.replace(/\s+/g, " ").toLocaleLowerCase();
}

export function isSameText(left: string | null | undefined, right: string | null | undefined): boolean {
  const a = normalizeComparableText(left);
  const b = normalizeComparableText(right);
  return Boolean(a && b && a === b);
}

export function isIdentityMissingCode(code: string | null | undefined): boolean {
  return Boolean(code && code.endsWith(SERVING_REASON_SUFFIX.ERROR_IDENTITY_MISSING));
}

function summarizeUpstreamBody(formattedBody: string | null): string | null {
  if (!formattedBody) return null;
  const singleLine = formattedBody.replace(/\s+/g, " ").trim();
  if (!singleLine) return null;
  return singleLine.length > 180 ? `${singleLine.slice(0, 177)}...` : singleLine;
}

function effectPriority(effect: PartnerLlmAccountServingReason["effect"]): number {
  if (effect === SERVING_REASON_EFFECT.BLOCK) return 3;
  if (effect === SERVING_REASON_EFFECT.PENDING) return 2;
  return 1;
}

function parsedTimestamp(value: string | null | undefined): number {
  if (!value) return Number.NEGATIVE_INFINITY;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : Number.NEGATIVE_INFINITY;
}

function evidenceRichness(evidence: PartnerLlmAccountProblem | null | undefined): number {
  if (!evidence) return 0;
  let score = 1;
  if (cleanText(evidence.upstreamBody)) score += 4;
  if (cleanText(evidence.message)) score += 3;
  if (evidence.upstreamStatusCode != null) score += 2;
  if (cleanText(evidence.upstreamErrorCode)) score += 2;
  if (evidence.bizCode != null) score += 1;
  return score;
}

function mergeServingReasonPair(
  primary: PartnerLlmAccountServingReason,
  duplicate: PartnerLlmAccountServingReason
): PartnerLlmAccountServingReason {
  const primaryEvidence = primary.evidence;
  const duplicateEvidence = duplicate.evidence;
  let bestEvidence = primaryEvidence;
  if (!primaryEvidence && duplicateEvidence) {
    bestEvidence = duplicateEvidence;
  } else if (primaryEvidence && duplicateEvidence) {
    const primaryRichness = evidenceRichness(primaryEvidence);
    const duplicateRichness = evidenceRichness(duplicateEvidence);
    const primaryTime = parsedTimestamp(primaryEvidence.occurredAt);
    const duplicateTime = parsedTimestamp(duplicateEvidence.occurredAt);
    if (
      duplicateRichness > primaryRichness
      || (duplicateRichness === primaryRichness && duplicateTime > primaryTime)
    ) {
      bestEvidence = duplicateEvidence;
    }
  }

  const bestEffect = effectPriority(duplicate.effect) > effectPriority(primary.effect)
    ? duplicate.effect
    : primary.effect;
  const bestSource = primary.source === SERVING_REASON_SOURCE.INCONSISTENT_STATE
    && duplicate.source !== SERVING_REASON_SOURCE.INCONSISTENT_STATE
    ? duplicate.source
    : primary.source;
  const bestCode = isIdentityMissingCode(primary.code) && !isIdentityMissingCode(duplicate.code)
    ? duplicate.code
    : primary.code;

  return {
    ...primary,
    code: bestCode,
    source: bestSource,
    effect: bestEffect,
    evidence: bestEvidence
  };
}

export type ServingReasonPresentation = {
  headline: string;
  contextNote: string | null;
  guidance: string | null;
  rawMessage: string | null;
  circuitReason: string | null;
  codes: string[];
  bizCode: number | null;
  upstreamStatusCode: number | null;
  upstreamErrorCode: string | null;
  upstreamBody: string | null;
  problemKind: string | null;
  unclassified: boolean;
  identityVerificationRequired: boolean;
  tosViolation: boolean;
  accountAccessBlocked: boolean;
  dedupeFingerprint: string;
};

export function resolveServingReasonPresentation(
  reason: PartnerLlmAccountServingReason,
  t: Translate,
  circuitLastReason?: string | null
): ServingReasonPresentation {
  const evidence = reason.evidence;
  const reasonCode = cleanText(reason.code);
  const evidenceErrorCode = cleanText(evidence?.errorCode);
  const rawMessage = cleanText(evidence?.message);
  const upstreamErrorCode = cleanText(evidence?.upstreamErrorCode);
  const upstreamStatusCode = evidence?.upstreamStatusCode ?? null;
  const upstreamBody = evidence?.upstreamBody != null
    ? formatUpstreamBody(evidence.upstreamBody, evidence.upstreamStatusCode)
    : null;
  const problemKind = cleanText(evidence?.kind);
  const unclassified = isUnclassifiedReason(reason);
  const identityVerificationRequired = isIdentityVerificationReason(reason);
  const tosViolation = isTosViolationReason(reason);
  const accountAccessBlocked = isAccountAccessBlockReason(reason);

  const reasonTranslated = reason.source === SERVING_REASON_SOURCE.INCONSISTENT_STATE
    ? t("accounts:servingReasonEvidenceMissing")
    : reasonCode
      ? tryDisplayErrorCode(reasonCode)
      : null;

  const evidenceTranslated = evidence
    ? tryDisplayErrorIdentity({
        errorCode: evidence.errorCode,
        bizCode: evidence.bizCode
      })
    : null;

  const cleanedCircuitReason = cleanText(circuitLastReason);
  const circuitRelevant = cleanedCircuitReason != null
    && (reason.dimension === SERVING_REASON_DIMENSION.CIRCUIT
      || reason.code === ACCOUNT_SERVING_REASON_CODE.PARTNER_LLM_ACCOUNT_CIRCUIT_OPEN
      || (!rawMessage && !upstreamBody));

  const upstreamStatusFallback = upstreamStatusCode != null
    ? t("accounts:problemUpstreamHttpStatus", { status: upstreamStatusCode })
    : null;
  const upstreamBodySnippet = summarizeUpstreamBody(upstreamBody);

  let headline: string | null = null;
  let contextNote: string | null = null;

  if (reason.source === SERVING_REASON_SOURCE.INCONSISTENT_STATE) {
    headline = rawMessage
      ?? (circuitRelevant ? cleanedCircuitReason : null)
      ?? evidenceTranslated
      ?? reasonTranslated;
    if (headline && reasonTranslated && !isSameText(headline, reasonTranslated)) {
      contextNote = reasonTranslated;
    }
  } else if (isIdentityMissingCode(reason.code)) {
    headline = evidenceTranslated
      ?? (unclassified ? t("accounts:errorReasonUnclassified") : null)
      ?? (identityVerificationRequired ? t("accounts:errorReasonIdentityVerification") : null)
      ?? (tosViolation ? t("accounts:errorReasonTosViolation") : null)
      ?? rawMessage
      ?? (circuitRelevant ? cleanedCircuitReason : null)
      ?? upstreamErrorCode
      ?? upstreamStatusFallback
      ?? upstreamBodySnippet
      ?? reasonTranslated;
  } else if (evidenceTranslated) {
    headline = evidenceTranslated;
    if (
      reasonTranslated
      && !isSameText(reasonTranslated, evidenceTranslated)
      && !isIdentityMissingCode(reason.code)
    ) {
      contextNote = reasonTranslated;
    }
  } else if (reasonTranslated) {
    headline = reasonTranslated;
  } else {
    headline = (unclassified ? t("accounts:errorReasonUnclassified") : null)
      ?? (identityVerificationRequired ? t("accounts:errorReasonIdentityVerification") : null)
      ?? (tosViolation ? t("accounts:errorReasonTosViolation") : null)
      ?? rawMessage
      ?? (circuitRelevant ? cleanedCircuitReason : null)
      ?? upstreamErrorCode
      ?? upstreamStatusFallback
      ?? upstreamBodySnippet
      ?? (reasonCode ? displayErrorCode(reasonCode) : displayErrorIdentity({ errorCode: null, bizCode: null }));
  }

  const resolvedHeadline = headline
    ?? (reasonCode ? displayErrorCode(reasonCode) : displayErrorIdentity({ errorCode: null, bizCode: null }));

  const recoveryGuidance = identityVerificationRequired
    ? t("accounts:actionRecoverIdentityVerification")
    : tosViolation
      ? t("accounts:actionRecoverTosViolation")
      : accountAccessBlocked
        ? t("accounts:actionRecoverAccountAccess")
        : null;
  const guidance = recoveryGuidance && !isSameText(recoveryGuidance, resolvedHeadline)
    ? recoveryGuidance
    : null;

  const distinctRawMessage = rawMessage
    && !isSameText(rawMessage, resolvedHeadline)
    && !isSameText(rawMessage, contextNote)
    ? rawMessage
    : null;

  const distinctCircuitReason = circuitRelevant
    && cleanedCircuitReason
    && !isSameText(cleanedCircuitReason, resolvedHeadline)
    && !isSameText(cleanedCircuitReason, contextNote)
    && !isSameText(cleanedCircuitReason, rawMessage)
    ? cleanedCircuitReason
    : null;

  const codes = [...new Set([evidenceErrorCode, reasonCode].filter((value): value is string => Boolean(value)))];
  const dedupeFingerprint = [
    normalizeComparableText(resolvedHeadline),
    normalizeComparableText(rawMessage ?? distinctCircuitReason),
    normalizeComparableText(upstreamErrorCode),
    upstreamStatusCode != null ? String(upstreamStatusCode) : "",
    normalizeComparableText(upstreamBody)
  ].join("|");

  return {
    headline: resolvedHeadline,
    contextNote,
    guidance,
    rawMessage: distinctRawMessage,
    circuitReason: distinctCircuitReason,
    codes,
    bizCode: evidence?.bizCode ?? null,
    upstreamStatusCode,
    upstreamErrorCode,
    upstreamBody,
    problemKind,
    unclassified,
    identityVerificationRequired,
    tosViolation,
    accountAccessBlocked,
    dedupeFingerprint
  };
}

export function dedupeServingReasons(
  reasons: PartnerLlmAccountServingReason[],
  t: Translate,
  circuitLastReason?: string | null
): PartnerLlmAccountServingReason[] {
  const result: PartnerLlmAccountServingReason[] = [];
  const presentations: ServingReasonPresentation[] = [];

  for (const reason of reasons) {
    const incomingPresentation = resolveServingReasonPresentation(reason, t, circuitLastReason);
    const incomingEventId = cleanText(reason.evidence?.eventId);

    const existingIndex = result.findIndex((existing, index) => {
      const existingEventId = cleanText(existing.evidence?.eventId);
      if (incomingEventId && existingEventId && incomingEventId === existingEventId) {
        return true;
      }
      if (existing.dimension === reason.dimension) {
        if (existing.code === reason.code) {
          return true;
        }
        const existingPresentation = presentations[index];
        if (
          existingPresentation.dedupeFingerprint === incomingPresentation.dedupeFingerprint
          || isSameText(existingPresentation.headline, incomingPresentation.headline)
        ) {
          return true;
        }
        if (!existing.evidence || !reason.evidence) {
          return true;
        }
      }
      const existingPresentation = presentations[index];
      if (
        existingPresentation.dedupeFingerprint === incomingPresentation.dedupeFingerprint
        && normalizeComparableText(existingPresentation.headline).length > 0
      ) {
        return true;
      }
      return false;
    });

    if (existingIndex === -1) {
      result.push(reason);
      presentations.push(incomingPresentation);
    } else {
      const merged = mergeServingReasonPair(result[existingIndex], reason);
      result[existingIndex] = merged;
      presentations[existingIndex] = resolveServingReasonPresentation(merged, t, circuitLastReason);
    }
  }

  return result;
}

export function formatServingReasonsForCopy(
  reasons: PartnerLlmAccountServingReason[],
  t: Translate,
  options: {
    fallback?: string | null;
    circuitLastReason?: string | null;
  } = {}
): string {
  const lines: string[] = [];
  const seenBlocks = new Set<string>();
  const pushUnique = (value: string | null | undefined) => {
    const cleaned = cleanText(value);
    if (!cleaned) return;
    const key = normalizeComparableText(cleaned);
    if (seenBlocks.has(key)) return;
    seenBlocks.add(key);
    lines.push(cleaned);
  };

  for (const reason of reasons) {
    const presented = resolveServingReasonPresentation(reason, t, options.circuitLastReason);
    const section: string[] = [presented.headline];
    if (presented.contextNote) section.push(presented.contextNote);
    if (presented.guidance) section.push(presented.guidance);
    if (presented.rawMessage) section.push(presented.rawMessage);
    if (presented.circuitReason) section.push(presented.circuitReason);
    const meta: string[] = [];
    if (presented.codes.length) {
      meta.push(presented.codes.join(" / "));
    }
    if (presented.bizCode != null) {
      meta.push(`#${presented.bizCode}`);
    }
    if (presented.upstreamStatusCode != null) {
      meta.push(`HTTP ${presented.upstreamStatusCode}`);
    }
    if (presented.upstreamErrorCode) {
      meta.push(`${t("accounts:upstreamErrorCode")}: ${presented.upstreamErrorCode}`);
    }
    if (meta.length) section.push(meta.join(" · "));
    if (presented.upstreamBody) {
      section.push(`${t("accounts:upstreamBody")}:\n${presented.upstreamBody}`);
    }
    pushUnique(section.join("\n"));
  }

  pushUnique(options.circuitLastReason);
  pushUnique(options.fallback);
  return lines.join("\n\n");
}

function normalizeModelId(value: string | null | undefined): string {
  return (value ?? "").trim().toLocaleLowerCase();
}

export function findMatchingProblemForModels(
  problems: PartnerLlmAccountProblem[] | null | undefined,
  models: string[],
  baseModel?: string | null,
  errorCodes?: Array<string | null | undefined>
): PartnerLlmAccountProblem | null {
  if (!problems?.length) return null;

  const modelSet = new Set(
    [...models, baseModel ?? ""]
      .map(normalizeModelId)
      .filter(Boolean)
  );
  const errorCodeSet = new Set(
    (errorCodes ?? [])
      .map((code) => cleanText(code))
      .filter((code): code is string => Boolean(code))
  );

  let best: { problem: PartnerLlmAccountProblem; specificity: number; occurredAt: number; richness: number } | null = null;

  for (const problem of problems) {
    const problemModel = normalizeModelId(problem.model);
    const problemScopeKey = normalizeModelId(problem.scopeKey);
    let specificity = 0;

    if (problemModel && modelSet.has(problemModel)) {
      specificity = 4;
    } else if (
      (problem.scopeType === ACCOUNT_PROBLEM_SCOPE_TYPE.MODEL || problem.scopeType === ACCOUNT_PROBLEM_SCOPE_TYPE.MODEL_CAPABILITY)
      && problemScopeKey
      && [...modelSet].some((candidate) =>
        problemScopeKey === candidate || problemScopeKey.startsWith(`${candidate}:`)
      )
    ) {
      specificity = 4;
    } else if (problem.scopeType === ACCOUNT_PROBLEM_SCOPE_TYPE.MODEL_FAMILY && problemScopeKey) {
      const familySuffix = problemScopeKey.split(":").pop() ?? "";
      if (
        familySuffix
        && [...modelSet].some((candidate) => candidate === familySuffix || candidate.includes(familySuffix))
      ) {
        specificity = 3;
      }
    } else if (errorCodeSet.size && errorCodeSet.has(problem.errorCode)) {
      if (problem.scopeType !== ACCOUNT_PROBLEM_SCOPE_TYPE.ACCOUNT) {
        specificity = 2;
      } else if (
        cleanText(problem.upstreamBody)
        || cleanText(problem.message)
        || problem.upstreamStatusCode != null
        || cleanText(problem.upstreamErrorCode)
      ) {
        specificity = 1;
      }
    }

    if (specificity === 0) continue;

    const occurredAt = parsedTimestamp(problem.occurredAt);
    const richness = evidenceRichness(problem);
    if (
      !best
      || specificity > best.specificity
      || (specificity === best.specificity && occurredAt > best.occurredAt)
      || (specificity === best.specificity && occurredAt === best.occurredAt && richness > best.richness)
    ) {
      best = { problem, specificity, occurredAt, richness };
    }
  }

  return best?.problem ?? null;
}

export type ModelErrorPresentation = {
  headline: string;
  rawReason: string | null;
  problemMessage: string | null;
  errorCode: string | null;
  bizCode: number | null;
  upstreamStatusCode: number | null;
  upstreamErrorCode: string | null;
  upstreamBody: string | null;
  copyText: string;
};

export function resolveModelErrorPresentation(
  model: PartnerLlmAccountModelCapabilityView,
  matchedProblem: PartnerLlmAccountProblem | null,
  t: Translate
): ModelErrorPresentation {
  const modelErrorCode = cleanText(model.errorCode);
  const problemErrorCode = cleanText(matchedProblem?.errorCode);
  const rawReason = cleanText(model.reason);
  const problemMessage = cleanText(matchedProblem?.message);
  const upstreamStatusCode = matchedProblem?.upstreamStatusCode ?? null;
  const upstreamErrorCode = cleanText(matchedProblem?.upstreamErrorCode);
  const upstreamBody = matchedProblem?.upstreamBody != null
    ? formatUpstreamBody(matchedProblem.upstreamBody, matchedProblem.upstreamStatusCode)
    : null;

  const modelTranslated = modelErrorCode ? tryDisplayErrorCode(modelErrorCode) : null;
  const problemTranslated = matchedProblem
    ? tryDisplayErrorIdentity({
        errorCode: matchedProblem.errorCode,
        bizCode: matchedProblem.bizCode
      })
    : null;

  const translated = (modelErrorCode && !isIdentityMissingCode(modelErrorCode) ? modelTranslated : null)
    ?? problemTranslated
    ?? modelTranslated;

  const headline = translated
    ?? rawReason
    ?? problemMessage
    ?? upstreamErrorCode
    ?? (upstreamStatusCode != null ? `HTTP ${upstreamStatusCode}` : null)
    ?? summarizeUpstreamBody(upstreamBody)
    ?? (modelErrorCode ? displayErrorCode(modelErrorCode) : displayErrorIdentity({ errorCode: null, bizCode: null }));

  const distinctRawReason = rawReason && !isSameText(rawReason, headline) ? rawReason : null;
  const distinctProblemMessage = problemMessage
    && !isSameText(problemMessage, headline)
    && !isSameText(problemMessage, rawReason)
    ? problemMessage
    : null;

  const effectiveErrorCode = modelErrorCode ?? problemErrorCode;
  const copyParts: string[] = [
    `${model.displayName} (${model.model})`,
    headline
  ];
  if (distinctRawReason) copyParts.push(distinctRawReason);
  if (distinctProblemMessage) copyParts.push(distinctProblemMessage);
  const meta: string[] = [];
  if (effectiveErrorCode) meta.push(effectiveErrorCode);
  if (upstreamStatusCode != null) meta.push(`HTTP ${upstreamStatusCode}`);
  if (upstreamErrorCode) meta.push(`${t("accounts:upstreamErrorCode")}: ${upstreamErrorCode}`);
  if (meta.length) copyParts.push(meta.join(" · "));
  if (upstreamBody) copyParts.push(`${t("accounts:upstreamBody")}:\n${upstreamBody}`);

  return {
    headline,
    rawReason: distinctRawReason,
    problemMessage: distinctProblemMessage,
    errorCode: effectiveErrorCode,
    bizCode: matchedProblem?.bizCode ?? null,
    upstreamStatusCode,
    upstreamErrorCode,
    upstreamBody,
    copyText: copyParts.join("\n")
  };
}

export type ProblemPresentation = {
  headline: string;
  guidance: string | null;
  rawMessage: string | null;
  httpStatus: number | null;
  upstreamStatusCode: number | null;
  upstreamErrorCode: string | null;
  upstreamBody: string | null;
  problemKind: string | null;
  unclassified: boolean;
  identityVerificationRequired: boolean;
  tosViolation: boolean;
  accountAccessBlocked: boolean;
  copyText: string;
};

export function resolveProblemPresentation(
  problem: PartnerLlmAccountProblem,
  t: Translate
): ProblemPresentation {
  const translated = tryDisplayErrorIdentity({
    errorCode: problem.errorCode,
    bizCode: problem.bizCode
  });
  const rawMessage = cleanText(problem.message);
  const upstreamErrorCode = cleanText(problem.upstreamErrorCode);
  const upstreamStatusCode = problem.upstreamStatusCode ?? null;
  const httpStatus = upstreamStatusCode ?? problem.httpCode ?? null;
  const upstreamBody = problem.upstreamBody != null
    ? formatUpstreamBody(problem.upstreamBody, problem.upstreamStatusCode)
    : null;
  const problemKind = cleanText(problem.kind);
  const unclassified = isUnclassifiedProblem(problem);
  const identityVerificationRequired = isIdentityVerificationProblem(problem);
  const tosViolation = isTosViolationProblem(problem);
  const accountAccessBlocked = isAccountAccessBlockProblem(problem);

  const headline = (translated && !isIdentityMissingCode(problem.errorCode) ? translated : null)
    ?? (unclassified ? t("accounts:errorReasonUnclassified") : null)
    ?? (identityVerificationRequired ? t("accounts:errorReasonIdentityVerification") : null)
    ?? (tosViolation ? t("accounts:errorReasonTosViolation") : null)
    ?? rawMessage
    ?? translated
    ?? upstreamErrorCode
    ?? (httpStatus != null ? `HTTP ${httpStatus}` : null)
    ?? displayErrorIdentity({ errorCode: problem.errorCode, bizCode: problem.bizCode });

  const recoveryGuidance = identityVerificationRequired
    ? t("accounts:actionRecoverIdentityVerification")
    : tosViolation
      ? t("accounts:actionRecoverTosViolation")
      : accountAccessBlocked
        ? t("accounts:actionRecoverAccountAccess")
        : null;
  const guidance = recoveryGuidance && !isSameText(recoveryGuidance, headline)
    ? recoveryGuidance
    : null;

  const distinctRawMessage = rawMessage && !isSameText(rawMessage, headline) ? rawMessage : null;

  const copyParts: string[] = [headline];
  if (guidance) copyParts.push(guidance);
  const meta: string[] = [
    problem.bizCode != null ? `${problem.errorCode} (#${problem.bizCode})` : problem.errorCode
  ];
  if (httpStatus != null) meta.push(`HTTP ${httpStatus}`);
  if (upstreamErrorCode) meta.push(`${t("accounts:upstreamErrorCode")}: ${upstreamErrorCode}`);
  if (problem.requestId) meta.push(`${t("accounts:requestId")}: ${problem.requestId}`);
  copyParts.push(meta.join(" · "));
  if (distinctRawMessage) copyParts.push(`${t("accounts:accountCommandRawError")}:\n${distinctRawMessage}`);
  if (upstreamBody) copyParts.push(`${t("accounts:upstreamBody")}:\n${upstreamBody}`);

  return {
    headline,
    guidance,
    rawMessage: distinctRawMessage,
    httpStatus,
    upstreamStatusCode,
    upstreamErrorCode,
    upstreamBody,
    problemKind,
    unclassified,
    identityVerificationRequired,
    tosViolation,
    accountAccessBlocked,
    copyText: copyParts.join("\n\n")
  };
}
