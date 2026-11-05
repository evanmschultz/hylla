import { vi } from "vitest";
import {
  type DeleteAnswer,
  DeviceDrafts,
  type Generation,
  type RecoveryLoaded,
  type RecoveryStore,
  type StoreRecord,
  type WriteAnswer,
} from "./deviceDrafts";
import {
  type FieldPlace,
  fieldPlace,
  installDeviceDrafts,
  placeOf,
  readPart,
  writeParts,
} from "./fieldDraft";

/**
 * The recovery store as a test sees it: every write answered at once, its
 * records readable here. The store's own rules (order, protection, what is on
 * disk) are proven against the real store in `crates/hylla-recovery` and on
 * the real app; a page test needs only an answer.
 */
export class MemoryRecoveryStore implements RecoveryStore {
  readonly records = new Map<string, StoreRecord>();
  /** When set, every write and delete fails with it, as a full disk does. */
  failWith: Error | null = null;

  async recoveryLoad(): Promise<RecoveryLoaded> {
    return { epoch: 1, records: [...this.records.values()], unreadable: [] };
  }

  async recoveryWrite(record: StoreRecord): Promise<WriteAnswer> {
    if (this.failWith) throw this.failWith;
    this.records.set(record.key, structuredClone(record));
    return { kind: "written" };
  }

  async recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer> {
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
 * Installs a loaded recovery store for the page's kept fields; call from
 * `beforeEach`, and `vi.unstubAllGlobals()` after. Returns the old names'
 * view over it (`DraftStorageView`), also stubbed as `localStorage`; its
 * `recovery` is the store itself, whose writes are answered at once.
 */
export function stubDraftStorage(): DraftStorageView {
  const recovery = new MemoryRecoveryStore();
  installDeviceDrafts(DeviceDrafts.loaded(recovery, 1));
  const view = new DraftStorageView(recovery);
  vi.stubGlobal("localStorage", view);
  return view;
}
