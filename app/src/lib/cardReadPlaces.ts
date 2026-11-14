/**
 * Whole reads of the cards held open, two at most per card on their way.
 *
 * A read takes a place until the desktop call itself ends, not until its
 * caller stops waiting: over the phone's link a call given up at its
 * deadline can still be running. So a stuck call never blocks a newer read
 * (the other place is free), and stuck calls never pile up past two.
 */

/** Whole reads of one card that may be on their way at once. */
export const CARD_READ_PLACES = 2;

/**
 * How long both places of a card may stay taken before it says it still
 * waits for its latest version: well over a normal read over the phone's
 * link, well under the transport's deadline.
 */
export const STILL_WAITING_MS = 2_000;

/** A whole read, and when the call behind it ends either way. */
export interface WatchedRead<T> {
  read: Promise<T>;
  /** Resolves, never rejects, once the call itself has ended. */
  settled: Promise<void>;
}

/** `read` watched for a client that cannot say more: it ends as it settles. */
export function settledWith<T>(read: Promise<T>): WatchedRead<T> {
  return {
    read,
    settled: read.then(
      () => {},
      () => {},
    ),
  };
}

/** The read `make` starts, watched. */
export function watched<T>(make: () => WatchedRead<T>): WatchedRead<T> {
  try {
    return make();
  } catch (err) {
    // A call that throws at once is a read that failed at once.
    return settledWith(Promise.reject(err));
  }
}

/**
 * The places taken, by card id. Readers that follow one another over one
 * desktop share one ledger, so a call left from before a pairing reset still
 * holds its place.
 */
export class CardReadPlaces {
  private readonly taken = new Map<string, number>();
  private readonly freed = new Set<(id: string) => void>();

  take(id: string): boolean {
    const n = this.busy(id);
    if (n >= CARD_READ_PLACES) return false;
    this.taken.set(id, n + 1);
    return true;
  }

  free(id: string): void {
    const n = this.busy(id) - 1;
    if (n > 0) this.taken.set(id, n);
    else this.taken.delete(id);
    for (const heard of [...this.freed]) heard(id);
  }

  busy(id: string): number {
    return this.taken.get(id) ?? 0;
  }

  onFree(heard: (id: string) => void): () => void {
    this.freed.add(heard);
    return () => {
      this.freed.delete(heard);
    };
  }
}

/** What an answer that landed is worth. */
export interface Landing {
  /** No read asked after it has landed: it is the newest to land. */
  use: boolean;
  /** A change to the card was seen after it was asked. */
  moved: boolean;
}

/**
 * One reader's whole reads: their ask order, which of them a change was seen
 * after, the read owed while both places are taken, and the cards that have
 * waited too long. `start` is told when an owed read of a card may start;
 * `publish` when the cards still waiting change.
 */
export class CardReads {
  private readonly asked = new Map<string, number>();
  /** The newest ask whose answer was used, or that a let-go voided. */
  private readonly used = new Map<string, number>();
  /** Asks whose answer has not landed, each with whether it moved. */
  private readonly away = new Map<string, Map<number, boolean>>();
  private readonly owed = new Set<string>();
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();
  private readonly waits = new Set<string>();
  private readonly unheard: () => void;

  constructor(
    private readonly places: CardReadPlaces,
    private readonly on: { start: (id: string) => void; publish: () => void },
  ) {
    this.unheard = places.onFree((id) => {
      if (this.places.busy(id) < CARD_READ_PLACES) {
        this.unarm(id);
        if (this.waits.delete(id)) this.on.publish();
      }
      if (this.owed.has(id)) this.on.start(id);
    });
  }

  /**
   * Takes a place for a read of `id`: its ask number, or null when both are
   * taken. Then one read is owed, started when a place frees.
   */
  start(id: string): number | null {
    if (!this.places.take(id)) {
      this.owed.add(id);
      this.arm(id);
      return null;
    }
    // Asked after every change seen so far, it is the read owed.
    this.owed.delete(id);
    const n = (this.asked.get(id) ?? 0) + 1;
    this.asked.set(id, n);
    const away = this.away.get(id) ?? new Map<number, boolean>();
    away.set(n, false);
    this.away.set(id, away);
    if (this.places.busy(id) >= CARD_READ_PLACES) this.arm(id);
    return n;
  }

  /** The call behind a read of `id` ended: its place is free. */
  settle(id: string): void {
    this.places.free(id);
  }

  /** The answer to ask `n` of `id` landed, an answer or a failure alike. */
  land(id: string, n: number): Landing {
    const away = this.away.get(id);
    const moved = away?.get(n) ?? false;
    away?.delete(n);
    if (away?.size === 0) this.away.delete(id);
    if (n <= (this.used.get(id) ?? 0)) return { use: false, moved };
    this.used.set(id, n);
    return { use: true, moved };
  }

  /** A change to `id` was seen: every read away was asked before it. */
  changed(id: string): void {
    const away = this.away.get(id);
    for (const n of away?.keys() ?? []) away?.set(n, true);
  }

  /** An answer to a read of `id` that could still be used has not landed. */
  answering(id: string): boolean {
    const used = this.used.get(id) ?? 0;
    for (const n of this.away.get(id)?.keys() ?? []) if (n > used) return true;
    return false;
  }

  /** The cards whose places have both stayed taken past the declared time. */
  waiting(): ReadonlySet<string> {
    return this.waits;
  }

  /** `id` is let go: nothing asked so far is used. Its places stay taken. */
  release(id: string): void {
    this.used.set(id, this.asked.get(id) ?? 0);
    this.away.delete(id);
    this.owed.delete(id);
    this.unarm(id);
    this.waits.delete(id);
  }

  /** The reader ended: it is told nothing more. Calls still free places. */
  end(): void {
    this.unheard();
    for (const id of [...this.timers.keys()]) this.unarm(id);
    this.asked.clear();
    this.used.clear();
    this.away.clear();
    this.owed.clear();
    this.waits.clear();
  }

  private arm(id: string): void {
    if (this.timers.has(id) || this.waits.has(id)) return;
    const timer = setTimeout(() => {
      this.timers.delete(id);
      if (this.places.busy(id) < CARD_READ_PLACES) return;
      this.waits.add(id);
      this.on.publish();
    }, STILL_WAITING_MS);
    this.timers.set(id, timer);
  }

  private unarm(id: string): void {
    clearTimeout(this.timers.get(id));
    this.timers.delete(id);
  }
}
