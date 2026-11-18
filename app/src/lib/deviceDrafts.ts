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

/** A file of the store that is not a record it can read, and why. */
export interface Unreadable {
  file: string;
  /** The box it names, when that much could be read. */
  key: string | null;
  why: string;
}

export interface RecoveryLoaded {
  epoch: number;
  records: StoreRecord[];
  unreadable: Unreadable[];
}

/** What removing every unreadable record did (`Store::remove_unreadable`). */
export interface Purged {
  removed: number;
  /** Each file still in the store that is not a readable record, with why. */
  left: Unreadable[];
}

/** The store as the page reaches it: a Tauri command, or the devserver's route. */
export interface RecoveryStore {
  recoveryLoad(): Promise<RecoveryLoaded>;
  recoveryWrite(record: StoreRecord): Promise<WriteAnswer>;
  recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer>;
  /**
   * Removes every record that cannot be read. Only the phone has this
   * command, and only the phone signs out.
   */
  recoveryRemoveUnreadable(): Promise<Purged>;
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
  /**
   * The generation the store last said it holds for this box, from this
   * page's load or its own answered writes. A delete names it: the store
   * removes a record only if it still holds the generation named, so naming
   * the delete's own newer generation would leave cleared words on disk.
   */
  onDisk: Generation | null;
  inFlight: Promise<void> | null;
  /** A newer body waits for the write on its way to answer. */
  queued: boolean;
  /** The older copy this box was moved from, carried on every write of it. */
  movedFrom: string | null;
}

/**
 * A box an older build kept in the web view's own storage, to be moved into
 * the store once. `forget` removes that older copy; it is called only once the
 * store has said the box is on disk.
 */
export interface OlderBox {
  key: string;
  body: BoxBody;
  /** Names the older copy, so a later launch can tell it was moved. */
  movedFrom: string;
  forget(): void;
}

/** A box whose older copy stays where it was, and why. */
export interface MoveProblem {
  key: string;
  why: string;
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
  /** Between a forget and `reopen`: a change to any box keeps nothing. */
  private closed = false;
  /** A forget asked before the load answered, run as it answers. */
  private forgetOnLoad: Map<string, Generation> | null = null;
  private settleMoves!: (problems: MoveProblem[]) => void;
  private readonly movesDone = new Promise<MoveProblem[]>((resolve) => {
    this.settleMoves = resolve;
  });

  /** The first load's second try, waiting for its time. */
  private waiting: {
    timer: ReturnType<typeof setTimeout>;
    go: (now: boolean) => void;
  } | null = null;

  /**
   * @param older the boxes an older build kept in the web view's storage;
   *   read once, after the store's load and before any box opens, so no box
   *   writes ahead of its older copy.
   * @param againAfterMs when the first load fails, it is tried once more this
   *   long after, and the store is still opening until that try answers; a
   *   phone's store is often not open yet when the page first asks. `null`
   *   tries once.
   */
  constructor(
    private readonly store: RecoveryStore,
    private readonly older: () => Promise<OlderBox[]> = async () => [],
    private readonly againAfterMs: number | null = null,
  ) {}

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
    for (const r of records) drafts.boxes.set(r.key, keptBox(r));
    drafts.settleMoves([]);
    return drafts;
  }

  /**
   * Once every older box has been moved, or left where it was: the boxes left
   * there, each with why. Each one's words are still on this device, in the
   * web view's storage, and the caller says so.
   */
  moved(): Promise<MoveProblem[]> {
    return this.movesDone;
  }

  /** Loads every kept box once; every box is told when it ends. */
  load(): Promise<void> {
    this.loading ??= this.loadOnce(this.againAfterMs);
    return this.loading;
  }

  /**
   * Ends the wait for the first load's second try: it runs at once (`now`),
   * or not at all, and the load ends failed with the first try's answer.
   */
  private endWait(now: boolean): void {
    const w = this.waiting;
    if (w === null) return;
    this.waiting = null;
    clearTimeout(w.timer);
    w.go(now);
  }

  /** The page lets go of this store: a second try still waiting never runs. */
  stopTrying(): void {
    this.endWait(false);
  }

  /** Where the first load stands: still opening, opened, or failed. */
  loadStatus(): "loading" | "loaded" | "failed" {
    return typeof this.loadState === "object" ? "failed" : this.loadState;
  }

  /** Why the last load failed, or `null` when it has not failed. */
  loadFailure(): string | null {
    return typeof this.loadState === "object" ? this.loadState.failed : null;
  }

  /** After a failed load: tries again, as the "Try again" it shows asks. */
  retry(): Promise<void> {
    if (typeof this.loadState !== "object") return this.load();
    this.loadState = "loading";
    this.notifyAll();
    // Asked for by the person, so it is tried once, and its answer said.
    this.loading = this.loadOnce(null);
    return this.loading;
  }

  /** Reads the store, and once more `againAfterMs` after a failed read. */
  private async readStore(
    againAfterMs: number | null,
  ): Promise<RecoveryLoaded> {
    try {
      return await this.store.recoveryLoad();
    } catch (e) {
      if (againAfterMs === null) throw e;
      const again = await new Promise<boolean>((go) => {
        this.waiting = {
          timer: setTimeout(() => this.endWait(true), againAfterMs),
          go,
        };
      });
      if (!again) throw e;
      return this.store.recoveryLoad();
    }
  }

  private async loadOnce(againAfterMs: number | null): Promise<void> {
    const problems: MoveProblem[] = [];
    let moves: Move[] = [];
    try {
      const loaded = await this.readStore(againAfterMs);
      let older: OlderBox[] = [];
      try {
        older = await this.older();
      } catch (e) {
        problems.push({
          key: "(older drafts)",
          why: `the drafts an older version kept could not be read, so they stay where they were: ${message(e)}`,
        });
      }
      this.epoch = loaded.epoch;
      for (const r of loaded.records) this.boxes.set(r.key, keptBox(r));
      this.unnamedUnreadable = loaded.unreadable.some((u) => u.key === null);
      for (const u of loaded.unreadable) {
        // A file whose box cannot be named is said by the page's notice, by file.
        if (u.key === null) continue;
        this.boxes.set(u.key, {
          body: undefined,
          state: { kind: "unreadable", why: u.why },
          generation: null,
          onDisk: null,
          inFlight: null,
          queued: false,
          movedFrom: null,
        });
      }
      moves = this.placeOlder(older, problems);
      this.loadState = "loaded";
      // Before any box is told the load answered, so none writes first.
      if (this.forgetOnLoad !== null) this.removeEvery(this.forgetOnLoad);
    } catch (e) {
      this.loadState = { failed: message(e) };
    }
    this.notifyAll();
    // A failed load moved nothing; the load that works is the one that moves.
    if (this.loadState === "loaded") void this.finishMoves(moves, problems);
  }

  /**
   * Puts each older box into the mirror and starts its one write, or forgets
   * an older copy an earlier launch already moved. A box the store already
   * holds other words for keeps them, and its older copy stays where it was.
   */
  private placeOlder(older: OlderBox[], problems: MoveProblem[]): Move[] {
    const moves: Move[] = [];
    for (const old of older) {
      const kept = this.boxes.get(old.key);
      if (kept?.movedFrom === old.movedFrom && kept.state.kind === "kept") {
        // Moved on an earlier launch that ended before it removed the copy.
        forgetOlder(old, problems);
        continue;
      }
      if (kept !== undefined) {
        problems.push({
          key: old.key,
          why:
            kept.state.kind === "unreadable"
              ? `its record here cannot be read, so the older copy was not moved over it: ${kept.state.why}`
              : "newer words are already kept for it, so the older copy was not moved over them",
        });
        continue;
      }
      const box: Box = {
        body: old.body,
        state: { kind: "saving" },
        generation: this.next(),
        onDisk: null,
        inFlight: null,
        queued: false,
        movedFrom: old.movedFrom,
      };
      this.boxes.set(old.key, box);
      box.inFlight = this.send(old.key, box);
      moves.push({ old, box, generation: box.generation as Generation });
    }
    return moves;
  }

  /** Forgets each older copy the store has answered for; says every other. */
  private async finishMoves(
    moves: Move[],
    problems: MoveProblem[],
  ): Promise<void> {
    // Every moved box writes at once, so they are waited for together; a box
    // typed into meanwhile is waited for again, so each is judged at rest.
    for (;;) {
      const waiting = moves
        .map(({ box }) => box.inFlight)
        .filter((p): p is Promise<void> => p !== null);
      if (waiting.length === 0) break;
      await Promise.all(waiting);
    }
    for (const { old, box, generation } of moves) {
      const state = box.state;
      // Typed into since, its newer words were written over the moved ones;
      // emptied since, the person sent or cleared them. Either way the store
      // answered for this box after the move, so the older copy is done with.
      const answered =
        state.kind === "empty" ||
        (state.kind === "kept" &&
          state.generation.epoch === generation.epoch &&
          state.generation.seq >= generation.seq);
      if (answered) forgetOlder(old, problems);
      else {
        problems.push({
          key: old.key,
          why: `it was not saved here, so its older copy stays: ${
            state.kind === "not-kept" || state.kind === "unreadable"
              ? state.why
              : state.kind
          }`,
        });
      }
    }
    this.settleMoves(problems);
  }

  /** The next generation of this page. */
  private next(): Generation {
    if (this.epoch === null)
      throw new Error("the recovery store gave no epoch");
    this.seq += 1;
    return { epoch: this.epoch, seq: this.seq };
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
    // Forgotten with the pairing: a screen still closing, or a save armed
    // before the forget, must not write its words back.
    if (this.closed) return;
    const why = pausedWhy(this.state(key));
    if (why !== null) throw new Error(why);
    this.change(key, change);
  }

  /** One change to the whole box, sent on to the store in turn. */
  private change(
    key: string,
    change: (was: BoxBody | undefined) => BoxBody | undefined,
  ): Generation {
    const generation = this.next();
    const box: Box = this.boxes.get(key) ?? {
      body: undefined,
      state: { kind: "empty" },
      generation: null,
      onDisk: null,
      inFlight: null,
      queued: false,
      movedFrom: null,
    };
    box.body = change(box.body);
    box.generation = generation;
    box.state = { kind: "saving" };
    this.boxes.set(key, box);
    if (box.inFlight) box.queued = true;
    else box.inFlight = this.send(key, box);
    this.notify(key);
    return generation;
  }

  /**
   * Removes every box from this device, and keeps no change to any box until
   * `reopen`. A write on its way lands first and is removed after it, in the
   * box's own turn. A store still opening is forgotten as it opens.
   *
   * @returns each box whose words are still on this device, with why
   */
  async forgetAll(): Promise<MoveProblem[]> {
    this.closed = true;
    const removing = new Map<string, Generation>();
    if (this.loadState === "loaded") this.removeEvery(removing);
    else this.forgetOnLoad = removing;
    // A second try waiting for its time runs now: only an open store can
    // delete what it keeps.
    this.endWait(true);
    await this.load();
    if (typeof this.loadState === "object") {
      // The store judges each file itself, so it removes the unreadable ones
      // without this page's load; the readable ones stay, so this is said.
      const purged = await this.purgeUnreadable();
      return [
        {
          key: "(recovery store)",
          why: `your saved drafts could not be opened: ${this.loadState.failed}`,
        },
        ...(purged.ok ? purged.left : [purged.problem]),
      ];
    }
    for (;;) {
      const waiting = [...removing.keys()]
        .map((key) => this.boxes.get(key)?.inFlight ?? null)
        .filter((p): p is Promise<void> => p !== null);
      if (waiting.length === 0) break;
      await Promise.all(waiting);
    }
    const left: MoveProblem[] = await this.sweepReadable();
    // Last, as the store's command asks: it also takes a record that stopped
    // being readable while the deletes ran.
    const purged = await this.purgeUnreadable();
    left.push(...(purged.ok ? purged.left : [purged.problem]));
    for (const [key, box] of this.boxes) {
      // Its record is the purge's: removed, or said by it above.
      if (box.state.kind === "unreadable") continue;
      const gone = removing.get(key);
      // Never asked to go: typed into under a new pairing.
      if (gone === undefined) continue;
      // Typed into again under a new pairing: those words are that pairing's.
      if (!sameGeneration(box.generation, gone)) continue;
      if (box.state.kind === "empty") continue;
      left.push({
        key,
        why:
          box.state.kind === "not-kept"
            ? box.state.why
            : `it is ${box.state.kind}`,
      });
    }
    return left;
  }

  /**
   * Reads the store again and deletes each record this page holds no words
   * for: one it could not read at the load (the phone was locked, say) but
   * can now, which the purge keeps because it is readable. A record of a box
   * that holds words is that box's, and said by it.
   */
  private async sweepReadable(): Promise<MoveProblem[]> {
    let loaded: RecoveryLoaded;
    try {
      loaded = await this.store.recoveryLoad();
    } catch (e) {
      return [
        {
          key: "(recovery store)",
          why: `your saved drafts could not be read again to check they are gone: ${message(e)}`,
        },
      ];
    }
    const problems: MoveProblem[] = [];
    for (const r of loaded.records) {
      const kind = this.boxes.get(r.key)?.state.kind;
      if (kind !== undefined && kind !== "empty" && kind !== "unreadable") {
        continue;
      }
      try {
        const answer = await this.store.recoveryDelete(r.key, r.generation);
        if (answer.kind === "removed" || answer.kind === "absent") continue;
        problems.push({
          key: r.key,
          why:
            answer.kind === "unreadable"
              ? answer.why
              : "text typed while it was being deleted was kept",
        });
      } catch (e) {
        problems.push({ key: r.key, why: message(e) });
      }
    }
    return problems;
  }

  /**
   * Asks the store to remove every record it cannot read. A box whose record
   * is gone is empty again, so the next pairing can type into it; one the
   * store left stays paused over it.
   */
  private async purgeUnreadable(): Promise<
    { ok: true; left: MoveProblem[] } | { ok: false; problem: MoveProblem }
  > {
    let purged: Purged;
    try {
      purged = await this.store.recoveryRemoveUnreadable();
    } catch (e) {
      return {
        ok: false,
        problem: {
          key: "(unreadable recovery files)",
          why: `the saved drafts that could not be read were not deleted: ${message(e)}`,
        },
      };
    }
    // A file left with no box named may be any box's, so every box stays.
    const named = new Set(purged.left.map((u) => u.key));
    if (!named.has(null)) {
      for (const [key, box] of this.boxes) {
        if (box.state.kind !== "unreadable" || named.has(key)) continue;
        box.body = undefined;
        box.state = { kind: "empty" };
        box.generation = null;
        box.onDisk = null;
        this.notify(key);
      }
    }
    this.unnamedUnreadable = named.has(null);
    return {
      ok: true,
      left: purged.left.map((u) => ({ key: u.key ?? u.file, why: u.why })),
    };
  }

  /** Keeps changes again, as a new pairing starts. */
  reopen(): void {
    this.closed = false;
  }

  /** Starts the removal of every box with words, naming each removal. */
  private removeEvery(removing: Map<string, Generation>): void {
    this.forgetOnLoad = null;
    for (const [key, box] of this.boxes) {
      // Its record cannot be read, so the store cannot be asked to remove it.
      if (box.state.kind === "unreadable") continue;
      if (box.body === undefined && box.onDisk === null && !box.inFlight) {
        continue;
      }
      removing.set(
        key,
        this.change(key, () => undefined),
      );
    }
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
          const answer = await this.store.recoveryDelete(
            key,
            box.onDisk ?? generation,
          );
          // A record held for another window stays named as it was, so a
          // later clear from here never removes words this page never showed.
          if (answer.kind === "removed" || answer.kind === "absent") {
            box.onDisk = null;
          }
          if (!box.queued) box.state = removed(answer);
        } else {
          const answer = await this.store.recoveryWrite({
            key,
            generation,
            ...(box.movedFrom === null ? {} : { moved_from: box.movedFrom }),
            body,
          });
          if (answer.kind === "written") box.onDisk = generation;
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

/** An older box on its way into the store, and the generation that moves it. */
interface Move {
  old: OlderBox;
  box: Box;
  generation: Generation;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function sameGeneration(a: Generation | null, b: Generation): boolean {
  return a !== null && a.epoch === b.epoch && a.seq === b.seq;
}

function keptBox(r: StoreRecord): Box {
  return {
    body: r.body,
    state: { kind: "kept", generation: r.generation },
    generation: r.generation,
    onDisk: r.generation,
    inFlight: null,
    queued: false,
    movedFrom: r.moved_from ?? null,
  };
}

/** Removes an older copy the store holds; a removal that fails is said. */
function forgetOlder(old: OlderBox, problems: MoveProblem[]): void {
  try {
    old.forget();
  } catch (e) {
    problems.push({
      key: old.key,
      why: `it is saved here, but its older copy could not be removed: ${message(e)}`,
    });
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
