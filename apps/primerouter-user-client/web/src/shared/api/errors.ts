import i18n from "../../i18n";
import {
  errorMessage, failureMessage, isFailureRecord,
  type ErrorParameters, type FailureRecord, type RemoteErrorIdentity,
} from "../../i18n/generated/resolve-error";

export class ClientApiError extends Error {
  constructor(
    readonly failure: FailureRecord,
    readonly status: number,
    readonly remoteError?: RemoteErrorIdentity,
    readonly requestPath?: string,
    options?: ErrorOptions,
  ) {
    super(failure.identity.message, options);
    this.name = "ClientApiError";
  }
  get bizCode() { return this.failure.identity.bizCode; }
  get errorCode() { return this.failure.identity.errorCode; }
}

export type ClientErrorPresentation = {
  title: string;
  details: string[];
  diagnostic?: unknown;
};

export function clientErrorPresentation(error: unknown): ClientErrorPresentation {
  const failure = error instanceof ClientApiError ? error.failure : isFailureRecord(error) ? error : undefined;
  if (!failure) console.error("Client operation failed", error);
  const title = failureMessage(i18n.resolvedLanguage, failure);
  return {
    title,
    details: [...new Set((failure?.causes ?? []).map(cause => failureMessage(i18n.resolvedLanguage, cause)))].filter(value => value !== title),
    diagnostic: error,
  };
}

export function translatedBusinessErrorTitle(bizCode: number | null | undefined, params: ErrorParameters = {}): string {
  return errorMessage(i18n.resolvedLanguage, bizCode, params) ?? failureMessage(i18n.resolvedLanguage, undefined);
}
