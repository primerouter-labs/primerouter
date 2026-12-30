/**
 * Compile-time validated Web and API error codes.
 *
 * - `UserClientWebErrorCode` mirrors `src/shared/api/browser-statuses.json` 1-to-1.
 * - `ApiErrorCode` mirrors keys of generated `BizCodes` (`src/i18n/generated/biz-codes.ts`).
 */

import { BizCodes } from "../../i18n/generated/biz-codes";

export const UserClientWebErrorCode = {
  USER_CLIENT_WEB_API_REQUEST_FAILED: "USER_CLIENT_WEB_API_REQUEST_FAILED",
  USER_CLIENT_WEB_API_RESPONSE_JSON_INVALID: "USER_CLIENT_WEB_API_RESPONSE_JSON_INVALID",
  USER_CLIENT_WEB_API_RESPONSE_STATUS_INVALID: "USER_CLIENT_WEB_API_RESPONSE_STATUS_INVALID",
  USER_CLIENT_WEB_API_RESPONSE_ENVELOPE_INVALID: "USER_CLIENT_WEB_API_RESPONSE_ENVELOPE_INVALID",
  USER_CLIENT_WEB_CLIPBOARD_COPY_FAILED: "USER_CLIENT_WEB_CLIPBOARD_COPY_FAILED",
  USER_CLIENT_WEB_I18N_DICTIONARY_MISSING: "USER_CLIENT_WEB_I18N_DICTIONARY_MISSING",
  USER_CLIENT_WEB_POLICY_SYNC_INCOMPLETE: "USER_CLIENT_WEB_POLICY_SYNC_INCOMPLETE",
} as const;
export type UserClientWebErrorCode =
  (typeof UserClientWebErrorCode)[keyof typeof UserClientWebErrorCode];

export type ApiErrorCode = keyof typeof BizCodes;

/**
 * Typed key-mirror over generated `BizCodes` so references like
 * `ApiErrorCode.USER_DESKTOP_TOOL_CONFIG_NO_CLAUDE_MODELS` are compile-time verified.
 */
export const ApiErrorCode = Object.freeze(
  Object.fromEntries(Object.keys(BizCodes).map((key) => [key, key])),
) as { readonly [K in keyof typeof BizCodes]: K };

/** Compile-time validated API error code literal helper. */
export function apiErrorCode<K extends ApiErrorCode>(code: K): K {
  return code;
}
