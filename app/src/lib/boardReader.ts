/**
 * The one reader of the board for everything in the app that shows it: the
 * board page and the desktop's notices. It polls the board's mark, which costs
 * two small reads, and reads the whole board only when the mark moved, so a
 * board nobody is changing costs the mark and nothing else.
 */

import type { HyllaClient, KanbanBoard } from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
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
   * Reads that failed with the link up. That is the board failing, so a
   * caller waiting on the next read gives up on it. A read that failed on a
   * link that is down is in neither count: the next link decides.
   */
  misses: number;
}

const NO_BOARD_READ: BoardReadState = {
  board: null,
  error: null,
  reads: 0,
  misses: 0,
};

/** The read failed because the phone's link to the desktop did. */
function failedOnLink(err: unknown): boolean {
  return (
    isLinkFailure(err) ||
    (err instanceof HyllaClientError && isLinkFailure(err.cause))
  );
}

type Outcome = { ok: true } | { ok: false; err: unknown };

type Watcher = { onState: (s: BoardReadState) => void; intervalMs: number };

export class BoardReader {
  private readonly client: HyllaClient;
  private state: BoardReadState = NO_BOARD_READ;
  /** The mark read before the board held now, so a write after it shows. */
  private mark: string | null = null;
  private running: Promise<Outcome> | null = null;
  /** A read was asked for while one ran, which may predate the change. */
  private forceAgain = false;
  private readonly watchers = new Map<symbol, Watcher>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private timerMs: number | null = null;

  constructor(client: HyllaClient) {
    this.client = client;
  }

  /** What the reader holds now. */
  get current(): BoardReadState {
    return this.state;
  }

  /**
   * Keeps `onState` told of every change, polling at least every
   * `intervalMs` while anyone watches. Returns the way to stop.
   */
  watch(onState: (s: BoardReadState) => void, intervalMs: number): () => void {
    const key = Symbol("board watcher");
    this.watchers.set(key, { onState, intervalMs });
    this.retime();
    void this.tick(false);
    return () => {
      this.watchers.delete(key);
      this.retime();
    };
  }

  /**
   * Reads the whole board now, for a caller that just changed it. Settles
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

  /** One timer, at the shortest cadence any watcher asked for. */
  private retime(): void {
    let fastest: number | null = null;
    for (const w of this.watchers.values()) {
      if (fastest === null || w.intervalMs < fastest) fastest = w.intervalMs;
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
    this.state = next;
    for (const w of this.watchers.values()) w.onState(next);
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

  private async pass(force: boolean): Promise<Outcome> {
    try {
      // The mark first: a write landing between it and the board read is in
      // the board, and the next poll's mark differs, so it is read again.
      const { mark } = await this.client.kanbanBoardMark();
      if (!force && this.state.board !== null && mark === this.mark) {
        if (this.state.error !== null)
          this.publish({ ...this.state, error: null });
        return { ok: true };
      }
      const board = await this.client.kanbanBoard();
      this.mark = mark;
      this.publish({
        ...this.state,
        board,
        error: null,
        reads: this.state.reads + 1,
      });
      return { ok: true };
    } catch (err) {
      this.publish({
        ...this.state,
        error: err instanceof Error ? err.message : String(err),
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

/** The app's own reader, over the client the app runs on, built on first use. */
export function sharedBoardReader(): BoardReader {
  shared ??= new BoardReader(createHyllaClient());
  return shared;
}
