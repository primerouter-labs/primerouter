import type { PartnerLlmAccountLifecycleSnapshot, PartnerLlmAccountLifecycleUpdate, PartnerLlmAccountLifecycleView } from "../api";

function mergePartnerLlmAccountLifecycleUpdate(
  rows: PartnerLlmAccountLifecycleView[], update: PartnerLlmAccountLifecycleUpdate, allowInsert = true
): PartnerLlmAccountLifecycleView[] {
  const matches = (row: PartnerLlmAccountLifecycleView) => {
    if (!allowInsert && update.credentialRegistrationId) {
      return (row.remote?.credentialRegistrationId ?? row.local?.credentialRegistrationId) === update.credentialRegistrationId;
    }
    return (update.localAccountId != null && row.local?.localAccountId === update.localAccountId) ||
    (update.credentialRegistrationId != null &&
      (row.remote?.credentialRegistrationId === update.credentialRegistrationId ||
       row.local?.credentialRegistrationId === update.credentialRegistrationId)) ||
    (update.row != null && row.lifecycleKey === update.row.lifecycleKey);
  };
  const index = rows.findIndex(matches);
  if (index < 0) return allowInsert && update.row ? [update.row, ...rows] : rows;
  let next = update.row;
  const previous = rows[index];
  // SSE omits Worker configuration fields; preserve the authenticated local values.
  if (next?.remote && !Object.prototype.hasOwnProperty.call(next.remote, "workerName")) {
    next = { ...next, remote: { ...next.remote, workerName: previous.remote?.workerName ?? null } };
  }
  if (next?.local && !Object.prototype.hasOwnProperty.call(next.local, "targetWorkerName")) {
    next = { ...next, local: { ...next.local, targetWorkerName: previous.local?.targetWorkerName ?? null } };
  }
  if (next?.accountCommand && !Object.prototype.hasOwnProperty.call(next.accountCommand, "targetWorkerName")) {
    next = { ...next, accountCommand: { ...next.accountCommand, targetWorkerName: previous.accountCommand?.targetWorkerName ?? null } };
  }
  return rows.flatMap((row, position) => position === index ? (next ? [next] : []) : matches(row) ? [] : [row]);
}

// Single-account versions follow fresh Relay/local reads serialized per account.
// Inventories exclude identities whose reads overlap their network query.
// Runtime configuration revisions do not order status,
// usage, errors or command completion, which can all change at the same revision.
export type AccountLifecycleProjection = {
  rows: PartnerLlmAccountLifecycleView[];
  snapshotVersion: string | null;
  snapshotExcludedKeys: Set<string>;
  versions: Map<string, string>;
  deletedRegistrationIds: Set<string>;
};

export function emptyAccountLifecycleProjection(): AccountLifecycleProjection {
  return { rows: [], snapshotVersion: null, snapshotExcludedKeys: new Set(), versions: new Map(), deletedRegistrationIds: new Set() };
}

function updateKeys(update: PartnerLlmAccountLifecycleUpdate): string[] {
  const keys = new Set<string>();
  const add = (kind: string, id: string | null | undefined) => { if (id != null) keys.add(`${kind}:${id}`); };
  add("registration", update.credentialRegistrationId);
  add("registration", update.row?.remote?.credentialRegistrationId);
  add("registration", update.row?.local?.credentialRegistrationId);
  add("local", update.localAccountId);
  add("local", update.row?.local?.localAccountId);
  add("account", update.row?.local?.accountKey);
  add("account", update.row?.remote?.partnerLlmAccountKey);
  add("row", update.row?.lifecycleKey);
  return [...keys];
}

function rowUpdate(row: PartnerLlmAccountLifecycleView, projectionVersion: string): PartnerLlmAccountLifecycleUpdate {
  return { projectionVersion, credentialRegistrationId: row.remote?.credentialRegistrationId ?? row.local?.credentialRegistrationId ?? null,
    localAccountId: row.local?.localAccountId ?? null, row };
}

export function applyAccountLifecycleUpdate(
  state: AccountLifecycleProjection, update: PartnerLlmAccountLifecycleUpdate, allowInsert = true
): AccountLifecycleProjection {
  const version = update.projectionVersion;
  const keys = updateKeys(update);
  if ((state.snapshotVersion != null && version <= state.snapshotVersion &&
       !keys.some(key => state.snapshotExcludedKeys.has(key))) ||
      keys.some(key => (state.versions.get(key) ?? "") >= version)) return state;
  const registrationId = update.row?.remote?.credentialRegistrationId ?? update.row?.local?.credentialRegistrationId;
  if (registrationId && state.deletedRegistrationIds.has(registrationId)) return state;
  const versions = new Map(state.versions);
  keys.forEach(key => versions.set(key, version));
  const deletedRegistrationIds = new Set(state.deletedRegistrationIds);
  if (update.registrationDeleted && update.credentialRegistrationId) deletedRegistrationIds.add(update.credentialRegistrationId);
  return { ...state, versions, deletedRegistrationIds,
    rows: mergePartnerLlmAccountLifecycleUpdate(state.rows, update, allowInsert) };
}

export function applyAccountLifecycleSnapshot(
  state: AccountLifecycleProjection, snapshot: PartnerLlmAccountLifecycleSnapshot
): AccountLifecycleProjection {
  if (state.snapshotVersion != null && snapshot.projectionVersion <= state.snapshotVersion) return state;
  let next = { ...state, versions: new Map(state.versions) };
  const excluded = new Set(snapshot.excludedKeys);
  // A new overlap exception cannot reopen an older, authoritative absence
  // boundary. Retain that earlier boundary for identities now being queried.
  if (state.snapshotVersion != null) {
    for (const key of excluded) {
      if (!state.snapshotExcludedKeys.has(key) && (next.versions.get(key) ?? "") < state.snapshotVersion) {
        next.versions.set(key, state.snapshotVersion);
      }
    }
  }
  for (const row of snapshot.rows) {
    const update = rowUpdate(row, snapshot.projectionVersion);
    if (!updateKeys(update).some(key => excluded.has(key))) next = applyAccountLifecycleUpdate(next, update);
  }
  const presentKeys = new Set(snapshot.rows.flatMap(row => updateKeys(rowUpdate(row, snapshot.projectionVersion))));
  const rows = next.rows.filter(row => {
    const keys = updateKeys(rowUpdate(row, snapshot.projectionVersion));
    // Keep updates projected after the list read; drop an absent row only at the
    // list's own boundary. That boundary also fences late inserts for absent IDs.
    const keep = keys.some(key => excluded.has(key) || presentKeys.has(key) || (next.versions.get(key) ?? "") > snapshot.projectionVersion);
    if (!keep) keys.forEach(key => next.versions.set(key, snapshot.projectionVersion));
    return keep;
  });
  const snapshotPositions = new Map(snapshot.rows.flatMap((row, index) =>
    updateKeys(rowUpdate(row, snapshot.projectionVersion)).map(key => [key, index] as const)));
  const position = (row: PartnerLlmAccountLifecycleView) => {
    const positions = updateKeys(rowUpdate(row, snapshot.projectionVersion)).flatMap(key =>
      snapshotPositions.has(key) ? [snapshotPositions.get(key)!] : []);
    return positions.length ? Math.min(...positions) : -1;
  };
  rows.sort((left, right) => position(left) - position(right));
  return { ...next, rows, snapshotVersion: snapshot.projectionVersion, snapshotExcludedKeys: excluded };
}
