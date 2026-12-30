import statuses from "./browser-statuses.json";
import type { ErrorParameters, FailureRecord } from "../../i18n/generated/resolve-error";
import type { UserClientWebErrorCode } from "../constants/error-codes";

export function browserFailure(errorCode: UserClientWebErrorCode, params: ErrorParameters = {}): FailureRecord {
  const status = statuses.find(value => value.errorCode === errorCode);
  if (!status) throw new Error("Unregistered browser error: " + errorCode);
  return {
    identity: { bizCode: status.bizCode, errorCode, httpCode: status.httpCode, message: status.message },
    params,
  };
}
