import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getBuiltinTheme, getDefaultTheme, listBuiltinThemes } from "./themes";
import type { Theme } from "./types";
import { validateTheme } from "./validateTheme";

const SNAPSHOT_COMMAND = "theme_authority_snapshot";
const MUTATE_COMMAND = "theme_authority_mutate";
const CHANGED_EVENT = "hylla://theme-authority-changed";
const SCHEMA_VERSION = 1;
const MAX_RECORDS = 512;
const MAX_DIAGNOSTICS = 512;
const REPLAY_RECEIPT_CAPACITY = 256;
const MAX_SAFE_REVISION = Number.MAX_SAFE_INTEGER;
const INITIAL_RETRY_DELAY_MS = 100;
const MAX_RETRY_DELAY_MS = 1_000;
const CONFLICT_REASONS = ["invalid-shape", "reserved", "duplicate"] as const;
const RECEIPT_OUTCOMES = ["committed", "unchanged"] as const;
const CANONICAL_UUID =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

type JsonPrimitive = string | number | boolean | null;
export type ThemeAuthorityJsonValue =
  | JsonPrimitive
  | ThemeAuthorityJsonValue[]
  | { [key: string]: ThemeAuthorityJsonValue };
type AuthorityOperation =
  | { kind: "select"; themeId: string }
  | { kind: "upsert"; record: ThemeAuthorityJsonValue }
  | { kind: "delete"; themeId: string }
  | { kind: "repairIds" };

export type CustomThemeConflictReason = (typeof CONFLICT_REASONS)[number];

export type ThemeAuthorityConflict = {
  index: number;
  id?: string;
  reasons: CustomThemeConflictReason[];
};

export type CustomThemeConflict = {
  id?: string;
  reasons: CustomThemeConflictReason[];
  records: Array<{ index: number; theme: unknown }>;
};

export type CustomThemeInventory = {
  usable: Theme[];
  conflicts: CustomThemeConflict[];
};

export type CustomThemeDeletionReceipt = {
  id: string;
  /** Safe frontend projection of the record that was removed. */
  theme: Theme;
  /** Exact durable authority record used for a lossless Upsert restore. */
  record: ThemeAuthorityJsonValue;
  /** Exact authority revision published by the deletion. */
  revision: number;
  /** Backend-authorized selection in the snapshot read before the deletion. */
  selectedThemeIdBeforeDeletion: string;
  /**
   * Backend-authorized selection in the accepted mutation result snapshot.
   * A replay may observe a snapshot newer than the deletion revision.
   */
  selectedThemeIdObservedInResultSnapshot: string;
  /** Revision of the result snapshot containing the observed selection. */
  resultSnapshotRevision: number;
};

export type CustomThemeRepair = {
  index: number;
  from: string;
  to: string;
};

export type CustomThemeRepairResult = {
  repairs: CustomThemeRepair[];
};

export type ThemeAuthoritySnapshot = {
  schemaVersion: number;
  revision: number;
  replayReceiptCapacity: number;
  oldestReplayRevision?: number;
  selectedThemeId: string;
  records: ThemeAuthorityJsonValue[];
  usableRecords: Theme[];
  conflicts: ThemeAuthorityConflict[];
  migrationDiagnostics: string[];
};

export type ThemeAuthorityMutationResult = {
  status: "committed" | "unchanged" | "replayed";
  requestId: string;
  revision: number;
  originalOutcome: "committed" | "unchanged";
  snapshot: ThemeAuthoritySnapshot;
  repairs: CustomThemeRepair[];
};

type DecodedDelivery =
  | { status: "delivered" }
  | { status: "failed"; message: string };

type DecodedAcceptedMutation = ThemeAuthorityMutationResult & {
  delivery: DecodedDelivery;
  maintenanceMessage?: string;
};

type DecodedMutationResponse =
  | DecodedAcceptedMutation
  | {
      status: "conflict";
      requestId: string;
      expectedRevision: number;
      currentRevision: number;
      snapshot: ThemeAuthoritySnapshot;
    }
  | { status: "rejected"; requestId: string; message: string }
  | { status: "retryable"; requestId: string; message: string };

type ThemeAuthorityChangedEvent = {
  schemaVersion: number;
  requestId: string;
  revision: number;
  outcome: "committed" | "unchanged";
};

let installedSnapshot: ThemeAuthoritySnapshot | null = null;

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasOwn(value: object, key: PropertyKey): boolean {
  return Object.getOwnPropertyDescriptor(value, key) !== undefined;
}

function hasExactKeys(
  value: Record<string, unknown>,
  required: readonly string[],
  optional: readonly string[] = [],
): boolean {
  const allowed = new Set([...required, ...optional]);
  return (
    required.every((key) => hasOwn(value, key)) &&
    Object.keys(value).every((key) => allowed.has(key))
  );
}

function isSafeInteger(value: unknown, minimum = 0): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= minimum &&
    value <= MAX_SAFE_REVISION
  );
}

function isSafeThemeId(value: unknown): value is string {
  if (typeof value !== "string" || !/^[a-z0-9][a-z0-9-]{1,63}$/.test(value)) {
    return false;
  }
  return !/^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/.test(value);
}

function isWellFormedUnicode(value: string): boolean {
  for (let index = 0; index < value.length; index += 1) {
    const unit = value.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      if (index + 1 >= value.length) return false;
      const next = value.charCodeAt(index + 1);
      if (next < 0xdc00 || next > 0xdfff) return false;
      index += 1;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return false;
    }
  }
  return true;
}

function prototypeChainHasToJson(prototype: object | null): boolean {
  for (
    let candidate = prototype;
    candidate !== null;
    candidate = Object.getPrototypeOf(candidate)
  ) {
    if (Object.getOwnPropertyDescriptor(candidate, "toJSON")) return true;
  }
  return false;
}

function isJsonValueInner(value: unknown, ancestors: Set<object>): boolean {
  if (value === null || typeof value === "boolean") {
    return true;
  }
  if (typeof value === "string") return isWellFormedUnicode(value);
  if (typeof value === "number") {
    return (
      Number.isFinite(value) &&
      !Object.is(value, -0) &&
      (!Number.isInteger(value) || Number.isSafeInteger(value))
    );
  }
  if (typeof value !== "object") return false;
  if (ancestors.has(value)) return false;
  ancestors.add(value);
  try {
    if (Object.getOwnPropertySymbols(value).length > 0) return false;
    const prototype = Object.getPrototypeOf(value);
    if (prototypeChainHasToJson(prototype)) return false;
    const descriptors = Object.getOwnPropertyDescriptors(value);
    const names = Object.getOwnPropertyNames(value);
    if (Array.isArray(value)) {
      if (prototype !== Array.prototype) return false;
      const lengthDescriptor = descriptors.length;
      if (
        !lengthDescriptor ||
        !hasOwn(lengthDescriptor, "value") ||
        !Number.isSafeInteger(lengthDescriptor.value) ||
        lengthDescriptor.value < 0 ||
        names.length !== lengthDescriptor.value + 1
      ) {
        return false;
      }
      for (let index = 0; index < lengthDescriptor.value; index += 1) {
        const descriptor = descriptors[String(index)];
        if (
          !descriptor ||
          !hasOwn(descriptor, "value") ||
          !isJsonValueInner(descriptor.value, ancestors)
        ) {
          return false;
        }
      }
      return names.every(
        (name) =>
          name === "length" ||
          (/^(0|[1-9]\d*)$/.test(name) &&
            Number(name) < lengthDescriptor.value),
      );
    }
    if (prototype !== Object.prototype && prototype !== null) return false;
    for (const name of names) {
      const descriptor = descriptors[name];
      if (
        name === "toJSON" ||
        !isWellFormedUnicode(name) ||
        !descriptor ||
        !descriptor.enumerable ||
        !hasOwn(descriptor, "value") ||
        !isJsonValueInner(descriptor.value, ancestors)
      ) {
        return false;
      }
    }
    return true;
  } catch {
    return false;
  } finally {
    ancestors.delete(value);
  }
}

function isJsonValue(value: unknown): value is ThemeAuthorityJsonValue {
  return isJsonValueInner(value, new Set());
}

function normalizeJsonValue(
  value: ThemeAuthorityJsonValue,
): ThemeAuthorityJsonValue {
  if (value === null || typeof value !== "object") return value;
  const descriptors = Object.getOwnPropertyDescriptors(value);
  if (Array.isArray(value)) {
    const lengthDescriptor = Object.getOwnPropertyDescriptor(value, "length");
    if (
      !lengthDescriptor ||
      !hasOwn(lengthDescriptor, "value") ||
      typeof lengthDescriptor.value !== "number"
    ) {
      throw new Error("Malformed portable JSON array.");
    }
    const length = lengthDescriptor.value;
    const normalized: ThemeAuthorityJsonValue[] = [];
    for (let index = 0; index < length; index += 1) {
      normalized.push(
        normalizeJsonValue(
          descriptors[String(index)].value as ThemeAuthorityJsonValue,
        ),
      );
    }
    return normalized;
  }
  const normalized: { [key: string]: ThemeAuthorityJsonValue } =
    Object.create(null);
  for (const name of Object.getOwnPropertyNames(value)) {
    normalized[name] = normalizeJsonValue(
      descriptors[name].value as ThemeAuthorityJsonValue,
    );
  }
  return normalized;
}

function normalizeUnknownJson(
  value: unknown,
  malformedMessage: string,
): ThemeAuthorityJsonValue {
  if (!isJsonValue(value)) throw new Error(malformedMessage);
  try {
    return normalizeJsonValue(value);
  } catch {
    throw new Error(malformedMessage);
  }
}

function cloneTheme(theme: Theme): Theme {
  return normalizeUnknownJson(
    theme,
    "Malformed normalized theme.",
  ) as unknown as Theme;
}

function cloneSnapshot(
  snapshot: ThemeAuthoritySnapshot,
): ThemeAuthoritySnapshot {
  return normalizeUnknownJson(
    snapshot,
    "Malformed normalized theme authority snapshot.",
  ) as unknown as ThemeAuthoritySnapshot;
}

function decodeRepair(input: unknown): CustomThemeRepair {
  const value = normalizeUnknownJson(
    input,
    "Malformed theme authority mutation repair.",
  );
  if (
    !isObject(value) ||
    !hasExactKeys(value, ["index", "from", "to"]) ||
    !isSafeInteger(value.index) ||
    typeof value.from !== "string" ||
    !isSafeThemeId(value.to)
  ) {
    throw new Error("Malformed theme authority mutation repair.");
  }
  return { index: value.index, from: value.from, to: value.to };
}

function decodeRepairs(value: unknown): CustomThemeRepair[] {
  if (!Array.isArray(value) || value.length > MAX_RECORDS) {
    throw new Error("Malformed theme authority mutation repairs.");
  }
  return value.map(decodeRepair);
}

function decodeConflict(
  input: unknown,
  records: readonly ThemeAuthorityJsonValue[],
): ThemeAuthorityConflict {
  const value = normalizeUnknownJson(
    input,
    "Malformed theme authority conflict.",
  );
  if (
    !isObject(value) ||
    !hasExactKeys(value, ["index", "reasons"], ["id"]) ||
    !isSafeInteger(value.index) ||
    value.index >= records.length ||
    (hasOwn(value, "id") && typeof value.id !== "string") ||
    !Array.isArray(value.reasons) ||
    value.reasons.length === 0 ||
    !value.reasons.every(
      (reason): reason is CustomThemeConflictReason =>
        typeof reason === "string" &&
        CONFLICT_REASONS.includes(reason as CustomThemeConflictReason),
    ) ||
    new Set(value.reasons).size !== value.reasons.length
  ) {
    throw new Error("Malformed theme authority conflict.");
  }
  const record = records[value.index];
  const recordId = isObject(record) ? record.id : undefined;
  if (
    (typeof recordId === "string" && value.id !== recordId) ||
    (typeof recordId !== "string" && hasOwn(value, "id"))
  ) {
    throw new Error("Malformed theme authority conflict identity.");
  }
  return {
    index: value.index,
    ...(typeof value.id === "string" ? { id: value.id } : {}),
    reasons: [...value.reasons],
  };
}

function decodeTheme(value: unknown, label: string): Theme {
  const normalized = normalizeUnknownJson(
    value,
    `Malformed theme authority ${label}.`,
  );
  const validated = validateTheme(normalized);
  if (
    !validated.ok ||
    !isSafeThemeId(isObject(normalized) ? normalized.id : undefined)
  ) {
    const detail = validated.ok
      ? "id is not safe on every supported platform"
      : validated.error;
    throw new Error(`Malformed theme authority ${label}: ${detail}.`);
  }
  return validated.theme;
}

function expectedConflictReasons(
  record: ThemeAuthorityJsonValue,
  idCounts: ReadonlyMap<string, number>,
): CustomThemeConflictReason[] {
  const reasons: CustomThemeConflictReason[] = [];
  const validated = validateTheme(record);
  const id = isObject(record) ? record.id : undefined;
  if (!validated.ok || !isSafeThemeId(id)) reasons.push("invalid-shape");
  if (typeof id === "string" && getBuiltinTheme(id)) reasons.push("reserved");
  if (typeof id === "string" && (idCounts.get(id) ?? 0) > 1) {
    reasons.push("duplicate");
  }
  return reasons;
}

function canonicalJson(value: ThemeAuthorityJsonValue): string {
  if (Array.isArray(value)) {
    return `[${value.map(canonicalJson).join(",")}]`;
  }
  if (isObject(value)) {
    return `{${Object.keys(value)
      .sort()
      .map(
        (key) =>
          `${JSON.stringify(key)}:${canonicalJson(
            value[key] as ThemeAuthorityJsonValue,
          )}`,
      )
      .join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}

function hasSameCanonicalRecords(
  actual: readonly ThemeAuthorityJsonValue[],
  expected: readonly ThemeAuthorityJsonValue[],
): boolean {
  return (
    actual.length === expected.length &&
    actual.every(
      (record, index) =>
        canonicalJson(record) === canonicalJson(expected[index]),
    )
  );
}

function decodeSnapshot(input: unknown): ThemeAuthoritySnapshot {
  const value = normalizeUnknownJson(
    input,
    "Malformed theme authority snapshot.",
  );
  if (
    !isObject(value) ||
    !hasExactKeys(
      value,
      [
        "schemaVersion",
        "revision",
        "replayReceiptCapacity",
        "selectedThemeId",
        "records",
        "usableRecords",
        "conflicts",
        "migrationDiagnostics",
      ],
      ["oldestReplayRevision"],
    ) ||
    value.schemaVersion !== SCHEMA_VERSION ||
    !isSafeInteger(value.revision, 1) ||
    value.replayReceiptCapacity !== REPLAY_RECEIPT_CAPACITY ||
    (hasOwn(value, "oldestReplayRevision") &&
      !isSafeInteger(value.oldestReplayRevision, 1)) ||
    typeof value.selectedThemeId !== "string" ||
    !Array.isArray(value.records) ||
    value.records.length > MAX_RECORDS ||
    !value.records.every(isJsonValue) ||
    !Array.isArray(value.usableRecords) ||
    !Array.isArray(value.conflicts)
  ) {
    throw new Error("Malformed theme authority snapshot.");
  }
  const records = value.records as ThemeAuthorityJsonValue[];
  const idCounts = new Map<string, number>();
  for (const record of records) {
    const id = isObject(record) ? record.id : undefined;
    if (typeof id === "string") {
      idCounts.set(id, (idCounts.get(id) ?? 0) + 1);
    }
  }
  const conflicts = value.conflicts.map((conflict) =>
    decodeConflict(conflict, records),
  );
  const expectedConflicts = records.flatMap((record, index) => {
    const reasons = expectedConflictReasons(record, idCounts);
    return reasons.length > 0 ? [{ index, reasons }] : [];
  });
  if (conflicts.length !== expectedConflicts.length) {
    throw new Error("Malformed theme authority conflict classification.");
  }
  const conflictIndexes = new Set<number>();
  for (const [position, conflict] of conflicts.entries()) {
    if (conflictIndexes.has(conflict.index)) {
      throw new Error("Malformed theme authority duplicate conflict index.");
    }
    const expected = expectedConflicts[position];
    if (
      conflict.index !== expected.index ||
      expected.reasons.length !== conflict.reasons.length ||
      expected.reasons.some(
        (reason, index) => reason !== conflict.reasons[index],
      )
    ) {
      throw new Error("Malformed theme authority conflict classification.");
    }
    conflictIndexes.add(conflict.index);
  }
  const usableRaw = records.filter((_, index) => !conflictIndexes.has(index));
  if (
    value.usableRecords.length !== usableRaw.length ||
    !value.usableRecords.every(
      (record, index) =>
        isJsonValue(record) &&
        canonicalJson(record) === canonicalJson(usableRaw[index]),
    )
  ) {
    throw new Error("Malformed theme authority usable-record projection.");
  }
  const usableRecords = value.usableRecords.map((record) =>
    decodeTheme(record, "usable record"),
  );
  const oldestReplayRevision = value.oldestReplayRevision;
  const expectedOldestReplayRevision =
    value.revision === 1
      ? undefined
      : Math.max(2, value.revision - REPLAY_RECEIPT_CAPACITY + 1);
  if (
    !Array.isArray(value.migrationDiagnostics) ||
    value.migrationDiagnostics.length > MAX_DIAGNOSTICS ||
    !value.migrationDiagnostics.every(
      (diagnostic) => typeof diagnostic === "string",
    ) ||
    oldestReplayRevision !== expectedOldestReplayRevision
  ) {
    throw new Error("Malformed theme authority snapshot diagnostics.");
  }
  const selectedAuthorized =
    getBuiltinTheme(value.selectedThemeId) !== undefined ||
    usableRecords.some((theme) => theme.id === value.selectedThemeId);
  if (!selectedAuthorized) {
    throw new Error("Malformed theme authority selected theme.");
  }
  return {
    schemaVersion: SCHEMA_VERSION,
    revision: value.revision,
    replayReceiptCapacity: REPLAY_RECEIPT_CAPACITY,
    ...(typeof oldestReplayRevision === "number"
      ? { oldestReplayRevision }
      : {}),
    selectedThemeId: value.selectedThemeId,
    records,
    usableRecords,
    conflicts,
    migrationDiagnostics: [...value.migrationDiagnostics],
  };
}

function decodeDelivery(input: unknown): DecodedDelivery {
  const value = normalizeUnknownJson(
    input,
    "Malformed theme authority event-delivery result.",
  );
  if (!isObject(value) || typeof value.status !== "string") {
    throw new Error("Malformed theme authority event-delivery result.");
  }
  if (value.status === "delivered" && hasExactKeys(value, ["status"])) {
    return { status: "delivered" };
  }
  if (
    value.status === "failed" &&
    hasExactKeys(value, ["status", "message"]) &&
    typeof value.message === "string"
  ) {
    return { status: "failed", message: value.message };
  }
  throw new Error("Malformed theme authority event-delivery result.");
}

function decodeMutationResponse(input: unknown): DecodedMutationResponse {
  const value = normalizeUnknownJson(
    input,
    "Malformed theme authority mutation response.",
  );
  if (!isObject(value) || typeof value.status !== "string") {
    throw new Error("Malformed theme authority mutation response.");
  }
  if (value.status === "rejected" || value.status === "retryable") {
    if (
      !hasExactKeys(value, ["status", "requestId", "message"]) ||
      typeof value.requestId !== "string" ||
      !CANONICAL_UUID.test(value.requestId) ||
      typeof value.message !== "string"
    ) {
      throw new Error("Malformed theme authority mutation response.");
    }
    return {
      status: value.status,
      requestId: value.requestId,
      message: value.message,
    };
  }
  if (value.status === "conflict") {
    if (
      !hasExactKeys(value, [
        "status",
        "requestId",
        "expectedRevision",
        "currentRevision",
        "snapshot",
      ]) ||
      typeof value.requestId !== "string" ||
      !CANONICAL_UUID.test(value.requestId) ||
      !isSafeInteger(value.expectedRevision) ||
      !isSafeInteger(value.currentRevision, 1) ||
      value.expectedRevision === value.currentRevision
    ) {
      throw new Error("Malformed theme authority conflict response.");
    }
    const snapshot = decodeSnapshot(value.snapshot);
    if (snapshot.revision !== value.currentRevision) {
      throw new Error("Malformed theme authority conflict revision.");
    }
    return {
      status: "conflict",
      requestId: value.requestId,
      expectedRevision: value.expectedRevision,
      currentRevision: value.currentRevision,
      snapshot,
    };
  }
  const replayed = value.status === "replayed";
  if (
    value.status !== "committed" &&
    value.status !== "unchanged" &&
    !replayed
  ) {
    throw new Error("Malformed theme authority mutation status.");
  }
  const required = [
    "status",
    "requestId",
    "revision",
    "snapshot",
    "repairs",
    "delivery",
  ];
  if (replayed) required.push("originalOutcome");
  if (
    !hasExactKeys(value, required, replayed ? [] : ["maintenanceMessage"]) ||
    typeof value.requestId !== "string" ||
    !CANONICAL_UUID.test(value.requestId) ||
    !isSafeInteger(value.revision, 1) ||
    (replayed
      ? !RECEIPT_OUTCOMES.includes(
          value.originalOutcome as (typeof RECEIPT_OUTCOMES)[number],
        )
      : hasOwn(value, "maintenanceMessage") &&
        typeof value.maintenanceMessage !== "string")
  ) {
    throw new Error("Malformed theme authority accepted mutation response.");
  }
  const snapshot = decodeSnapshot(value.snapshot);
  if (
    (!replayed && snapshot.revision !== value.revision) ||
    (replayed &&
      (snapshot.oldestReplayRevision === undefined ||
        value.revision < snapshot.oldestReplayRevision ||
        value.revision > snapshot.revision))
  ) {
    throw new Error("Malformed theme authority accepted mutation revision.");
  }
  const status = value.status as "committed" | "unchanged" | "replayed";
  return {
    status,
    requestId: value.requestId,
    revision: value.revision,
    originalOutcome: replayed
      ? (value.originalOutcome as "committed" | "unchanged")
      : (status as "committed" | "unchanged"),
    snapshot,
    repairs: decodeRepairs(value.repairs),
    delivery: decodeDelivery(value.delivery),
    ...(!replayed && typeof value.maintenanceMessage === "string"
      ? { maintenanceMessage: value.maintenanceMessage }
      : {}),
  };
}

function decodeChangedEvent(input: unknown): ThemeAuthorityChangedEvent {
  const value = normalizeUnknownJson(
    input,
    "Malformed theme authority changed event.",
  );
  if (
    !isObject(value) ||
    !hasExactKeys(value, [
      "schemaVersion",
      "requestId",
      "revision",
      "outcome",
    ]) ||
    value.schemaVersion !== SCHEMA_VERSION ||
    typeof value.requestId !== "string" ||
    !CANONICAL_UUID.test(value.requestId) ||
    !isSafeInteger(value.revision, 1) ||
    !RECEIPT_OUTCOMES.includes(
      value.outcome as (typeof RECEIPT_OUTCOMES)[number],
    )
  ) {
    throw new Error("Malformed theme authority changed event.");
  }
  return {
    schemaVersion: SCHEMA_VERSION,
    requestId: value.requestId,
    revision: value.revision,
    outcome: value.outcome as "committed" | "unchanged",
  };
}

function installSnapshot(
  candidate: ThemeAuthoritySnapshot,
): ThemeAuthoritySnapshot {
  if (
    installedSnapshot === null ||
    candidate.revision > installedSnapshot.revision
  ) {
    installedSnapshot = cloneSnapshot(candidate);
  } else if (
    candidate.revision === installedSnapshot.revision &&
    canonicalJson(candidate as unknown as ThemeAuthorityJsonValue) !==
      canonicalJson(installedSnapshot as unknown as ThemeAuthorityJsonValue)
  ) {
    throw new Error(
      `Theme authority returned different snapshots for revision ${candidate.revision}.`,
    );
  }
  return cloneSnapshot(installedSnapshot);
}

/**
 * Reads the durable theme authority, or `null` when NO authority sits behind
 * the bridge. WHY the null arm: the authority is a desktop-shell capability and
 * the app also runs a browser leg, where the command is unserved and answers
 * nothing. A serving command always yields an object, so nullish = absent, not
 * corrupt — a present-but-wrong payload still throws and reaches the user.
 */
export async function loadThemeAuthoritySnapshot(): Promise<ThemeAuthoritySnapshot | null> {
  const response = await invoke<unknown>(SNAPSHOT_COMMAND);
  if (response === null || response === undefined) return null;
  return installSnapshot(decodeSnapshot(response));
}

/** Snapshot for paths that cannot proceed without an authority to act on. */
async function requireThemeAuthoritySnapshot(): Promise<ThemeAuthoritySnapshot> {
  const snapshot = await loadThemeAuthoritySnapshot();
  if (snapshot === null) throw new Error("Theme authority is unavailable.");
  return snapshot;
}

function builtinIds(builtinThemes: readonly Theme[]): Set<string> {
  return new Set(builtinThemes.map((theme) => theme.id));
}

/** Local projection helper retained for callers inspecting validated Themes. */
export function inspectCustomThemeRecords(
  records: readonly Theme[],
  builtinThemes: readonly Theme[] = listBuiltinThemes(),
): CustomThemeInventory {
  const reserved = builtinIds(builtinThemes);
  const groups = new Map<string, Array<{ index: number; theme: Theme }>>();
  records.forEach((theme, index) => {
    const group = groups.get(theme.id) ?? [];
    group.push({ index, theme: cloneTheme(theme) });
    groups.set(theme.id, group);
  });
  const usable: Theme[] = [];
  const conflicts: CustomThemeConflict[] = [];
  for (const [id, group] of groups) {
    const reasons: CustomThemeConflictReason[] = [];
    if (reserved.has(id)) reasons.push("reserved");
    if (group.length > 1) reasons.push("duplicate");
    if (reasons.length > 0) {
      conflicts.push({ id, reasons, records: group });
    } else {
      usable.push(group[0].theme);
    }
  }
  return { usable, conflicts };
}

function inventoryFromSnapshot(
  snapshot: ThemeAuthoritySnapshot,
): CustomThemeInventory {
  const groups: CustomThemeConflict[] = [];
  const byId = new Map<string, CustomThemeConflict>();
  for (const conflict of snapshot.conflicts) {
    const item = {
      index: conflict.index,
      theme: structuredClone(snapshot.records[conflict.index]),
    };
    if (conflict.id === undefined) {
      groups.push({
        reasons: [...conflict.reasons],
        records: [item],
      });
      continue;
    }
    let group = byId.get(conflict.id);
    if (!group) {
      group = { id: conflict.id, reasons: [], records: [] };
      byId.set(conflict.id, group);
      groups.push(group);
    }
    for (const reason of conflict.reasons) {
      if (!group.reasons.includes(reason)) group.reasons.push(reason);
    }
    group.records.push(item);
  }
  return {
    usable: snapshot.usableRecords.map(cloneTheme),
    conflicts: groups,
  };
}

/** Returns safe runtime themes plus exact diagnostics for quarantined records. */
export async function getCustomThemeInventory(): Promise<CustomThemeInventory> {
  return inventoryFromSnapshot(await requireThemeAuthoritySnapshot());
}

/** Compatibility view used by runtime callers; quarantined records stay stored. */
export async function listCustomThemes(): Promise<Theme[]> {
  return (await getCustomThemeInventory()).usable;
}

/** Rejects attempts to give writable custom state a builtin-owned identity. */
export function assertCustomThemeIdNotReserved(
  id: string,
  builtinThemes: readonly Theme[] = listBuiltinThemes(),
): void {
  if (builtinIds(builtinThemes).has(id)) {
    throw new Error(
      `Theme id "${id}" is reserved by a built-in theme. Choose a different id.`,
    );
  }
}

/** Builtins own reserved ids even if an unsafe caller supplies raw customs. */
export function resolveAuthorizedTheme(
  id: string,
  customThemes: readonly Theme[],
): Theme {
  return (
    getBuiltinTheme(id) ??
    customThemes.find((theme) => theme.id === id) ??
    getDefaultTheme()
  );
}

function waitBeforeRetry(attempt: number): Promise<void> {
  const delay = Math.min(
    INITIAL_RETRY_DELAY_MS * 2 ** Math.min(attempt - 1, 4),
    MAX_RETRY_DELAY_MS,
  );
  return new Promise((resolve) => setTimeout(resolve, delay));
}

function reportAcceptedDiagnostics(response: DecodedAcceptedMutation): void {
  if (response.delivery.status === "failed") {
    console.warn(
      `[hylla] theme authority committed revision ${response.revision}, but change-event delivery failed: ${response.delivery.message}`,
    );
  }
  if (response.maintenanceMessage) {
    console.warn(
      `[hylla] theme authority committed revision ${response.revision}, but maintenance failed: ${response.maintenanceMessage}`,
    );
  }
}

function assertPortableOperation(operation: AuthorityOperation): void {
  if (!isJsonValue(operation as unknown)) {
    throw new Error(
      "Theme authority mutation operation is not portable JSON and was not sent.",
    );
  }
}

function assertPortableRequest(request: unknown): void {
  if (!isJsonValue(request)) {
    throw new Error(
      "Theme authority mutation request became non-portable JSON and was not sent.",
    );
  }
}

async function mutateAuthority(
  expectedRevision: number,
  operation: AuthorityOperation,
  validateAccepted?: (response: DecodedAcceptedMutation) => void,
): Promise<ThemeAuthorityMutationResult> {
  const expectedAcceptedRevision = expectedRevision + 1;
  if (!isSafeInteger(expectedAcceptedRevision, 1)) {
    throw new Error(
      "Theme authority revision cannot be advanced within portable JSON.",
    );
  }
  assertPortableOperation(operation);
  const clonedOperation = normalizeJsonValue(
    operation as unknown as ThemeAuthorityJsonValue,
  ) as unknown as AuthorityOperation;
  assertPortableOperation(clonedOperation);
  const requestId = crypto.randomUUID();
  const pristineRequest = {
    requestId,
    expectedRevision,
    operation: clonedOperation,
  };
  if (!CANONICAL_UUID.test(requestId)) {
    throw new Error(
      "The platform generated an invalid theme mutation requestId.",
    );
  }
  assertPortableRequest(pristineRequest);
  // Ambiguous failures stay pending: only replaying this exact requestId can
  // distinguish a lost committed response from a mutation that never ran.
  for (let attempt = 1; ; attempt += 1) {
    const request = structuredClone(pristineRequest);
    assertPortableRequest(request);
    let wire: unknown;
    try {
      wire = await invoke<unknown>(MUTATE_COMMAND, { request });
    } catch {
      await waitBeforeRetry(attempt);
      continue;
    }
    const response = decodeMutationResponse(wire);
    if (response.requestId !== requestId) {
      throw new Error("Malformed theme authority mutation request identity.");
    }
    if (response.status === "retryable") {
      await waitBeforeRetry(attempt);
      continue;
    }
    if (response.status === "rejected") {
      throw new Error(
        `Theme authority rejected the mutation: ${response.message}`,
      );
    }
    if (response.status === "conflict") {
      if (response.expectedRevision !== expectedRevision) {
        throw new Error("Malformed theme authority conflict request revision.");
      }
      installSnapshot(response.snapshot);
      throw new Error(
        `Custom themes changed from revision ${expectedRevision} to ${response.currentRevision}; the latest authority snapshot was loaded. Retry the operation.`,
      );
    }
    if (response.revision !== expectedAcceptedRevision) {
      throw new Error("Malformed theme authority accepted mutation revision.");
    }
    validateAccepted?.(response);
    const snapshot = installSnapshot(response.snapshot);
    const accepted = { ...response, snapshot };
    reportAcceptedDiagnostics(accepted);
    return {
      status: accepted.status,
      requestId: accepted.requestId,
      revision: accepted.revision,
      originalOutcome: accepted.originalOutcome,
      snapshot: accepted.snapshot,
      repairs: accepted.repairs,
    };
  }
}

/** Saves one custom theme through one durable, replayable CAS mutation. */
export async function saveCustomTheme(
  theme: Theme,
): Promise<ThemeAuthorityMutationResult> {
  const source = theme as unknown;
  if (!isJsonValue(source)) {
    throw new Error(
      "Custom theme is not a JSON value or is not portable JSON.",
    );
  }
  const clonedRecord = structuredClone(source);
  if (!isJsonValue(clonedRecord)) {
    throw new Error(
      "Custom theme became non-portable JSON while preparing the mutation.",
    );
  }
  const record = normalizeJsonValue(clonedRecord);
  const decodedTheme = decodeTheme(record, "upsert record");
  assertCustomThemeIdNotReserved(decodedTheme.id);
  const snapshot = await requireThemeAuthoritySnapshot();
  return mutateAuthority(snapshot.revision, {
    kind: "upsert",
    record,
  });
}

/**
 * Deletes one uniquely usable custom theme and receipts both raw restoration
 * bytes and authority-proven selection state without consulting UI state.
 */
export async function deleteCustomTheme(
  id: string,
): Promise<CustomThemeDeletionReceipt | null> {
  const operation = { kind: "delete", themeId: id } as const;
  assertPortableOperation(operation);
  assertCustomThemeIdNotReserved(id);
  const before = await requireThemeAuthoritySnapshot();
  const deleted = before.usableRecords.find((theme) => theme.id === id);
  const deletedRecord = before.records.find(
    (record) => isObject(record) && record.id === id,
  );
  const rawMatch = before.records.some(
    (record) => isObject(record) && record.id === id,
  );
  if (!deleted && rawMatch) {
    throw new Error(
      `Theme id "${id}" is quarantined. Repair its conflicts before deleting it.`,
    );
  }
  const result = await mutateAuthority(
    before.revision,
    operation,
    (accepted) => {
      if (!deleted) {
        if (accepted.originalOutcome !== "unchanged") {
          throw new Error("Theme authority deleted an unknown custom theme.");
        }
        if (accepted.repairs.length !== 0) {
          throw new Error(
            "Theme authority returned inconsistent deletion repairs.",
          );
        }
        if (
          accepted.snapshot.revision === accepted.revision &&
          (accepted.snapshot.records.some(
            (record) => isObject(record) && record.id === id,
          ) ||
            accepted.snapshot.usableRecords.some((theme) => theme.id === id) ||
            !hasSameCanonicalRecords(
              accepted.snapshot.records,
              before.records,
            ) ||
            accepted.snapshot.selectedThemeId !== before.selectedThemeId)
        ) {
          throw new Error(
            "Theme authority returned inconsistent exact deletion snapshot.",
          );
        }
        return;
      }
      if (
        accepted.originalOutcome !== "committed" ||
        deletedRecord === undefined
      ) {
        throw new Error("Theme authority returned an inconsistent deletion.");
      }
      if (accepted.repairs.length !== 0) {
        throw new Error(
          "Theme authority returned inconsistent deletion repairs.",
        );
      }
      if (accepted.snapshot.revision !== accepted.revision) return;
      const expectedRecords = before.records.filter(
        (record) => !(isObject(record) && record.id === id),
      );
      if (
        accepted.snapshot.records.some(
          (record) => isObject(record) && record.id === id,
        ) ||
        accepted.snapshot.usableRecords.some((theme) => theme.id === id) ||
        !hasSameCanonicalRecords(accepted.snapshot.records, expectedRecords) ||
        accepted.snapshot.selectedThemeId !==
          (before.selectedThemeId === id
            ? getDefaultTheme().id
            : before.selectedThemeId)
      ) {
        throw new Error(
          "Theme authority returned inconsistent exact deletion snapshot.",
        );
      }
    },
  );
  if (!deleted) {
    if (result.originalOutcome !== "unchanged") {
      throw new Error("Theme authority deleted an unknown custom theme.");
    }
    return null;
  }
  if (result.originalOutcome !== "committed" || deletedRecord === undefined) {
    throw new Error("Theme authority returned an inconsistent deletion.");
  }
  const selectedThemeIdBeforeDeletion = before.selectedThemeId;
  const selectedThemeIdObservedInResultSnapshot =
    result.snapshot.selectedThemeId;
  return {
    id,
    theme: cloneTheme(deleted),
    record: structuredClone(deletedRecord),
    revision: result.revision,
    selectedThemeIdBeforeDeletion,
    selectedThemeIdObservedInResultSnapshot,
    resultSnapshotRevision: result.snapshot.revision,
  };
}

/** Restores only at the exact revision produced by the matching deletion. */
export async function restoreCustomThemeDeletion(
  receipt: CustomThemeDeletionReceipt,
): Promise<void> {
  const receiptValue = receipt as unknown;
  const receiptKeys = [
    "id",
    "theme",
    "record",
    "revision",
    "selectedThemeIdBeforeDeletion",
    "selectedThemeIdObservedInResultSnapshot",
    "resultSnapshotRevision",
  ];
  if (!isObject(receiptValue) || !hasExactKeys(receiptValue, receiptKeys)) {
    throw new Error("Custom theme deletion receipt identity is invalid.");
  }
  const descriptors = Object.getOwnPropertyDescriptors(receiptValue);
  if (
    receiptKeys.some((key) => {
      const descriptor = descriptors[key];
      return !descriptor?.enumerable || !hasOwn(descriptor, "value");
    })
  ) {
    throw new Error("Custom theme deletion receipt identity is invalid.");
  }
  const id = descriptors.id.value as unknown;
  const theme = descriptors.theme.value as unknown;
  const record = descriptors.record.value as unknown;
  const revision = descriptors.revision.value as unknown;
  const selectedThemeIdBeforeDeletion = descriptors
    .selectedThemeIdBeforeDeletion.value as unknown;
  const selectedThemeIdObservedInResultSnapshot = descriptors
    .selectedThemeIdObservedInResultSnapshot.value as unknown;
  const resultSnapshotRevision = descriptors.resultSnapshotRevision
    .value as unknown;
  if (
    !isSafeThemeId(id) ||
    !isSafeInteger(revision, 1) ||
    !isSafeThemeId(selectedThemeIdBeforeDeletion) ||
    !isSafeThemeId(selectedThemeIdObservedInResultSnapshot) ||
    !isSafeInteger(resultSnapshotRevision, revision) ||
    (resultSnapshotRevision === revision &&
      selectedThemeIdObservedInResultSnapshot !==
        (selectedThemeIdBeforeDeletion === id
          ? getDefaultTheme().id
          : selectedThemeIdBeforeDeletion))
  ) {
    throw new Error("Custom theme deletion receipt identity is invalid.");
  }
  let decodedRecord: Theme;
  if (!isJsonValue(record) || !isObject(record) || record.id !== id) {
    throw new Error("Custom theme deletion receipt record is invalid.");
  }
  try {
    decodedRecord = decodeTheme(record, "deletion receipt record");
  } catch {
    throw new Error("Custom theme deletion receipt record is invalid.");
  }
  let decodedTheme: Theme;
  try {
    decodedTheme = decodeTheme(theme, "deletion receipt theme");
  } catch {
    throw new Error("Custom theme deletion receipt theme is invalid.");
  }
  if (
    decodedRecord.id !== id ||
    decodedTheme.id !== id ||
    canonicalJson(
      normalizeUnknownJson(
        decodedTheme,
        "Custom theme deletion receipt theme is invalid.",
      ),
    ) !==
      canonicalJson(
        normalizeUnknownJson(
          decodedRecord,
          "Custom theme deletion receipt record is invalid.",
        ),
      )
  ) {
    throw new Error("Custom theme deletion receipt theme is invalid.");
  }
  const normalizedRecord = normalizeJsonValue(record);
  const normalizedThemeJson = normalizeUnknownJson(
    decodedRecord,
    "Custom theme deletion receipt record is invalid.",
  );
  if (resultSnapshotRevision !== revision) {
    throw new Error(
      "Custom theme deletion receipt no longer matches the restore authority.",
    );
  }
  const before = await requireThemeAuthoritySnapshot();
  if (
    before.revision !== revision ||
    before.records.some(
      (candidate) => isObject(candidate) && candidate.id === id,
    ) ||
    before.usableRecords.some((candidate) => candidate.id === id) ||
    before.selectedThemeId !== selectedThemeIdObservedInResultSnapshot
  ) {
    throw new Error(
      "Custom theme deletion receipt no longer matches the restore authority.",
    );
  }
  const expectedRecords = [...before.records, normalizedRecord];
  await mutateAuthority(
    revision,
    {
      kind: "upsert",
      record: normalizedRecord,
    },
    (accepted) => {
      if (accepted.originalOutcome !== "committed") {
        throw new Error(
          "Theme authority returned an inconsistent restoration outcome.",
        );
      }
      if (accepted.repairs.length !== 0) {
        throw new Error(
          "Theme authority returned inconsistent restoration repairs.",
        );
      }
      if (accepted.snapshot.revision !== accepted.revision) return;
      const rawMatches = accepted.snapshot.records.filter(
        (candidate) => isObject(candidate) && candidate.id === id,
      );
      const usableMatches = accepted.snapshot.usableRecords.filter(
        (candidate) => candidate.id === id,
      );
      if (
        rawMatches.length !== 1 ||
        canonicalJson(rawMatches[0]) !== canonicalJson(normalizedRecord) ||
        usableMatches.length !== 1 ||
        !hasSameCanonicalRecords(accepted.snapshot.records, expectedRecords) ||
        accepted.snapshot.selectedThemeId !== before.selectedThemeId ||
        canonicalJson(
          normalizeUnknownJson(
            usableMatches[0],
            "Malformed restoration usable theme.",
          ),
        ) !== canonicalJson(normalizedThemeJson)
      ) {
        throw new Error(
          "Theme authority returned an inconsistent exact restoration snapshot.",
        );
      }
    },
  );
}

/** Repairs backend-classified identity conflicts without replacing inventory. */
export async function repairCustomThemeIdentityConflicts(): Promise<CustomThemeRepairResult> {
  const operation = { kind: "repairIds" } as const;
  assertPortableOperation(operation);
  const snapshot = await requireThemeAuthoritySnapshot();
  const result = await mutateAuthority(snapshot.revision, operation);
  return { repairs: result.repairs };
}

/** Selects a backend-authorized theme through the same replayable CAS client. */
export async function selectAuthoritativeTheme(
  id: string,
): Promise<ThemeAuthorityMutationResult> {
  const operation = { kind: "select", themeId: id } as const;
  assertPortableOperation(operation);
  const snapshot = await requireThemeAuthoritySnapshot();
  return mutateAuthority(snapshot.revision, operation);
}

/** Subscribes only to the versioned backend authority event. */
export async function onCustomThemesChange(
  callback: () => void,
): Promise<UnlistenFn> {
  return listen<unknown>(CHANGED_EVENT, (event) => {
    try {
      decodeChangedEvent(event.payload);
      callback();
    } catch (error) {
      console.error("[hylla] ignored malformed theme authority event:", error);
    }
  });
}
