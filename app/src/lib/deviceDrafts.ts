/**
 * This device's own copy of every unsent box, kept in Hylla's recovery store
 * (`hylla-recovery`, DL-689 item 2) rather than the web view's storage, which
 * was seen losing the newest writes before an at-once quit.
 *
 * The page keeps a mirror of every box, so reading stays synchronous. A change
 * is one `update` of the whole box: its words, recipients, links and place
 * together, so no box is ever on disk at two generations. Each update queues
 * the whole box; at most one write per box is on its way, and only the newest
 * waits behind it. A box counts as kept only once the store has answered that
 * its words are on disk.
 */

/** Which write of which page a record holds; the epoch is the store's to give. */
export interface Generation {
  epoch: number;
  seq: number;
}

/** What one box holds: the page's own JSON, which the store never reads. */
export type BoxBody = Record<string, unknown>;

export interface StoreRecord {
  key: string;
  generation: Generation;
  moved_from?: string | null;
  body: BoxBody;
}

export type WriteAnswer =
  | { kind: "written" }
  | { kind: "stale"; kept: Generation }
  | { kind: "unreadable"; why: string };

export type DeleteAnswer =
  | { kind: "removed" }
  | { kind: "absent" }
  | { kind: "newer"; kept: Generation }
  | { kind: "unreadable"; why: string };

export interface RecoveryLoaded {
  epoch: number;
  records: StoreRecord[];
  unreadable: { file: string; key: string | null; why: string }[];
}

/** The store as the page reaches it: a Tauri command, or the devserver's route. */
export interface RecoveryStore {
  recoveryLoad(): Promise<RecoveryLoaded>;
  recoveryWrite(record: StoreRecord): Promise<WriteAnswer>;
  recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer>;
}

/** Where a box stands with this device's disk. */
export type BoxState =
  /** The first load has not answered: the box waits, so no typing lands first. */
  | { kind: "loading" }
  /** Nothing is kept for it, and nothing is on its way. */
  | { kind: "empty" }
  | { kind: "kept"; generation: Generation }
  | { kind: "saving" }
  /** The store refused or failed: the words are in this page only. */
  | { kind: "not-kept"; why: string }
  /** Its record cannot be read: the box is paused so the record is not overwritten. */
  | { kind: "unreadable"; why: string };

interface Box {
  body: BoxBody | undefined;
  state: BoxState;
  /** The generation of the body now in the mirror. */
  generation: Generation | null;
  inFlight: Promise<void> | null;
  /** A newer body waits for the write on its way to answer. */
  queued: boolean;
}

type Listener = () => void;

/** Why a box cannot be changed now, or `null` when it can. */
export function pausedWhy(state: BoxState): string | null {
  if (state.kind === "loading") return "your saved drafts are still opening";
  if (state.kind === "unreadable") return state.why;
  return null;
}

export class DeviceDrafts {
  private readonly boxes = new Map<string, Box>();
  private readonly listeners = new Map<string, Set<Listener>>();
  private readonly everyBox = new Set<Listener>();
  private epoch: number | null = null;
  private seq = 0;
  private loadState: "loading" | "loaded" | { failed: string } = "loading";
  private loading: Promise<void> | null = null;
  private unnamedUnreadable = false;

  constructor(private readonly store: RecoveryStore) {}

  /**
   * A store already loaded with `records` under `epoch`, for a page whose
   * load has answered before it is built (tests, and a page handed the
   * load's answer).
   */
  static loaded(
    store: RecoveryStore,
    epoch: number,
    records: StoreRecord[] = [],
  ): DeviceDrafts {
    const drafts = new DeviceDrafts(store);
    drafts.epoch = epoch;
    drafts.loadState = "loaded";
    drafts.loading = Promise.resolve();
    for (const r of records) {
      drafts.boxes.set(r.key, {
        body: r.body,
        state: { kind: "kept", generation: r.generation },
        generation: r.generation,
        inFlight: null,
        queued: false,
      });
    }
    return drafts;
  }

  /** Loads every kept box once; every box is told when it ends. */
  load(): Promise<void> {
    this.loading ??= this.loadOnce();
    return this.loading;
  }

  /** After a failed load: tries again, as the box's "Try again" asks. */
  retry(): Promise<void> {
    if (typeof this.loadState !== "object") return this.load();
    this.loadState = "loading";
    this.notifyAll();
    this.loading = this.loadOnce();
    return this.loading;
  }

  private async loadOnce(): Promise<void> {
    try {
      const loaded = await this.store.recoveryLoad();
      this.epoch = loaded.epoch;
      for (const r of loaded.records) {
        this.boxes.set(r.key, {
          body: r.body,
          state: { kind: "kept", generation: r.generation },
          generation: r.generation,
          inFlight: null,
          queued: false,
        });
      }
      this.unnamedUnreadable = loaded.unreadable.some((u) => u.key === null);
      for (const u of loaded.unreadable) {
        // A file whose box cannot be named is said by the page's notice, by file.
        if (u.key === null) continue;
        this.boxes.set(u.key, {
          body: undefined,
          state: { kind: "unreadable", why: u.why },
          generation: null,
          inFlight: null,
          queued: false,
        });
      }
      this.loadState = "loaded";
    } catch (e) {
      this.loadState = { failed: e instanceof Error ? e.message : String(e) };
    }
    this.notifyAll();
  }

  /** What is kept for `key`; `undefined` while loading, or when nothing is. */
  read(key: string): BoxBody | undefined {
    return this.boxes.get(key)?.body;
  }

  state(key: string): BoxState {
    if (this.loadState === "loading") return { kind: "loading" };
    if (typeof this.loadState === "object") {
      return {
        kind: "unreadable",
        why: `your saved drafts could not be opened: ${this.loadState.failed}`,
      };
    }
    return this.boxes.get(key)?.state ?? { kind: "empty" };
  }

  /**
   * Every box whose key starts with `prefix`, with what it holds; `null`
   * while that cannot be said, so a caller never says nothing is kept.
   */
  under(prefix: string): { key: string; body: BoxBody }[] | null {
    if (this.loadState !== "loaded") return null;
    const out: { key: string; body: BoxBody }[] = [];
    for (const [key, box] of this.boxes) {
      if (!key.startsWith(prefix)) continue;
      if (box.state.kind === "unreadable") return null;
      if (box.body !== undefined) out.push({ key, body: box.body });
    }
    return out;
  }

  /**
   * One change to the whole box. A joined edit (a link picked or removed, a
   * recipient restored, a send's clear) is one call, never two, so no write
   * holds half of it. `undefined` removes the box.
   *
   * @throws when the box is paused (`pausedWhy`): nothing is changed then.
   */
  update(
    key: string,
    change: (was: BoxBody | undefined) => BoxBody | undefined,
  ): void {
    const why = pausedWhy(this.state(key));
    if (why !== null) throw new Error(why);
    if (this.epoch === null)
      throw new Error("the recovery store gave no epoch");
    const box: Box = this.boxes.get(key) ?? {
      body: undefined,
      state: { kind: "empty" },
      generation: null,
      inFlight: null,
      queued: false,
    };
    box.body = change(box.body);
    this.seq += 1;
    box.generation = { epoch: this.epoch, seq: this.seq };
    box.state = { kind: "saving" };
    this.boxes.set(key, box);
    if (box.inFlight) box.queued = true;
    else box.inFlight = this.send(key, box);
    this.notify(key);
  }

  /** The generation of what the box holds now, to name what a send carries. */
  generationOf(key: string): Generation | null {
    return this.boxes.get(key)?.generation ?? null;
  }

  /**
   * The words of generation `sent` were sent: the box is cleared, unless it
   * was typed into since, whose newer words stay.
   *
   * @returns whether the box was cleared
   */
  sent(key: string, sent: Generation): boolean {
    const now = this.boxes.get(key)?.generation;
    if (now === undefined || now === null) return false;
    if (now.epoch !== sent.epoch || now.seq !== sent.seq) return false;
    this.update(key, () => undefined);
    return true;
  }

  /** Writes the box until nothing newer waits, then lets it rest. */
  private async send(key: string, box: Box): Promise<void> {
    for (;;) {
      box.queued = false;
      const generation = box.generation as Generation;
      const body = box.body;
      try {
        if (body === undefined) {
          const answer = await this.store.recoveryDelete(key, generation);
          if (!box.queued) box.state = removed(answer);
        } else {
          const answer = await this.store.recoveryWrite({
            key,
            generation,
            body,
          });
          if (!box.queued) box.state = written(answer, generation);
        }
      } catch (e) {
        if (!box.queued) {
          box.state = {
            kind: "not-kept",
            why: e instanceof Error ? e.message : String(e),
          };
        }
      }
      if (!box.queued) break;
    }
    box.inFlight = null;
    this.notify(key);
  }

  /**
   * Waits for every write on its way, a write queued meanwhile included; then
   * names each box whose words are not on disk.
   */
  async flush(): Promise<string[]> {
    await this.load();
    for (;;) {
      const waiting = [...this.boxes.values()]
        .map((b) => b.inFlight)
        .filter((p): p is Promise<void> => p !== null);
      if (waiting.length === 0) break;
      await Promise.all(waiting);
    }
    return this.unsuccessfulKeys();
  }

  /** A deadline must include writes still pending, not only refused writes. */
  unsuccessfulKeys(): string[] {
    if (this.loadState !== "loaded") return ["(recovery store)"];
    const keys = [...this.boxes.entries()]
      .filter(([, b]) => b.state.kind !== "kept" && b.state.kind !== "empty")
      .map(([key]) => key);
    if (this.unnamedUnreadable) keys.push("(unreadable recovery file)");
    return keys;
  }

  /** Calls `listener` whenever the box under `key` changes, or a load ends. */
  subscribe(key: string, listener: Listener): () => void {
    const set = this.listeners.get(key) ?? new Set();
    set.add(listener);
    this.listeners.set(key, set);
    return () => set.delete(listener);
  }

  /** Calls `listener` whenever any box changes, or a load ends. */
  subscribeAll(listener: Listener): () => void {
    this.everyBox.add(listener);
    return () => this.everyBox.delete(listener);
  }

  private notify(key: string): void {
    for (const l of this.listeners.get(key) ?? []) l();
    for (const l of this.everyBox) l();
  }

  private notifyAll(): void {
    for (const set of this.listeners.values()) for (const l of set) l();
    for (const l of this.everyBox) l();
  }
}

function written(answer: WriteAnswer, sent: Generation): BoxState {
  if (answer.kind === "written") return { kind: "kept", generation: sent };
  if (answer.kind === "stale") {
    return {
      kind: "not-kept",
      why: "a newer copy of this box is kept from another window",
    };
  }
  return { kind: "unreadable", why: answer.why };
}

function removed(answer: DeleteAnswer): BoxState {
  if (answer.kind === "unreadable")
    return { kind: "unreadable", why: answer.why };
  // Words kept since, from another window, stay kept.
  if (answer.kind === "newer") return { kind: "kept", generation: answer.kept };
  return { kind: "empty" };
}
