import { vi } from "vitest";
import {
  type DeleteAnswer,
  DeviceDrafts,
  type Generation,
  type Purged,
  type RecoveryLoaded,
  type RecoveryStore,
  type StoreRecord,
  type Unreadable,
  type WriteAnswer,
} from "./deviceDrafts";
import {
  deviceDrafts,
  type FieldPlace,
  fieldPlace,
  installDeviceDrafts,
  placeOf,
  readPart,
  writeParts,
} from "./fieldDraft";

/**
 * The recovery store as a test sees it: every write answered at once, its
 * records readable here, under the real store's order rules
 * (`crates/hylla-recovery`, `Store::load` and `Store::write`): each load hands
 * out an epoch higher than every one before it and every kept record's, and a
 * write older than the record kept for its box is refused as stale. What is
 * on disk, and its protection, are proven against the real store there and
 * on the real app.
 */
export class MemoryRecoveryStore implements RecoveryStore {
  readonly records = new Map<string, StoreRecord>();
  /** The highest epoch handed out, as the real store keeps in its `epoch` file. */
  epoch = 0;
  /** When set, every write and delete fails with it, as a full disk does. */
  failWith: Error | null = null;
  /** Files that cannot be read: each load lists them, and a purge removes them. */
  readonly unreadable: Unreadable[] = [];
  /** Each delete and purge in the order it came, by key or as `purge`. */
  readonly calls: string[] = [];
  /** A write to a box this picks waits until `answerHeld` answers it. */
  holdIf: ((key: string) => boolean) | null = null;
  private readonly heldWrites: ((fail: Error | null) => void)[] = [];

  /** Answers every held write: as the store does, or failed with `fail`. */
  answerHeld(fail: Error | null = null): void {
    for (const answer of this.heldWrites.splice(0)) answer(fail);
  }

  /** How many writes wait for `answerHeld`. */
  get heldCount(): number {
    return this.heldWrites.length;
  }

  async recoveryLoad(): Promise<RecoveryLoaded> {
    const records = [...this.records.values()].sort((a, b) =>
      a.key < b.key ? -1 : a.key > b.key ? 1 : 0,
    );
    this.epoch =
      Math.max(this.epoch, ...records.map((r) => r.generation.epoch)) + 1;
    return {
      epoch: this.epoch,
      records: structuredClone(records),
      unreadable: structuredClone(this.unreadable),
    };
  }

  async recoveryRemoveUnreadable(): Promise<Purged> {
    this.calls.push("purge");
    const removed = this.unreadable.length;
    this.unreadable.length = 0;
    return { removed, left: [] };
  }

  async recoveryWrite(record: StoreRecord): Promise<WriteAnswer> {
    if (this.holdIf?.(record.key)) {
      const fail = await new Promise<Error | null>((r) =>
        this.heldWrites.push(r),
      );
      if (fail !== null) throw fail;
    }
    if (this.failWith) throw this.failWith;
    const kept = this.records.get(record.key);
    if (kept !== undefined && newer(kept.generation, record.generation)) {
      return { kind: "stale", kept: kept.generation };
    }
    this.records.set(record.key, structuredClone(record));
    return { kind: "written" };
  }

  async recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer> {
    this.calls.push(key);
    if (this.failWith) throw this.failWith;
    const kept = this.records.get(key);
    if (kept === undefined) return { kind: "absent" };
    if (
      kept.generation.epoch !== sent.epoch ||
      kept.generation.seq !== sent.seq
    ) {
      return { kind: "newer", kept: kept.generation };
    }
    this.records.delete(key);
    return { kind: "removed" };
  }

  /** What is kept for the box `key`, as the store holds it. */
  body(key: string): Record<string, unknown> | undefined {
    return this.records.get(key)?.body;
  }
}

/** Whether `a` is a later write than `b`: by epoch, then by sequence. */
function newer(a: Generation, b: Generation): boolean {
  return a.epoch > b.epoch || (a.epoch === b.epoch && a.seq > b.seq);
}

const FIELD = "hylla:field-draft:";
const PLACE = "hylla:board-draft:";

/**
 * The page's kept fields read and written under the names they had in the
 * web view's storage (`hylla:field-draft:<key>`, `hylla:board-draft:<key>`),
 * over the installed recovery store: a test that names a field the old way
 * reads and seeds the same record the page does. Any other name is kept
 * apart, as the web view's own storage keeps it.
 */
class DraftStorageView implements Storage {
  private readonly other = new Map<string, string>();
  private readonly named = new Set<string>();

  constructor(readonly recovery: MemoryRecoveryStore) {}

  private place(name: string): FieldPlace | null {
    if (name.startsWith(FIELD)) return fieldPlace(name.slice(FIELD.length));
    if (name.startsWith(PLACE)) return placeOf(name.slice(PLACE.length));
    return null;
  }

  get length(): number {
    return this.keys().length;
  }

  private keys(): string[] {
    const kept = [...this.named].filter((n) => this.getItem(n) !== null);
    return [...kept, ...this.other.keys()];
  }

  key(i: number): string | null {
    return this.keys()[i] ?? null;
  }

  getItem(name: string): string | null {
    const place = this.place(name);
    if (place === null) return this.other.get(name) ?? null;
    const text = readPart(place);
    return text === "" ? null : text;
  }

  setItem(name: string, value: string): void {
    const place = this.place(name);
    if (place === null) {
      this.other.set(name, String(value));
      return;
    }
    this.named.add(name);
    writeParts(place.box, [[place.part, String(value)]]);
  }

  removeItem(name: string): void {
    const place = this.place(name);
    if (place === null) this.other.delete(name);
    else writeParts(place.box, [[place.part, ""]]);
  }

  clear(): void {
    for (const name of [...this.named]) this.removeItem(name);
    this.other.clear();
  }

  /** Records a name the page wrote, so `key(i)` lists it as it did before. */
  saw(key: string): void {
    this.named.add(FIELD + key);
  }
}

/**
 * How many typed texts the page keeps now, by part of each box: a box's place
 * with the board is no typed text. Read from the page's own copy, which a
 * change reaches at once; what is on disk is read from `recovery`.
 */
export function keptTypedTexts(): number {
  const boxes = deviceDrafts().under("");
  if (boxes === null) throw new Error("the recovery store cannot be read");
  let n = 0;
  for (const { body } of boxes) {
    n += Object.keys(body).filter((part) => part !== "place").length;
  }
  return n;
}

/**
 * Installs a recovery store that did not open, failing with `why`, as one
 * that cannot be read does: every box is paused, and nothing kept can be
 * listed.
 */
export async function installUnopenedDrafts(why: string): Promise<void> {
  const fail = () => Promise.reject(new Error(why));
  const drafts = new DeviceDrafts({
    recoveryLoad: fail,
    recoveryWrite: fail,
    recoveryDelete: fail,
    recoveryRemoveUnreadable: fail,
  });
  installDeviceDrafts(drafts);
  await drafts.load();
}

/**
 * Installs a loaded recovery store for the page's kept fields; call from
 * `beforeEach`, and `vi.unstubAllGlobals()` after. Returns the old names'
 * view over it (`DraftStorageView`), also stubbed as `localStorage`; its
 * `recovery` is the store itself, whose writes are answered at once.
 */
export function stubDraftStorage(): DraftStorageView {
  const recovery = new MemoryRecoveryStore();
  recovery.epoch = 1;
  installDeviceDrafts(DeviceDrafts.loaded(recovery, 1));
  const view = new DraftStorageView(recovery);
  vi.stubGlobal("localStorage", view);
  return view;
}
