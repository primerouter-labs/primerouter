import { useTranslation } from "react-i18next";
import type { OperationHistory } from "../../api/operation-history";
import { tryFailureMessage } from "../../domain/partner-web-errors";
import { failureMessage } from "../../i18n/generated/resolve-error";
import { cleanText, isSameText } from "../accounts/account-error-presentation";

export function OperationFailureHistory({ history }: { history: OperationHistory }) {
  const { t, i18n } = useTranslation();
  const failures = history.attempts.filter((attempt) => attempt.failure).slice().reverse();
  const recent = failures[0];
  if (!recent?.failure) return null;
  const message = (attempt: typeof recent) =>
    tryFailureMessage(attempt.failure)
    ?? cleanText(attempt.failure?.identity.message)
    ?? failureMessage(i18n.resolvedLanguage, attempt.failure);
  return <details className="select-text border-t px-5 py-4 text-sm">
    <summary className={history.currentFailureAttemptId ? "cursor-pointer text-destructive" : "cursor-pointer text-muted-foreground"}>{t(history.currentFailureAttemptId ? "common:operationCurrentFailure" : "common:operationRecentFailure")}: {message(recent)}</summary>
    <ol className="mt-3 space-y-3 border-l pl-3">{failures.map((attempt) => {
      const headline = message(attempt);
      const rawMessage = cleanText(attempt.failure?.identity.message);
      return <li key={attempt.attemptId} className="space-y-1">
        <p className="whitespace-pre-wrap break-words">{headline}</p>
        {rawMessage && !isSameText(rawMessage, headline) ? (
          <p className="whitespace-pre-wrap break-words font-mono text-xs text-muted-foreground">{rawMessage}</p>
        ) : null}
        <time className="block text-xs text-muted-foreground">{new Date(attempt.finishedAt ?? attempt.startedAt).toLocaleString(i18n.resolvedLanguage)}</time>
      </li>;
    })}</ol>
  </details>;
}
