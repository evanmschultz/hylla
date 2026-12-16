/**
 * The one reader of the board for everything in the app that shows it: the
 * board page and the desktop's notices. The desktop is the only truth, and the
 * board is loaded lazily from it:
 *
 * - It polls the board's mark, two small reads, at the cadence the desktop's
 *   `board.sync` declares. Only when the mark moved does it ask for what
 *   changed since the copy it holds (`kanbanBoardSince`), so after the first
 *   light list only changes cross.
 * - Every answer carries the desktop's digest of the board. A copy whose own
 *   digest differs is never trusted: the board is read whole instead, and the
 *   mismatch is said at WARN.
 * - The list is light: threads' texts are read only for the cards a view
 *   holds open (`hold`), and read again when one of them changes.
 * - A card closed keeps its thread in memory, for the
 *   {@link KEPT_THREADS_MAX} cards opened last. Opened again while the
 *   board's card reads as it did at the close, it shows at once with no read:
 *   over the phone's link a whole read is slow. Otherwise the kept thread
 *   shows marked as updating until a fresh read replaces it.
 * - Where a {@link BoardCopyStore} is given (the phone, as its owner
 *   declares), the last matched copy is saved, and shown on the next start
 *   marked `stale` until it matches the desktop again.
 */

import {
  currentTo,
  historyApartIn,
  laidOver,
  lostEntries,
  readsDifferently,
  unchangedSince,
  type WholeCard,
} from "@/lib/boardCardState";
import { boardReadFailure, failureWords } from "@/lib/boardReadWords";
import {
  applyChanges,
  askOf,
  type BoardCopy,
  boardOf,
  digestOf,
} from "@/lib/boardSync";
import {
  CardReadPlaces,
  CardReads,
  settledWith,
  watched,
} from "@/lib/cardReadPlaces";
import type { HyllaClient, KanbanBoard, KanbanCardRead } from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { keptMap, keptSet } from "@/lib/keptEntries";
import { BoardRequestPending } from "@/lib/remote/boardTransfer";
import {
  linkStatus,
  liveLinkGeneration,
  onLinkStatus,
  onPairingEnd,
} from "@/lib/remote/linkStatus";
import { boardUsesPhoneLink, isLinkFailure } from "@/mobile/ipc/routes";

export interface BoardReadState {
  board: KanbanBoard | null;
  retryStopped?: boolean;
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
  /** Why the last whole read of a held card failed, by id, until one lands. */
  threadFailures: ReadonlyMap<string, string>;
  /** Held cards still waiting for their latest whole read, both places taken. */
  threadWaits: ReadonlySet<string>;
  /**
   * The last whole read of each held card that is off the board, by id: the
   * card as archived, or null once deleted. Absent until a read lands.
   */
  offBoard: ReadonlyMap<string, WholeCard | null>;
  /**
   * Reads that failed with the link up. That is the board failing, so a
   * caller waiting on the next read gives up on it. A read that failed on a
   * link that is down is in neither count: the next link decides.
   */
  misses: number;
  /**
   * The board shown is not matched against the desktop now: a saved copy
   * not yet matched, or the last matched one after the link was lost or a
   * read failed. It may be out of date, and is shown as such.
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
  threadFailures: new Map(),
  threadWaits: new Set(),
  offBoard: new Map(),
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

/** How many closed cards keep their threads in memory. */
export const KEPT_THREADS_MAX = 30;

/** A closed card's thread, kept for when it opens again. */
type KeptThread = {
  card: WholeCard;
  /**
   * The board's light card the thread was current to at the close; `null`
   * when that was not known, so the thread is never shown as current.
   */
  asOf: WholeCard | null;
};

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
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
  private mark: string | null = null;
  private running: Promise<Outcome> | null = null;
  /** A read was asked for while one ran, which may predate the change. */
  private forceAgain = false;
  private consecutiveFailures = 0;
  private retryAfter = 0;
  private attemptedLink = 0;
  private readonly watchers = new Map<symbol, Watcher>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private timerMs: number | null = null;
  /** The desktop's declared cadence, once read; null before or on failure. */
  private declaredMs: number | null = null;
  /** Why the declared cadence could not be read; kept until it can. */
  private declError: string | null = null;
  /** The board read's failure last logged, so each is logged once. */
  private logged: string | null = null;
  private loadedSaved = false;
  /** Cards a view holds open, by id, with how many views hold each. */
  private readonly held = new Map<string, number>();
  /** Whole cards, threads and all, for the cards held open. */
  private readonly whole = new Map<string, WholeCard>();
  private readonly wholeReceipts = new Map<string, number>();
  private nextThreadReceipt = 0;
  private readonly wholeFailed = new Set<string>();
  /** Why a held card's last whole read failed; kept until one lands. */
  private readonly failedWhy = new Map<string, string>();
  /** The last whole read of each held card off the board; null once deleted. */
  private readonly offRead = new Map<string, WholeCard | null>();
  /** Held cards' whole reads: their two places, ask order and the read owed. */
  private readonly reads: CardReads;
  /**
   * Held cards showing a kept thread not known to be current: shown marked
   * as updating until a fresh read lands.
   */
  private readonly unconfirmed = new Set<string>();
  /** Each held card as last shown, with the reads it was made from. */
  private readonly laid = new Map<
    string,
    { whole: WholeCard; light: WholeCard; stale: boolean; shown: WholeCard }
  >();
  /** Closed cards' threads, the least recently opened first. */
  private readonly kept = new Map<string, KeptThread>();
  private unlink: (() => void) | null = null;
  /** The newest matched copy not yet kept in the store. */
  private unkept: { copy: BoardCopy; savedAt: string } | null = null;
  /** A copy was kept in the store since this reader started. */
  private keptOnce = false;
  /** A save under way: saves never overlap, and the newest goes next. */
  private keeping = false;
  /** The pairing it read for ended: it holds and reads nothing more. */
  private ended = false;

  constructor(
    client: HyllaClient,
    store: BoardCopyStore | null = null,
    places = new CardReadPlaces(),
  ) {
    this.client = client;
    this.store = store;
    this.reads = new CardReads(places, {
      start: (id) => {
        if (this.held.has(id)) void this.readWhole(id);
      },
      publish: () => this.publish({ ...this.state }),
    });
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
    if (this.ended) {
      onState(this.state);
      return () => {};
    }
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

  /** Restart automatic retries only when the person asks to try again. */
  retry(): Promise<boolean> {
    this.consecutiveFailures = 0;
    this.retryAfter = 0;
    this.publish({ ...this.state, retryStopped: false });
    return this.refresh();
  }

  /**
   * The board as it stands: the one held when the mark has not moved, else a
   * fresh read. A failed read throws what failed.
   */
  async read(
    mode: "deliberate" | "notice" = "deliberate",
  ): Promise<KanbanBoard> {
    const outcome = await this.tick(
      mode === "deliberate" &&
        (this.state.retryStopped === true || Date.now() < this.retryAfter),
      mode === "notice",
    );
    if (!outcome.ok)
      throw outcome.err instanceof Error
        ? outcome.err
        : new Error(message(outcome.err));
    const board = this.state.board;
    if (board === null) throw new Error("The board has not been read yet.");
    return board;
  }

  /**
   * Holds card `id` open: its whole thread is read now, unless the thread
   * kept from its last close is current, and again whenever the card
   * changes, until every holder lets go. Returns the way to let go.
   */
  hold(id: string): () => void {
    if (this.ended) return () => {};
    const holders = this.held.get(id) ?? 0;
    this.held.set(id, holders + 1);
    if (holders > 0 || !this.reopen(id)) void this.readWhole(id);
    let let_go = false;
    return () => {
      if (let_go) return;
      let_go = true;
      const n = (this.held.get(id) ?? 1) - 1;
      if (n > 0) this.held.set(id, n);
      else {
        this.keep(id);
        this.held.delete(id);
        this.whole.delete(id);
        this.wholeReceipts.delete(id);
        this.wholeFailed.delete(id);
        this.failedWhy.delete(id);
        this.offRead.delete(id);
        this.reads.release(id);
        this.unconfirmed.delete(id);
        this.laid.delete(id);
        this.publish({
          ...this.state,
          board: this.copy === null ? null : this.shown(this.copy),
        });
      }
    };
  }

  /**
   * Reads held card `id` whole again now, for a person who asked to. Nothing
   * is asked while a read of it whose answer could still be used is on its
   * way, so presses never stack, nor while both its places are taken.
   */
  readThread(id: string): void {
    if (this.held.has(id) && !this.reads.answering(id)) void this.readWhole(id);
  }

  /**
   * Drops every kept thread: the board is another one, so none of them may
   * show again. A pairing's end drops all the reader holds ({@link end}).
   */
  forgetKept(): void {
    this.kept.clear();
  }

  /**
   * Drops everything read from the desktop, for good: its pairing ended, so
   * nothing of it may stay on this device or show again. Its watchers are
   * told of an empty board and then let go; it never reads, saves or lays in
   * a read again, even one already on its way.
   */
  end(): void {
    this.copy = null;
    this.mark = null;
    this.unkept = null;
    this.forceAgain = false;
    this.kept.clear();
    this.held.clear();
    this.whole.clear();
    this.wholeReceipts.clear();
    this.wholeFailed.clear();
    this.failedWhy.clear();
    this.offRead.clear();
    this.reads.end();
    this.unconfirmed.clear();
    this.laid.clear();
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
    this.timerMs = null;
    this.unlink?.();
    this.unlink = null;
    this.publish(NO_BOARD_READ);
    this.ended = true;
    this.watchers.clear();
  }

  /** What a reader whose pairing ended answers every read with. */
  private endedOutcome(): Outcome {
    return {
      ok: false,
      err: new Error(
        "The pairing with this computer ended: its board is no longer read.",
      ),
    };
  }

  /** Card `id` as the board's light list holds it now. */
  private lightCard(id: string): WholeCard | undefined {
    return this.copy?.free[id] ?? this.copy?.runCards[id];
  }

  /**
   * Keeps card `id`'s thread as its last holder lets go. It is current to
   * the board's card only when no read of it is due: none on its way, none
   * failed, none waited on, and the board matched to the desktop.
   */
  private keep(id: string): void {
    const card = this.whole.get(id);
    const light = this.lightCard(id);
    if (card === undefined || light === undefined) return;
    const current =
      !this.reads.answering(id) &&
      !this.wholeFailed.has(id) &&
      !this.unconfirmed.has(id) &&
      !this.state.stale &&
      currentTo(card, light);
    this.kept.delete(id);
    this.kept.set(id, { card, asOf: current ? light : null });
    for (const oldest of this.kept.keys()) {
      if (this.kept.size <= KEPT_THREADS_MAX) break;
      this.kept.delete(oldest);
    }
  }

  /**
   * Lays in the thread kept from card `id`'s last close. It shows as current
   * only when the board is matched to the desktop and its card reads as it
   * did at the close; otherwise it shows marked as updating. Returns whether
   * it is current, so no read is needed.
   */
  private reopen(id: string): boolean {
    const kept = this.kept.get(id);
    if (kept === undefined) return false;
    this.kept.delete(id);
    const now = this.lightCard(id);
    if (this.copy === null || now === undefined) return false;
    const current =
      kept.asOf !== null && !this.state.stale && unchangedSince(kept.asOf, now);
    if (!current && lostEntries(kept.card, now)) return false;
    this.whole.set(id, kept.card);
    if (current) this.wholeReceipts.set(id, ++this.nextThreadReceipt);
    else this.unconfirmed.add(id);
    this.publish({ ...this.state, board: this.shown(this.copy) });
    return current;
  }

  /**
   * One timer, at the shortest cadence any watcher asked for; and while any
   * watches, a link that comes back reads what changed at once, which is
   * also how a phone opened from a notification catches up.
   */
  private retime(): void {
    if (this.ended) return;
    if (this.watchers.size > 0 && this.unlink === null) {
      const unlinked = onLinkStatus((status) => {
        if (status === "live") void this.tick(true);
        // With the link gone the desktop may change unseen: the board shown
        // is the last matched one, said to be so until it matches again.
        else if (status === "lost" && this.copy !== null && !this.state.stale)
          this.publish({ ...this.state, stale: true });
      });
      // Put away, the app may be ended before the board goes quiet.
      const putAway = () => {
        if (document.visibilityState === "hidden") this.keepNewest();
      };
      const watchesPage = typeof document !== "undefined";
      if (watchesPage) document.addEventListener("visibilitychange", putAway);
      this.unlink = () => {
        unlinked();
        if (watchesPage)
          document.removeEventListener("visibilitychange", putAway);
      };
    } else if (this.watchers.size === 0 && this.unlink !== null) {
      this.unlink();
      this.unlink = null;
      this.keepNewest();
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
    if (this.ended) return;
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
    // A read of a card that has come back to the board is that card's thread.
    const offBoard = new Map<string, WholeCard | null>();
    for (const [id, card] of this.offRead)
      if (this.lightCard(id) === undefined) offBoard.set(id, card);
    this.state = {
      ...next,
      threadReads: keptMap(this.state.threadReads, threadReads),
      threadReadSequence: this.nextThreadReceipt,
      threadFailures: keptMap(this.state.threadFailures, this.failedWhy),
      threadWaits: keptSet(this.state.threadWaits, this.reads.waiting()),
      offBoard: keptMap(this.state.offBoard, offBoard),
    };
    for (const w of this.watchers.values()) w.onState(this.state);
  }

  /**
   * The board from the copy, with the threads of cards held open laid in,
   * each with its history beside it: the light list carries none. A whole
   * read must match its card revision to replace its fields: a new comment or
   * answer can leave the content version unchanged. Until the matching read
   * lands, only the earlier thread and history stay shown so an answer just
   * given does not fold away under the person who gave it.
   */
  private shown(copy: BoardCopy): KanbanBoard {
    const board = boardOf(copy);
    if (this.whole.size === 0) return board;
    const lay = <T extends WholeCard>(c: T): T => {
      const w = this.whole.get(c.id) as T | undefined;
      if (w === undefined) return c;
      // The same whole read over the same card, marked the same, is the
      // card shown before, so a change elsewhere does not draw it again.
      const stale = this.unconfirmed.has(c.id);
      const was = this.laid.get(c.id);
      if (was?.whole === w && was.light === c && was.stale === stale)
        return was.shown as T;
      const shown = laidOver(w, c, stale, was?.shown as T | undefined);
      this.laid.set(c.id, { whole: w, light: c, stale, shown });
      return shown;
    };
    return {
      ...board,
      free_cards: board.free_cards.map(lay),
      cards: board.cards.map(lay),
    };
  }

  /**
   * Reads card `id` whole and lays it into the board shown, in one of its two
   * places; with both taken, one read is owed until a place frees. A read
   * runs beside one on its way, so an answer is laid only when none asked
   * after it has landed.
   */
  private async readWhole(id: string): Promise<void> {
    const asked = this.reads.start(id);
    if (asked === null) return;
    this.wholeFailed.delete(id);
    const call = watched<KanbanCardRead>(
      () =>
        this.client.kanbanCardWatched?.(id) ??
        settledWith(this.client.kanbanCard(id)),
    );
    void call.settled.then(() => this.reads.settle(id));
    try {
      const read = await call.read;
      const landing = this.reads.land(id, asked);
      if (!this.held.has(id) || !landing.use) return;
      const card = read.free_card ?? read.card;
      // Asked before a change seen since, it stays marked until a later read lands.
      if (!landing.moved) this.unconfirmed.delete(id);
      this.wholeFailed.delete(id);
      this.failedWhy.delete(id);
      // Off the board, no light card lays it in: it is told on its own.
      if (this.lightCard(id) === undefined) this.offRead.set(id, card);
      else this.offRead.delete(id);
      if (card === null) {
        this.whole.delete(id);
        this.wholeReceipts.delete(id);
      } else {
        this.whole.set(id, card);
        this.wholeReceipts.set(id, ++this.nextThreadReceipt);
      }
      if (this.copy !== null) {
        this.publish({ ...this.state, board: this.shown(this.copy) });
      }
    } catch (err) {
      if (!this.reads.land(id, asked).use || !this.held.has(id)) return;
      this.wholeFailed.add(id);
      console.warn(
        `board: the thread of ${id} could not be read: ${message(err)}`,
      );
      // Said where the card is open, so its thread never waits unexplained.
      this.failedWhy.set(id, failureWords(err));
      this.publish({ ...this.state });
    }
  }

  /**
   * One read at a time: a slow read never stacks requests. A forced read
   * asked for mid-read runs once that one ends, since the running one may
   * predate the change the caller made.
   */
  private tick(force: boolean, notice = false): Promise<Outcome> {
    if (this.ended) return Promise.resolve(this.endedOutcome());
    if (this.running !== null) {
      if (force) this.forceAgain = true;
      return this.running;
    }
    const now = Date.now();
    const link = liveLinkGeneration();
    if (link !== this.attemptedLink && linkStatus() === "live") {
      this.consecutiveFailures = 0;
      this.retryAfter = 0;
      if (this.state.retryStopped)
        this.publish({ ...this.state, retryStopped: false });
    }
    if (this.state.retryStopped) {
      if (!force && !(notice && now >= this.retryAfter))
        return Promise.resolve({ ok: false, err: this.state.error });
      // Even a pending request or a lost link spends this probe. Only a
      // matched board restarts polling; another notice waits its turn.
      this.retryAfter = now + this.backoffMs();
    } else if (!force && !notice && now < this.retryAfter) {
      return Promise.resolve({ ok: false, err: this.state.error });
    }
    this.attemptedLink = link;
    const forceNotice =
      notice && !this.state.retryStopped && now < this.retryAfter;
    const running = this.pass(force || forceNotice).finally(() => {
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
      if (saved === null || this.copy !== null || this.ended) return;
      this.copy = historyApartIn(saved.copy);
      this.publish({
        ...this.state,
        board: this.shown(this.copy),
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
      const declError = `How often the board checks for changes is not declared: ${failureWords(err)}`;
      if (declError !== this.declError)
        console.warn(
          `board: the board's cadence could not be read: ${message(err)}`,
        );
      this.declError = declError;
    }
  }

  /**
   * Keeps the newest matched copy in the store, if one is not kept yet. The
   * store takes the whole copy, so the phone keeps it only when the board is
   * quiet, is put away, or is first matched, never on every read: a busy
   * board was written whole about once a second (card
   * phone-board-redraws-everything-slow-2026-11-12). One save at a time; a
   * copy newer than the one being saved, or one the store refused, waits for
   * the next of those moments. An app ended while the board is busy, and not
   * put away first, starts from an older copy, shown stale until it reads:
   * a rare edge, card phone-board-copy-older-after-kill-while-busy-2026-11-12.
   */
  private keepNewest(): void {
    if (
      this.ended ||
      this.store === null ||
      this.keeping ||
      this.unkept === null
    )
      return;
    const { copy, savedAt } = this.unkept;
    this.unkept = null;
    this.keeping = true;
    this.store
      .save(copy, savedAt)
      .then(
        () => {
          this.keptOnce = true;
          if (this.state.keepProblem !== null)
            this.publish({ ...this.state, keepProblem: null });
        },
        (err: unknown) => {
          this.unkept ??= { copy, savedAt };
          console.warn(`board: the board could not be saved: ${message(err)}`);
          if (this.state.keepProblem !== message(err))
            this.publish({ ...this.state, keepProblem: message(err) });
        },
      )
      .finally(() => {
        this.keeping = false;
      });
  }

  /** The copy after the changes since it, checked against the desktop. */
  private async caughtUp(copy: BoardCopy | null): Promise<BoardCopy> {
    const changes = await this.client.kanbanBoardSince(askOf(copy));
    const next = applyChanges(copy, changes);
    if (digestOf(next) === changes.ids_digest) return next;
    console.warn(
      `board: the copy held (as of write ${copy?.at ?? 0}) does not match the desktop's board at write ${changes.at}; reading the board whole`,
    );
    const again = await this.client.kanbanBoardSince(askOf(null));
    const whole = applyChanges(null, again);
    if (digestOf(whole) !== again.ids_digest) {
      throw new Error(
        `The board read whole does not match the desktop's own digest of it (write ${again.at}).`,
      );
    }
    return whole;
  }

  private backoffMs(): number {
    return (
      (this.declaredMs ?? 1000) * 2 ** Math.min(this.consecutiveFailures, 3)
    );
  }

  private async pass(force: boolean): Promise<Outcome> {
    await this.loadSaved();
    await this.declared();
    try {
      // The mark first: a write landing between it and the read is in the
      // read, and the next poll's mark differs, so it is read again.
      const { mark } = await this.client.kanbanBoardMark();
      if (this.ended) return this.endedOutcome();
      const matched = this.copy !== null && !this.state.stale;
      if (!force && matched && mark === this.mark) {
        // The board is quiet: the newest copy is kept now.
        this.keepNewest();
        for (const id of this.wholeFailed) void this.readWhole(id);
        this.logged = null;
        if (this.state.error !== this.declError)
          this.publish({ ...this.state, error: this.declError });
        return { ok: true };
      }
      const before = this.copy;
      const next = await this.caughtUp(this.copy);
      // A read that lands after the pairing ended is that computer's board.
      if (this.ended) return this.endedOutcome();
      this.copy = next;
      this.mark = mark;
      this.consecutiveFailures = 0;
      this.retryAfter = 0;
      // A kept thread goes with its card, and all go with another store.
      if (before !== null && before.storeId !== next.storeId) this.kept.clear();
      for (const id of this.kept.keys())
        if (next.free[id] === undefined && next.runCards[id] === undefined)
          this.kept.delete(id);
      // A held card that changed is read whole again; until it arrives the
      // thread shown is the one read before. One off the board is read on
      // every board change: the light list cannot say whether it changed.
      for (const id of this.held.keys()) {
        const was = before?.free[id] ?? before?.runCards[id];
        const now = next.free[id] ?? next.runCards[id];
        if (now === undefined) {
          this.whole.delete(id);
          this.unconfirmed.delete(id);
          void this.readWhole(id);
        } else if (was !== undefined && readsDifferently(was, now)) {
          // A decision changes the card with no new version: the read held
          // is not current to it.
          this.unconfirmed.add(id);
          this.reads.changed(id);
          void this.readWhole(id);
        } else if (
          was === undefined ||
          !this.whole.has(id) ||
          this.wholeFailed.has(id)
        )
          void this.readWhole(id);
      }
      const savedAt = new Date().toISOString();
      const wasStale = this.state.stale;
      this.logged = null;
      this.publish({
        ...this.state,
        board: this.shown(next),
        error: this.declError,
        reads: this.state.reads + 1,
        retryStopped: false,
        stale: false,
        savedAt,
      });
      for (const heard of [...readHeard]) heard();
      if (this.store !== null) {
        this.unkept = { copy: next, savedAt };
        // The first match, a match after a stale board, and a store that
        // refused are kept at once; otherwise the board waits to go quiet.
        if (!this.keptOnce || wasStale || this.state.keepProblem !== null)
          this.keepNewest();
      }
      return { ok: true };
    } catch (err) {
      if (this.ended) return this.endedOutcome();
      // The notice says the person's words; the log keeps the request line.
      if (message(err) !== this.logged) {
        this.logged = message(err);
        console.warn(`board: the board could not be read: ${this.logged}`);
      }
      if (
        err instanceof BoardRequestPending ||
        (err instanceof HyllaClientError &&
          err.cause instanceof BoardRequestPending)
      )
        return { ok: false, err };
      if (boardUsesPhoneLink() && !failedOnLink(err)) {
        this.consecutiveFailures++;
        this.retryAfter = Date.now() + this.backoffMs();
      }
      const retryStopped = this.consecutiveFailures >= 3;
      const error = boardReadFailure(err);
      const misses = this.state.misses + (failedOnLink(err) ? 0 : 1);
      // A board that cannot be read may change unseen, as with the link
      // lost: the copy shown is said to be so until a read matches again.
      const stale = this.state.stale || this.copy !== null;
      if (
        error !== this.state.error ||
        misses !== this.state.misses ||
        stale !== this.state.stale
      )
        this.publish({ ...this.state, error, misses, stale, retryStopped });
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
// Kept past a reader: a call it left running still holds a card's place.
const sharedPlaces = new CardReadPlaces();

/**
 * Where the app's own reader keeps its copy between starts: the phone sets
 * this, as its owner declares, for the desktop it is paired with, before the
 * board is first read. A new store (another desktop, or none) starts a new
 * reader, so no copy from one desktop is ever shown as another's.
 */
export function keepBoardCopiesIn(store: BoardCopyStore | null): void {
  if (store === sharedStore) return;
  sharedStore = store;
  // A view may still hold the old reader: nothing it kept may show again.
  shared?.forgetKept();
  shared = null;
}

// The phone's pairing ended (signed out, or paired anew): the app's reader
// lets go of that computer's board whatever store is set, and a view still
// holding it shows nothing of it again. The next use starts a new reader.
onPairingEnd(() => {
  shared?.end();
  shared = null;
});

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
  shared ??= new BoardReader(createHyllaClient(), sharedStore, sharedPlaces);
  return shared;
}
