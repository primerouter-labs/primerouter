import type { ClientRequestRecord } from "../../shared/api/types";
import { CLIENT_REQUEST_STATUS } from "../../shared/constants/domain";
import { translatedBusinessErrorTitle } from "../../shared/api/errors";

export function hasDiagnosticError(record: ClientRequestRecord) {
  return record.status === CLIENT_REQUEST_STATUS.FAILED || (record.status === CLIENT_REQUEST_STATUS.CANCELED && (
    record.remoteError != null || record.bizCode != null || record.errorCode != null || record.httpStatus != null
  ));
}

export function diagnosticTitle(record: ClientRequestRecord) {
  if (record.status === CLIENT_REQUEST_STATUS.FAILED) {
    return translatedBusinessErrorTitle(record.remoteError?.bizCode ?? record.bizCode);
  }
  if (record.status === CLIENT_REQUEST_STATUS.CANCELED) {
    const bizCode = record.remoteError?.bizCode ?? record.bizCode;
    return bizCode != null ? translatedBusinessErrorTitle(bizCode) : "-";
  }
  return "-";
}

export function diagnosticProtocol(path: string) {
  const protocols: Record<string, string> = {
    "/v1/responses": "Responses", "/v1/responses/compact": "Responses Compact",
    "/v1/responses/input_tokens": "Responses Token Count", "/v1/chat/completions": "Chat Completions",
    "/v1/completions": "Completions", "/v1/messages": "Messages", "/v1/messages/count_tokens": "Messages Token Count",
    "/v1/images/generations": "Images Generations", "/v1/images/edits": "Images Edits",
    "/v1/models": "Models",
  };
  return protocols[path] ?? path;
}

export function diagnosticProvider(provider: string | null | undefined, names: ReadonlyMap<string, string>) {
  const code = provider?.trim();
  return code ? names.get(code) ?? code : "-";
}

export function diagnosticEvidence(record: ClientRequestRecord) {
  const seen = new Set<string>();
  return ([
    ["publicMessage", record.publicMessage],
    ["remoteMessage", record.remoteError?.message],
    ["recordedMessage", record.message],
    ["technicalEvidence", record.diagnostic],
  ] as const).flatMap(([label, value]) => {
    const normalized = value?.trim();
    if (!normalized || seen.has(normalized)) return [];
    seen.add(normalized);
    return [{ label, value: value! }];
  });
}
