/**
 * Shared header reader for board views and notices. The server cursor owns
 * reset and delta decisions. Detail is fetched only on demand, conditionally,
 * and stays cached when a view closes so reopening never clears shown text.
 */

import { applyHeaders, type BoardCopy, boardOf } from "@/lib/boardSync";
import type {
  HyllaClient,
  KanbanBoard,
  KanbanCard,
  KanbanFreeCard,
} from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { onLinkStatus } from "@/lib/remote/linkStatus";
import { isLinkFailure } from "@/mobile/ipc/routes";

export interface BoardReadState {
  board: KanbanBoard | null;
  error: string | null;
  /**
   * Board reads that landed: what a caller waiting on "the next read" counts.
   * A poll that found the mark unmoved read no board, so it is not counted.
   */
  reads: number;
  /**
   * Receipts for accepted whole-card reads laid into the shown board, by id.
   * A view records threadReadSequence before hold() and waits for a greater receipt:
   * another view's earlier read cannot make a new open ready. Empty threads
   * count; light lists and stale thread overlays do not.
   */
  threadReads: ReadonlyMap<string, number>;
  /** Monotonic whole-read sequence, including reads not yet laid into the board. */
  threadReadSequence: number;
  /**
   * Reads that failed with the link up. That is the board failing, so a
   * caller waiting on the next read gives up on it. A read that failed on a
   * link that is down is in neither count: the next link decides.
   */
  misses: number;
  /**
   * The board shown is a saved copy not yet matched against the desktop: it
   * may be out of date, and is shown as such.
   */
  stale: boolean;
  /** When the copy shown last matched the desktop (ISO time); null if never. */
  savedAt: string | null;
  /**
   * Why the board cannot be kept on this device, when its store refused:
   * shown, so a saved board that is missing later is never unexplained.
   */
  keepProblem: string | null;
}

const NO_BOARD_READ: BoardReadState = {
  board: null,
  error: null,
  reads: 0,
  threadReads: new Map(),
  threadReadSequence: 0,
  misses: 0,
  stale: false,
  savedAt: null,
  keepProblem: null,
};

/** Where a reader keeps its last matched copy between starts. */
export interface BoardCopyStore {
  load(): Promise<{ copy: BoardCopy; savedAt: string } | null>;
  save(copy: BoardCopy, savedAt: string): Promise<void>;
}

/** The read failed because the phone's link to the desktop did. */
export function failedOnLink(err: unknown): boolean {
  return (
    isLinkFailure(err) ||
    (err instanceof HyllaClientError && isLinkFailure(err.cause))
  );
}

type Outcome = { ok: true } | { ok: false; err: unknown };

type Watcher = {
  onState: (s: BoardReadState) => void;
  /** The cadence the caller asked for; `null` follows the declaration. */
  intervalMs: number | null;
};

type WholeCard = KanbanFreeCard | KanbanCard;

/** Which state of a card a read holds: a board card's version, a run card's last write. */
function stamp(c: WholeCard): string {
  return c.header
    ? `header ${c.header.last_change}`
    : `write ${c.touched_seq ?? c.updated_seq}`;
}

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/**
 * Whether a light card reads differently from the one held before. Its seq
 * moves with every write to it; a decision the desktop holds before the
 * card's own row does changes its column, body and answers with no write, so
 * those are compared too.
 */
function readsDifferently(was: WholeCard, now: WholeCard): boolean {
  if (was.header || now.header)
    return (
      stamp(was) !== stamp(now) ||
      was.column !== now.column ||
      was.header?.open_question_count !== now.header?.open_question_count
    );
  const answers = (c: WholeCard): string =>
    c.questions.map((q) => `${q.id}:${q.answers.length}`).join(",");
  // A run's card carries no body of its own.
  const body = (c: WholeCard): string | null => ("body" in c ? c.body : null);
  return (
    was.touched_seq !== now.touched_seq ||
    was.column !== now.column ||
    body(was) !== body(now) ||
    answers(was) !== answers(now)
  );
}

/** The read every board view needs, which a desktop built before it lacks. */
export const BOARD_SINCE_CMD = "hylla_kanban_board_headers";

/**
 * Why a board read failed, in words that say what to do. A desktop that does
 * not know the changes read is older than this app, or does not allow it:
 * the board cannot load until it does, and saying only "not declared" would
 * send the reader looking in the wrong place.
 */
function readFailure(err: unknown): string {
  const said = message(err);
  // `dispatch` in `src-tauri/src/modules/remote/rpc.rs`: "is not declared"
  // or "is declared ... but is not yet remotable".
  if (!said.includes(`"${BOARD_SINCE_CMD}" is `)) return said;
  return `Your computer does not answer the board read this app uses (${BOARD_SINCE_CMD}). Update Hylla on your computer, or allow it in its Pairing settings. It said: ${said}`;
}

const readHeard = new Set<() => void>();

/**
 * Calls `onRead` each time any board reader lands a read of a board that
 * moved. A draft written on another device moves the board's mark too, so
 * an open draft box learns of it here, on the poll the board already runs,
 * with no poll of its own. Returns the way to stop.
 */
export function onBoardRead(onRead: () => void): () => void {
  readHeard.add(onRead);
  return () => {
    readHeard.delete(onRead);
  };
}

export class BoardReader {
  private readonly client: HyllaClient;
  private readonly store: BoardCopyStore | null;
  private state: BoardReadState = NO_BOARD_READ;
  /** The copy the board is built from; null until the first read or load. */
  private copy: BoardCopy | null = null;
  /** The mark read before the copy held now, so a write after it shows. */
  private readonly detailTokens = new Map<string, string>();
  private embeddingRevision: string | null = null;
  private mark: string | null = null;
  private running: Promise<Outcome> | null = null;
  /** A read was asked for while one ran, which may predate the change. */
  private forceAgain = false;
  private readonly watchers = new Map<symbol, Watcher>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private timerMs: number | null = null;
  /** The desktop's declared cadence, once read; null before or on failure. */
  private declaredMs: number | null = null;
  /** Why the declared cadence could not be read; kept until it can. */
  private declError: string | null = null;
  private loadedSaved = false;
  /** Cards a view holds open, by id, with how many views hold each. */
  private readonly held = new Map<string, number>();
  /** Whole cards, threads and all, for the cards held open. */
  private readonly whole = new Map<string, WholeCard>();
  /** How many whole reads of each held card were asked for. */
  private readonly wholeAsked = new Map<string, number>();
  private readonly wholeReceipts = new Map<string, number>();
  private nextThreadReceipt = 0;
  private readonly wholeFailed = new Set<string>();
  private unlink: (() => void) | null = null;

  constructor(client: HyllaClient, store: BoardCopyStore | null = null) {
    this.client = client;
    this.store = store;
  }

  /** What the reader holds now. */
  get current(): BoardReadState {
    return this.state;
  }

  /**
   * Keeps `onState` told of every change, polling while anyone watches: at
   * `intervalMs` when given, else at the desktop's declared cadence. Returns
   * the way to stop.
   */
  watch(onState: (s: BoardReadState) => void, intervalMs?: number): () => void {
    const key = Symbol("board watcher");
    this.watchers.set(key, { onState, intervalMs: intervalMs ?? null });
    // A read can land after the watcher took its first state and before it
    // watched; told nothing, it would show that older board until the next
    // write moved the mark.
    onState(this.state);
    this.retime();
    void this.tick(false);
    return () => {
      this.watchers.delete(key);
      this.retime();
    };
  }

  /**
   * Reads what changed now, for a caller that just changed the board. Settles
   * once a read begun after this call has landed, `true` when it read the
   * board: a read already running may predate the change.
   */
  refresh(): Promise<boolean> {
    const running = this.running;
    if (running === null) return this.tick(true).then((o) => o.ok);
    this.forceAgain = true;
    // By the time the running read settles, its follow-up has begun.
    return running.then(() =>
      (this.running ?? this.tick(true)).then((o) => o.ok),
    );
  }

  /**
   * The board as it stands: the one held when the mark has not moved, else a
   * fresh read. A failed read throws what failed.
   */
  async read(): Promise<KanbanBoard> {
    const outcome = await this.tick(false);
    if (!outcome.ok) throw outcome.err;
    const board = this.state.board;
    if (board === null) throw new Error("The board has not been read yet.");
    return board;
  }

  /**
   * Holds card `id` open: its whole thread is read now, and again whenever
   * the card changes, until every holder lets go. Returns the way to let go.
   */
  hold(id: string): () => void {
    this.held.set(id, (this.held.get(id) ?? 0) + 1);
    if (this.copy !== null && this.whole.has(id))
      this.publish({ ...this.state, board: this.shown(this.copy) });
    void this.readWhole(id);
    let let_go = false;
    return () => {
      if (let_go) return;
      let_go = true;
      const n = (this.held.get(id) ?? 1) - 1;
      if (n > 0) this.held.set(id, n);
      else {
        this.held.delete(id);
        this.wholeAsked.set(id, (this.wholeAsked.get(id) ?? 0) + 1);
        this.wholeReceipts.delete(id);
        this.wholeFailed.delete(id);
        this.publish({
          ...this.state,
          board: this.copy === null ? null : this.shown(this.copy),
        });
      }
    };
  }

  /**
   * One timer, at the shortest cadence any watcher asked for; and while any
   * watches, a link that comes back reads what changed at once, which is
   * also how a phone opened from a notification catches up.
   */
  private retime(): void {
    if (this.watchers.size > 0 && this.unlink === null) {
      this.unlink = onLinkStatus((status) => {
        if (status === "live") void this.tick(true);
        // With the link gone the desktop may change unseen: the board shown
        // is the last matched one, said to be so until it matches again.
        else if (status === "lost" && this.copy !== null && !this.state.stale)
          this.publish({ ...this.state, stale: true });
      });
    } else if (this.watchers.size === 0 && this.unlink !== null) {
      this.unlink();
      this.unlink = null;
    }
    let fastest: number | null = null;
    for (const w of this.watchers.values()) {
      const ms = w.intervalMs ?? this.declaredMs;
      if (ms !== null && (fastest === null || ms < fastest)) fastest = ms;
    }
    if (fastest === this.timerMs) return;
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
    this.timerMs = fastest;
    if (fastest !== null) {
      this.timer = setInterval(() => void this.tick(false), fastest);
    }
  }

  private publish(next: BoardReadState): void {
    const threadReads = new Map<string, number>();
    for (const card of [
      ...(next.board?.cards ?? []),
      ...(next.board?.free_cards ?? []),
    ]) {
      const receipt = this.wholeReceipts.get(card.id);
      if (
        receipt !== undefined &&
        this.whole.has(card.id) &&
        card.thread_stale !== true
      )
        threadReads.set(card.id, receipt);
    }
    this.state = {
      ...next,
      threadReads,
      threadReadSequence: this.nextThreadReceipt,
    };
    for (const w of this.watchers.values()) w.onState(this.state);
  }

  /**
   * The board from the copy, with the threads of cards held open laid in. A
   * whole read must match its card revision to replace its fields: a new
   * comment or answer can leave the content version unchanged. Until the
   * matching read lands, only the earlier thread stays shown so an answer
   * just given does not fold away under the person who gave it.
   */
  private shown(copy: BoardCopy): KanbanBoard {
    const board = boardOf(copy);
    if (this.whole.size === 0) return board;
    const lay = <T extends WholeCard>(c: T): T => {
      const w = this.whole.get(c.id) as T | undefined;
      if (w === undefined || !this.held.has(c.id)) return c;
      return {
        ...w,
        header: c.header,
        position: c.position,
        column: c.column,
        updated_seq: c.updated_seq,
        touched_seq: c.touched_seq,
        topped_seq: c.topped_seq,
        ...("title" in c
          ? {
              title: c.title,
              version: c.version,
              pinned: c.pinned,
              kind: c.kind,
              colour: c.colour,
              archived: c.archived,
              parent: c.parent,
            }
          : {}),
        header_only: false,
        thread_held: true,
        thread_stale: readsDifferently(w, c),
      };
    };
    return {
      ...board,
      free_cards: board.free_cards.map(lay),
      cards: board.cards.map(lay),
      archived_cards: board.archived_cards?.map(lay),
    };
  }

  /**
   * Reads card `id` whole and lays it into the board shown. Reads run side by
   * side, so only the answer to the last one asked for is kept: an earlier
   * one landing after it is older.
   */
  private async readWhole(id: string): Promise<void> {
    const asked = (this.wholeAsked.get(id) ?? 0) + 1;
    this.wholeAsked.set(id, asked);
    this.wholeFailed.delete(id);
    const header =
      this.copy?.free[id]?.header ?? this.copy?.runCards[id]?.header;
    try {
      const token = this.detailTokens.get(id) ?? null;
      const read = await this.client.kanbanCardDetail({
        id,
        if_none_match: token,
      });
      if (!this.held.has(id) || this.wholeAsked.get(id) !== asked) return;
      if (read.status === "missing") {
        this.whole.delete(id);
        this.detailTokens.delete(id);
        if (this.copy !== null) {
          delete this.copy.free[id];
          delete this.copy.runCards[id];
          if (this.copy.headers !== undefined) delete this.copy.headers[id];
        }
      } else if (read.status === "fresh") {
        const card = read.detail.free_card ?? read.detail.card;
        if (card === null) {
          this.whole.delete(id);
          this.detailTokens.delete(id);
        } else {
          if (
            header !== undefined &&
            (("version" in card && card.version !== header.version) ||
              (card.touched_seq !== undefined &&
                card.touched_seq !== header.touched_seq))
          )
            throw new Error("Card detail does not match the requested header.");
          this.whole.set(id, {
            ...card,
            header,
            header_only: false,
            embedding_warnings: read.detail.embedding_warnings ?? [],
          });
          this.detailTokens.set(id, read.token);
        }
      } else {
        if (!this.whole.has(id))
          throw new Error("Unchanged detail has no cached card.");
        if (token === null || read.token !== token)
          throw new Error(
            "Unchanged detail does not match the requested token.",
          );
        const cached = this.whole.get(id)!;
        const current = this.copy?.free[id] ?? this.copy?.runCards[id];
        if (current === undefined || readsDifferently(cached, current))
          throw new Error(
            "Unchanged detail does not match the current header.",
          );
        this.detailTokens.set(id, read.token);
      }
      const card = this.whole.get(id);
      const current = this.copy?.free[id] ?? this.copy?.runCards[id];
      if (
        card !== undefined &&
        current !== undefined &&
        !readsDifferently(card, current)
      )
        this.wholeReceipts.set(id, ++this.nextThreadReceipt);
      else {
        this.wholeReceipts.delete(id);
        if (card !== undefined && current !== undefined)
          this.wholeFailed.add(id);
      }
      if (this.copy !== null) {
        this.publish({ ...this.state, board: this.shown(this.copy) });
      }
    } catch (err) {
      if (!this.held.has(id) || this.wholeAsked.get(id) !== asked) return;
      this.wholeFailed.add(id);
      console.warn(
        `board: the thread of ${id} could not be read: ${message(err)}`,
      );
    }
  }

  /**
   * One read at a time: a slow read never stacks requests. A forced read
   * asked for mid-read runs once that one ends, since the running one may
   * predate the change the caller made.
   */
  private tick(force: boolean): Promise<Outcome> {
    if (this.running !== null) {
      if (force) this.forceAgain = true;
      return this.running;
    }
    const running = this.pass(force).finally(() => {
      this.running = null;
      if (this.forceAgain) {
        this.forceAgain = false;
        void this.tick(true);
      }
    });
    this.running = running;
    return running;
  }

  /** The saved copy, shown as possibly stale, before the first read lands. */
  private async loadSaved(): Promise<void> {
    if (this.loadedSaved || this.store === null) return;
    this.loadedSaved = true;
    try {
      const saved = await this.store.load();
      if (saved === null || this.copy !== null) return;
      this.copy = saved.copy;
      this.publish({
        ...this.state,
        board: this.shown(saved.copy),
        stale: true,
        savedAt: saved.savedAt,
      });
    } catch (err) {
      console.warn(`board: the saved board could not be read: ${message(err)}`);
      this.publish({ ...this.state, keepProblem: message(err) });
    }
  }

  /** The desktop's declared cadence, read once; a failure is kept and shown. */
  private async declared(): Promise<void> {
    if (this.declaredMs !== null) return;
    try {
      const decl = await this.client.boardSyncSettings();
      this.declaredMs = decl.mark_poll_ms;
      this.declError = null;
      this.retime();
    } catch (err) {
      if (failedOnLink(err)) return;
      this.declError = `How often the board checks for changes is not declared: ${message(err)}`;
    }
  }

  /** The copy after the changes since it, checked against the desktop. */
  private async caughtUp(copy: BoardCopy | null): Promise<BoardCopy> {
    const reply = await this.client.kanbanBoardHeaders({
      cursor: copy?.headerCursor ?? null,
    });
    return applyHeaders(copy, reply);
  }

  private async pass(force: boolean): Promise<Outcome> {
    await this.loadSaved();
    await this.declared();
    try {
      const { mark, embedding_revision } = await this.client.kanbanBoardMark();
      if (
        !force &&
        this.copy !== null &&
        this.mark === mark &&
        this.embeddingRevision === (embedding_revision ?? null) &&
        !this.state.stale &&
        this.state.error === this.declError
      ) {
        for (const id of this.held.keys()) {
          if (this.wholeFailed.has(id)) void this.readWhole(id);
        }
        return { ok: true };
      }
      const before = this.copy;
      const embeddingChanged =
        this.embeddingRevision !== (embedding_revision ?? null);
      const next = await this.caughtUp(this.copy);
      this.copy = next;
      if (before !== null && before.storeId !== next.storeId) {
        this.whole.clear();
        this.wholeReceipts.clear();
        this.detailTokens.clear();
        for (const [id, asked] of this.wholeAsked)
          this.wholeAsked.set(id, asked + 1);
      }
      for (const id of this.whole.keys()) {
        if (next.free[id] === undefined && next.runCards[id] === undefined) {
          this.whole.delete(id);
          this.wholeReceipts.delete(id);
          this.detailTokens.delete(id);
        }
      }
      this.mark = mark;
      this.embeddingRevision = embedding_revision ?? null;
      // A held card that changed is read whole again; until it arrives the
      // thread shown is the one read before.
      for (const id of this.held.keys()) {
        if (embeddingChanged) this.detailTokens.delete(id);
        const was = before?.free[id] ?? before?.runCards[id];
        const now = next.free[id] ?? next.runCards[id];
        if (now === undefined) this.whole.delete(id);
        else if (
          was === undefined ||
          readsDifferently(was, now) ||
          embeddingChanged ||
          !this.whole.has(id) ||
          this.wholeFailed.has(id)
        )
          void this.readWhole(id);
      }
      const savedAt = new Date().toISOString();
      this.publish({
        ...this.state,
        board: this.shown(next),
        error: this.declError,
        reads: this.state.reads + 1,
        stale: false,
        savedAt,
      });
      if (
        before?.headerCursor?.revision !== next.headerCursor?.revision ||
        before?.headerCursor?.store_id !== next.headerCursor?.store_id ||
        JSON.stringify(before?.headerReply?.settings_overlay) !==
          JSON.stringify(next.headerReply?.settings_overlay)
      ) {
        for (const heard of [...readHeard]) heard();
      }
      if (this.store !== null) {
        this.store.save(next, savedAt).then(
          () => {
            if (this.state.keepProblem !== null)
              this.publish({ ...this.state, keepProblem: null });
          },
          (err: unknown) => {
            console.warn(
              `board: the board could not be saved: ${message(err)}`,
            );
            if (this.state.keepProblem !== message(err))
              this.publish({ ...this.state, keepProblem: message(err) });
          },
        );
      }
      return { ok: true };
    } catch (err) {
      this.publish({
        ...this.state,
        error: readFailure(err),
        misses: this.state.misses + (failedOnLink(err) ? 0 : 1),
      });
      return { ok: false, err };
    }
  }
}

const byClient = new WeakMap<HyllaClient, BoardReader>();

/** The reader for `client`, one per client, so its watchers share it. */
export function boardReaderFor(client: HyllaClient): BoardReader {
  let reader = byClient.get(client);
  if (reader === undefined) {
    reader = new BoardReader(client);
    byClient.set(client, reader);
  }
  return reader;
}

let shared: BoardReader | null = null;
let sharedStore: BoardCopyStore | null = null;

/**
 * Where the app's own reader keeps its copy between starts: the phone sets
 * this, as its owner declares, for the desktop it is paired with, before the
 * board is first read. A new store (another desktop, or none) starts a new
 * reader, so no copy from one desktop is ever shown as another's.
 */
export function keepBoardCopiesIn(store: BoardCopyStore | null): void {
  if (store === sharedStore) return;
  sharedStore = store;
  shared = null;
}

/**
 * Whether the app's reader has a board saved on this device to show before
 * the desktop is reached. A store that cannot be read has none to show.
 */
export async function hasSavedBoard(): Promise<boolean> {
  const store = sharedStore;
  if (store === null) return false;
  try {
    return (await store.load()) !== null;
  } catch (err) {
    console.warn(`board: the saved board could not be read: ${message(err)}`);
    return false;
  }
}

/** The app's own reader, over the client the app runs on, built on first use. */
export function sharedBoardReader(): BoardReader {
  shared ??= new BoardReader(createHyllaClient(), sharedStore);
  return shared;
}
