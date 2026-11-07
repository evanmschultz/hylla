/**
 * A board reader's own copy of the board, built from the desktop's change sets
 * (`kanbanBoardSince`) and nothing else. The desktop is the only truth: each
 * answer carries the desktop's digest of the board, and a copy whose own
 * digest differs is never trusted; the reader reads the board whole instead.
 *
 * The copy holds the light list only: every card's thread keeps its entry ids,
 * kinds, authors, files and receipts, and leaves the texts for `kanbanCard`.
 */

import type {
  KanbanBoard,
  KanbanBoardChanges,
  KanbanBoardHeld,
  KanbanBoardLooks,
  KanbanBoardPeople,
  KanbanBoardSinceRequest,
  KanbanCard,
  KanbanColumn,
  KanbanFreeCard,
  KanbanRun,
  KanbanReceipt,
} from "@/lib/hylla";

/** What a reader keeps between asks; plain JSON, so it can be saved as is. */
export interface BoardCopy {
  /** The `work.db` this copy came from. */
  storeId: string;
  /** The write the copy is as of: the next ask's `since`. */
  at: number;
  held: KanbanBoardHeld;
  person: string | null;
  free: Record<string, KanbanFreeCard>;
  runCards: Record<string, KanbanCard>;
  columns: KanbanColumn[];
  orders: Record<string, string[]>;
  runs: KanbanRun[];
  recipients: string[];
  looks: KanbanBoardLooks;
  /**
   * Who the pickers offer. Absent from a copy an app saved without it; its
   * `held` then has no print either, so the next answer carries it.
   */
  people?: KanbanBoardPeople;
  archivedCount: number;
  /** The desktop's digest at `at`, which this copy matched when it was made. */
  digest: string;
  receiptMetadata?: Record<string, KanbanReceipt[]>;
}

/** Apply only delivery state, preserving held thread text and graph revisions. */
export function withReceiptMetadata<T extends KanbanFreeCard | KanbanCard>(
  card: T,
  metadata: Record<string, KanbanReceipt[]>,
): T {
  const receipts = <E extends { id: string }>(entry: E) =>
    Object.prototype.hasOwnProperty.call(metadata, entry.id)
      ? { ...entry, receipts: metadata[entry.id], receipts_unavailable: false }
      : entry;
  return {
    ...receipts(card),
    comments: card.comments.map(receipts),
    outcomes: card.outcomes.map(receipts),
    questions: card.questions.map((question) => ({
      ...receipts(question),
      answers: question.answers.map(receipts),
    })),
  };
}

/** The ask a reader holding `copy` sends; nothing held asks for everything. */
export function askOf(copy: BoardCopy | null): KanbanBoardSinceRequest {
  if (copy === null) return { since: 0, store_id: null };
  return { since: copy.at, store_id: copy.storeId, held: copy.held };
}

const NO_LOOKS: KanbanBoardLooks = {
  archived_lane_shown: false,
  sub_cards_separate: false,
  card_kinds: [],
  entry_labels: [],
  colours: [],
};

/**
 * `copy` with `changes` applied. An answer for `since` 0 is the whole board
 * and replaces the copy; any other must answer this copy's own `at`.
 */
export function applyChanges(
  copy: BoardCopy | null,
  changes: KanbanBoardChanges,
): BoardCopy {
  const base: BoardCopy | null = changes.since === 0 ? null : copy;
  if (changes.since !== 0 && (base === null || base.at !== changes.since)) {
    throw new Error(
      `the board's changes answer write ${changes.since}, but this copy is as of ${base?.at ?? "nothing"}`,
    );
  }
  const free = { ...(base?.free ?? {}) };
  const runCards = { ...(base?.runCards ?? {}) };
  for (const id of [...changes.removed, ...changes.archived]) {
    delete free[id];
    delete runCards[id];
  }
  for (const card of changes.free_cards) free[card.id] = card;
  for (const card of changes.cards) runCards[card.id] = card;
  const mergedReceipts = {
    ...(base?.receiptMetadata ?? {}),
    ...(changes.receipt_metadata ?? {}),
  };
  const heldItems = new Set<string>();
  for (const card of [...Object.values(free), ...Object.values(runCards)]) {
    heldItems.add(card.id);
    for (const entry of [...card.comments, ...card.outcomes])
      heldItems.add(entry.id);
    for (const question of card.questions) {
      heldItems.add(question.id);
      for (const answer of question.answers) heldItems.add(answer.id);
    }
  }
  const receiptMetadata = Object.fromEntries(
    Object.entries(mergedReceipts).filter(([id]) => heldItems.has(id)),
  );
  if (Object.keys(receiptMetadata).length > 0) {
    for (const [id, card] of Object.entries(free))
      free[id] = withReceiptMetadata(card, receiptMetadata);
    for (const [id, card] of Object.entries(runCards))
      runCards[id] = withReceiptMetadata(card, receiptMetadata);
  }
  return {
    storeId: changes.store_id,
    at: changes.at,
    held: changes.held,
    person: changes.person,
    free,
    runCards,
    columns: changes.columns ?? base?.columns ?? [],
    orders: { ...(base?.orders ?? {}), ...changes.orders },
    runs: changes.runs ?? base?.runs ?? [],
    recipients: changes.recipients_default ?? base?.recipients ?? [],
    looks: changes.looks ?? base?.looks ?? NO_LOOKS,
    people: changes.people ?? base?.people,
    archivedCount: changes.archived_count,
    digest: changes.ids_digest,
    receiptMetadata,
  };
}

/**
 * The board as the page shows it: every card on the board, each in its
 * column's "Your order". The Archived lane is read on its own, when opened.
 */
export function boardOf(copy: BoardCopy): KanbanBoard {
  const position = (column: string, id: string): number | null => {
    const at = copy.orders[column]?.indexOf(id) ?? -1;
    return at < 0 ? null : at;
  };
  const free_cards = Object.values(copy.free)
    .map((c) => ({ ...c, position: position(c.column, c.id) }))
    .sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const cards = Object.values(copy.runCards)
    .map((c) => ({ ...c, position: position(c.column, c.id) }))
    .sort((a, b) =>
      a.run_id !== b.run_id
        ? a.run_id < b.run_id
          ? -1
          : 1
        : a.step_key < b.step_key
          ? -1
          : a.step_key > b.step_key
            ? 1
            : 0,
    );
  return {
    columns: copy.columns.map((c) => ({
      ...c,
      order: copy.orders[c.name] ?? [],
    })),
    runs: copy.runs,
    cards,
    free_cards,
    person: copy.person,
    recipients_default: copy.recipients,
    // Left out, as a desktop that sends none leaves them, while not held.
    ...(copy.people === undefined
      ? {}
      : {
          participants: copy.people.participants,
          sessions: copy.people.sessions,
          aliases: copy.people.aliases,
        }),
    archived_cards: [],
    archived_count: copy.archivedCount,
    archived_lane_shown: copy.looks.archived_lane_shown,
    sub_cards_separate: copy.looks.sub_cards_separate === true,
    card_kinds: copy.looks.card_kinds,
    entry_labels: copy.looks.entry_labels,
    colours: copy.looks.colours,
  };
}

const FNV_OFFSET = 0xcbf29ce484222325n;
const FNV_PRIME = 0x100000001b3n;
const U64 = (1n << 64n) - 1n;
const utf8 = new TextEncoder();

/**
 * The desktop's board digest (`hylla_fe_api::board_sync::board_digest`):
 * FNV-1a 64 over each `(id, seq)` in id order, the id's UTF-8 bytes then a 0,
 * the seq in decimal then a 0, as 16 lower-case hex digits.
 */
export function boardDigest(cards: Iterable<[string, number]>): string {
  // Byte order, as Rust sorts `&str`: compare the UTF-8, not UTF-16 units.
  const pairs = [...cards].map(([id, seq]) => [utf8.encode(id), seq] as const);
  pairs.sort(([a, x], [b, y]) => {
    const n = Math.min(a.length, b.length);
    for (let i = 0; i < n; i++) if (a[i] !== b[i]) return a[i] - b[i];
    return a.length !== b.length ? a.length - b.length : x - y;
  });
  let hash = FNV_OFFSET;
  const feed = (bytes: Uint8Array) => {
    for (const b of [...bytes, 0]) {
      hash ^= BigInt(b);
      hash = (hash * FNV_PRIME) & U64;
    }
  };
  for (const [id, seq] of pairs) {
    feed(id);
    feed(utf8.encode(String(seq)));
  }
  return hash.toString(16).padStart(16, "0");
}

/** The digest of the cards `copy` holds, as the desktop computes it. */
export function digestOf(copy: BoardCopy): string {
  const seqs: [string, number][] = [];
  for (const c of Object.values(copy.free))
    seqs.push([c.id, c.touched_seq ?? 0]);
  for (const c of Object.values(copy.runCards))
    seqs.push([c.id, c.touched_seq ?? 0]);
  return boardDigest(seqs);
}
