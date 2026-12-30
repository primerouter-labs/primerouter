import { ClientApiError } from "./errors";
import { UserClientWebErrorCode } from "../constants/error-codes";
import { webErrorStatus, type ErrorParameters, type FailureRecord, type RemoteErrorIdentity } from "../../i18n/generated/resolve-error";

type ApiSuccessResponse<T> = {
  bizCode: number;
  success: true;
  message: string;
  data: T;
};
type ApiFailureResponse = {
  success: false;
  failure: FailureRecord;
  remoteError?: RemoteErrorIdentity;
};
type ApiResponse<T> = ApiSuccessResponse<T> | ApiFailureResponse;

export async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const response = await fetch(path, {
    ...init,
    credentials: "include",
    headers: { "content-type": "application/json", ...init.headers },
  }).catch(cause => { throw localWebError(UserClientWebErrorCode.USER_CLIENT_WEB_API_REQUEST_FAILED, 503, path, "transport", cause); });
  const value = await readApiResponse<T>(response);
  if (!value.success) throw new ClientApiError(value.failure, response.status, value.remoteError, path);
  return value.data;
}

async function readApiResponse<T>(response: Response): Promise<ApiResponse<T>> {
  const rawText = await response.text().catch(() => "");
  const trimmed = rawText.trim();
  if (!trimmed) {
    if (response.ok) {
      return { bizCode: 200, success: true, message: "success", data: undefined as T };
    }
    return { success: false, failure: coerceFailureRecord(null, null, response.status, response.statusText) };
  }
  let value: unknown;
  try {
    value = JSON.parse(trimmed);
  } catch {
    return { success: false, failure: coerceFailureRecord(null, null, response.status, compactRawErrorText(response, trimmed)) };
  }
  const obj = asPlainObject(value);
  if (obj) {
    if (obj.success === true) {
      return {
        bizCode: typeof obj.bizCode === "number" ? obj.bizCode : 200,
        success: true,
        message: typeof obj.message === "string" ? obj.message : "success",
        data: obj.data as T,
      };
    }
    if (obj.success === false || !response.ok) {
      return {
        success: false,
        failure: coerceFailureRecord(obj.failure, obj, response.status, response.statusText),
        remoteError: coerceRemoteErrorIdentity(obj.remoteError, response.status),
      };
    }
  }
  if (response.ok) {
    return { bizCode: 200, success: true, message: "success", data: value as T };
  }
  return { success: false, failure: coerceFailureRecord(null, null, response.status, compactRawErrorText(response, trimmed)) };
}

function asPlainObject(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function compactRawErrorText(response: Response, trimmed: string): string {
  if (/^<!doctype\b|^<html\b/i.test(trimmed)) {
    return response.statusText ? `HTTP ${response.status} ${response.statusText}` : `HTTP ${response.status}`;
  }
  return trimmed.length > 240 ? `${trimmed.slice(0, 240)}...` : trimmed;
}

function coerceRemoteErrorIdentity(value: unknown, fallbackHttpCode?: number): RemoteErrorIdentity | undefined {
  const obj = asPlainObject(value);
  if (!obj) return undefined;
  const bizCode = typeof obj.bizCode === "number" && Number.isFinite(obj.bizCode) ? obj.bizCode : 0;
  const errorCode = typeof obj.errorCode === "string" ? obj.errorCode.trim() : "";
  const message = typeof obj.message === "string" ? obj.message.trim() : "";
  if (!bizCode && !errorCode && !message) return undefined;
  const httpCode = typeof obj.httpCode === "number" && Number.isInteger(obj.httpCode) && obj.httpCode >= 100 && obj.httpCode <= 599
    ? obj.httpCode
    : (fallbackHttpCode || 502);
  const protocolCode = typeof obj.protocolCode === "string" && obj.protocolCode.trim() ? obj.protocolCode.trim() : undefined;
  return {
    bizCode,
    errorCode,
    httpCode,
    message: message || errorCode || `HTTP ${httpCode}`,
    ...(protocolCode ? { protocolCode } : {}),
  };
}

function coerceFailureRecord(
  rawFailure: unknown,
  envelope: Record<string, unknown> | null,
  httpStatus: number,
  statusText: string
): FailureRecord {
  const failureObj = asPlainObject(rawFailure);
  const identity = coerceRemoteErrorIdentity(failureObj?.identity, httpStatus)
    ?? coerceRemoteErrorIdentity(envelope, httpStatus)
    ?? {
      bizCode: 0,
      errorCode: "",
      httpCode: httpStatus || 502,
      message: (typeof envelope?.error === "string" && envelope.error.trim())
        || (typeof envelope?.message === "string" && envelope.message.trim())
        || statusText
        || `HTTP ${httpStatus || 502}`,
    };
  const params = asPlainObject(failureObj?.params) as ErrorParameters | null;
  const contexts = Array.isArray(failureObj?.contexts) ? failureObj.contexts as FailureRecord["contexts"] : undefined;
  const causes = Array.isArray(failureObj?.causes)
    ? failureObj.causes.map((cause) => coerceFailureRecord(cause, null, httpStatus, statusText))
    : undefined;
  return {
    identity,
    ...(params ? { params } : {}),
    ...(contexts ? { contexts } : {}),
    ...(causes?.length ? { causes } : {}),
  };
}

function localWebError(errorCode: UserClientWebErrorCode, httpCode: number, requestPath: string, phase: string, cause?: unknown) {
  const status = webErrorStatus(errorCode);
  return new ClientApiError({
    identity: { bizCode: status.bizCode, errorCode: status.errorCode, httpCode, message: status.message },
    contexts: [{ operation: "http.request", phase }],
  }, httpCode, undefined, requestPath, { cause });
}
