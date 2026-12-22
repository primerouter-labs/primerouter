import type { FailureRecord } from "../../i18n/generated/resolve-error";

export type OperationAttempt = {
  attemptId: string; operationId: string; operation: string; phase: string; outcome: string;
  startedAt: number; finishedAt: number | null; failure: FailureRecord | null;
};
export type OperationHistory = { currentFailureAttemptId: string | null; attempts: OperationAttempt[] };
