import { ClientApiError } from "./errors";
import { webErrorStatus, isFailureRecord, type FailureRecord, type RemoteErrorIdentity } from "../../i18n/generated/resolve-error";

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
  }).catch(cause => { throw localWebError("USER_CLIENT_WEB_API_REQUEST_FAILED", 503, path, "transport", cause); });
  const value = await readApiResponse<T>(response, path);
  if (!value.success) throw new ClientApiError(value.failure, response.status, value.remoteError, path);
  if (!response.ok) throw localWebError("USER_CLIENT_WEB_API_RESPONSE_STATUS_INVALID", 502, path, "status");
  return value.data;
}

async function readApiResponse<T>(response: Response, path: string): Promise<ApiResponse<T>> {
  let value: unknown;
  try { value = await response.json(); }
  catch (cause) { throw localWebError("USER_CLIENT_WEB_API_RESPONSE_JSON_INVALID", 502, path, "decode", cause); }
  if (!isApiResponse<T>(value)) throw localWebError("USER_CLIENT_WEB_API_RESPONSE_ENVELOPE_INVALID", 502, path, "envelope", value);
  return value;
}

function isApiResponse<T>(value: unknown): value is ApiResponse<T> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const response = value as Record<string, unknown>;
  if (response.success === true) return typeof response.bizCode === "number" && typeof response.message === "string" && "data" in response;
  return response.success === false && isFailureRecord(response.failure)
    && (response.remoteError === undefined || isFailureRecord({ identity: response.remoteError }));
}

function localWebError(errorCode: string, httpCode: number, requestPath: string, phase: string, cause?: unknown) {
  const status = webErrorStatus(errorCode);
  return new ClientApiError({
    identity: { bizCode: status.bizCode, errorCode: status.errorCode, httpCode, message: status.message },
    contexts: [{ operation: "http.request", phase }],
  }, httpCode, undefined, requestPath, { cause });
}
