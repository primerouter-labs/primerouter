import { useTranslation } from "react-i18next";
import type { OperationHistory } from "../../shared/api/operation-history";
import { failureMessage } from "../../i18n/generated/resolve-error";

export function OperationFailureHistory({ history }: { history: OperationHistory }) {
  const { t, i18n } = useTranslation();
  const failures = history.attempts.filter((attempt) => attempt.failure).slice().reverse();
  const recent = failures[0];
  if (!recent?.failure) return null;
  const message = (attempt: typeof recent) => failureMessage(i18n.resolvedLanguage, attempt.failure);
  return <details className="border-t px-5 py-4 text-sm">
    <summary className={history.currentFailureAttemptId ? "cursor-pointer text-destructive" : "cursor-pointer text-muted-foreground"}>{t(history.currentFailureAttemptId ? "common:operationCurrentFailure" : "common:operationRecentFailure")}: {message(recent)}</summary>
    <ol className="mt-3 space-y-3 border-l pl-3">{failures.map((attempt) => <li key={attempt.attemptId}>
      <p>{message(attempt)}</p>
      <time className="text-xs text-muted-foreground">{new Date(attempt.finishedAt ?? attempt.startedAt).toLocaleString(i18n.resolvedLanguage)}</time>
    </li>)}</ol>
  </details>;
}
