// Generated; edit the owning declarations and private canonical translations.
import en from "./en.json";
import zh from "./zh.json";
import ru from "./ru.json";
import symbols from "./symbols.json";
import statuses from "./web-statuses.json";

export type ErrorParameters = Record<string, string | number | boolean | null>;
export type RemoteErrorIdentity = { bizCode: number; errorCode: string; httpCode: number; message: string; protocolCode?: string | null };
export type OperationContext = { operation: string; phase?: string | null; requestId?: string | null; attemptId?: string | null };
export type FailureRecord = { identity: RemoteErrorIdentity; params?: ErrorParameters; contexts?: OperationContext[]; causes?: FailureRecord[] };
const dictionaries: Record<string, Record<string, string>> = { en, zh, ru };
const identities: Record<string, number[]> = symbols;
const knownCodes = new Set(Object.values(identities).flat());
const codesByNumber = new Map<number, string>(Object.entries(identities).flatMap(([code, numbers]) => numbers.map(number => [number, code] as [number, string])));

export function errorCodeForBizCode(bizCode: number | null | undefined): string | undefined {
  return bizCode == null ? undefined : codesByNumber.get(bizCode);
}

export function isFailureRecord(value: unknown): value is FailureRecord {
  const pending: unknown[] = [value], seen = new Set<unknown>();
  const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
  const text = (value: unknown): value is string => typeof value === "string" && value.trim().length > 0 && value === value.trim();
  while (pending.length) {
    const item = pending.pop();
    if (!object(item) || seen.has(item)) return false;
    seen.add(item);
    const identity = item.identity;
    if (!object(identity) || typeof identity.bizCode !== "number" || !Number.isSafeInteger(identity.bizCode) || identity.bizCode <= 0
      || typeof identity.errorCode !== "string" || !/^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/.test(identity.errorCode)
      || typeof identity.httpCode !== "number" || !Number.isInteger(identity.httpCode) || identity.httpCode < 100 || identity.httpCode > 599
      || !text(identity.message) || identity.protocolCode != null && !text(identity.protocolCode)) return false;
    if (item.params !== undefined && (!object(item.params) || !Object.values(item.params).every(parameter => parameter === null
      || ["string", "boolean"].includes(typeof parameter) || typeof parameter === "number" && Number.isFinite(parameter)))) return false;
    if (item.contexts !== undefined && (!Array.isArray(item.contexts) || !item.contexts.every(context => object(context) && text(context.operation)
      && ["phase", "requestId", "attemptId"].every(key => context[key] == null || text(context[key]))))) return false;
    if (item.causes !== undefined) {
      if (!Array.isArray(item.causes)) return false;
      pending.push(...item.causes);
    }
  }
  return true;
}

export function errorMessage(locale: string | undefined, bizCode: number | null | undefined, params: ErrorParameters = {}): string | undefined {
  if (bizCode == null) return undefined;
  const language = locale?.toLowerCase().split(/[-_]/)[0] ?? "en";
  const template = (dictionaries[language] ?? dictionaries.en)[String(bizCode)];
  return template?.replace(/\{\{?([A-Za-z_]\w*)\}?\}/g, (_, key: string) => {
    const value = params && typeof params === "object" ? params[key] : undefined;
    return value == null || !["string", "number", "boolean"].includes(typeof value) ? "—" : String(value);
  });
}

// Symbol-only presentation is diagnostic, never a business-action classifier.
export function errorCodeMessage(locale: string | undefined, errorCode: string, params: ErrorParameters = {}): string | undefined {
  const codes = Object.hasOwn(identities, errorCode) ? identities[errorCode] : undefined;
  return codes?.length === 1 ? errorMessage(locale, codes[0], params) : undefined;
}

export function matchesErrorIdentity(bizCode: number, errorCode: string): boolean {
  return !knownCodes.has(bizCode) || Object.hasOwn(identities, errorCode) && identities[errorCode].includes(bizCode);
}

export function failureMessage(locale: string | undefined, failure: { identity: { bizCode: number; errorCode?: string | null }; params?: ErrorParameters; contexts?: unknown[]; causes?: unknown[] } | null | undefined): string {
  const unknown = () => errorMessage(locale, 100006)!;
  if (!failure || typeof failure !== "object" || !failure.identity || typeof failure.identity !== "object") return unknown();
  const { bizCode, errorCode } = failure.identity;
  if (errorCode && !matchesErrorIdentity(bizCode, errorCode)) return unknown();
  return errorMessage(locale, bizCode, failure.params) ?? unknown();
}

export function webErrorStatus(errorCode: string) {
  const status = statuses.find(value => value.errorCode === errorCode);
  if (!status) throw new Error("Unregistered Web error: " + errorCode);
  return status;
}
