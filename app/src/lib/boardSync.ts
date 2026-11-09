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
  KanbanBoardHeader,
  KanbanBoardHeaders,
  KanbanBoardHeaderCursor,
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
  /** Raw graph headers; settings overlays never change these. */
  headers?: Record<string, KanbanBoardHeader>;
  headerCursor?: KanbanBoardHeaderCursor;
  headerReply?: KanbanBoardHeaders;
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

/** Merge graph deltas by the server cursor, then replace the settings overlay. */
export function applyHeaders(
  copy: BoardCopy | null,
  reply: KanbanBoardHeaders,
): BoardCopy {
  if (!reply.reset && copy?.headerCursor?.store_id !== reply.cursor.store_id)
    throw new Error("Board header delta does not belong to the held store.");
  const headers = { ...(reply.reset ? {} : (copy?.headers ?? {})) };
  for (const id of reply.removed) delete headers[id];
  for (const header of reply.headers) headers[header.id] = header;
  const shown = new Map(Object.values(headers).map((h) => [h.id, { ...h }]));
  for (const overlay of reply.settings_overlay) {
    const h = shown.get(overlay.id);
    if (h === undefined) continue;
    h.open_question_count = Math.max(
      0,
      h.open_question_count - overlay.answered_question_count,
    );
    if (h.run_id === null && !h.archived && overlay.column !== null)
      h.column = overlay.column;
  }
  const orders: Record<string, string[]> = {};
  const groups = new Map<string, KanbanBoardHeader[]>();
  for (const h of shown.values()) {
    if (h.archived) continue;
    const column = h.column ?? "";
    const group = groups.get(column) ?? [];
    group.push(h);
    groups.set(column, group);
  }
  const byId = (a: KanbanBoardHeader, b: KanbanBoardHeader) =>
    a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
  for (const [column, group] of groups) {
    const sorted: KanbanBoardHeader[] = [];
    for (const pinned of [true, false]) {
      const cards = group.filter((h) => h.pinned === pinned);
      const manual = cards.filter(
        (h) =>
          h.manual_order_key !== null &&
          h.manual_order_seq !== null &&
          h.activity_seq <= h.manual_order_seq,
      );
      const kept = new Set(manual.map((h) => h.id));
      const ordered = cards
        .filter((h) => !kept.has(h.id))
        .sort((a, b) => b.activity_seq - a.activity_seq || byId(a, b));
      manual.sort(
        (a, b) => a.manual_order_key! - b.manual_order_key! || byId(a, b),
      );
      for (const h of manual)
        ordered.splice(Math.min(h.manual_order_key!, ordered.length), 0, h);
      sorted.push(...ordered);
    }
    orders[column] = sorted.map((h) => h.id);
  }
  // Each move inserts at the top, in the server's BTreeSet order.
  for (const overlay of reply.settings_overlay) {
    const h = shown.get(overlay.id);
    const raw = headers[overlay.id];
    if (
      h === undefined ||
      raw === undefined ||
      h.archived ||
      h.run_id !== null ||
      overlay.column === null ||
      raw.column === overlay.column
    )
      continue;
    const order = orders[overlay.column] ?? [];
    const without = order.filter((id) => id !== h.id);
    const first = h.pinned
      ? 0
      : without.findIndex((id) => !shown.get(id)?.pinned);
    without.splice(first < 0 ? without.length : first, 0, h.id);
    orders[overlay.column] = without;
  }
  const free: Record<string, KanbanFreeCard> = {};
  const runCards: Record<string, KanbanCard> = {};
  for (const h of shown.values()) {
    const common = {
      id: h.id,
      column: h.column ?? "",
      author: h.author,
      created_seq: h.created_seq,
      topped_seq: h.topped_seq,
      updated_seq: h.updated_seq,
      touched_seq: h.touched_seq,
      position: h.archived
        ? null
        : (orders[h.column ?? ""]?.indexOf(h.id) ?? null),
      comments: [],
      questions: [],
      outcomes: [],
      thread_held: false,
      header_only: true,
      header: h,
    };
    if (h.run_id === null)
      free[h.id] = {
        ...common,
        title: h.title ?? h.id,
        branch: null,
        body: "",
        version: h.version,
        pinned: h.pinned,
        kind: h.kind,
        colour: h.colour,
        archived: h.archived,
        ...(h.parent === null ? {} : { parent: h.parent }),
      };
    else if (!h.archived)
      runCards[h.id] = {
        ...common,
        run_id: h.run_id,
        step_key: h.step_key ?? h.id,
      };
  }
  return {
    headers,
    headerCursor: reply.cursor,
    headerReply: reply,
    storeId: reply.cursor.store_id,
    at: reply.at,
    held: {},
    person: reply.person,
    free,
    runCards,
    columns: reply.columns,
    orders,
    runs: reply.runs ?? (reply.reset ? [] : (copy?.runs ?? [])),
    recipients: reply.recipients_default,
    looks: reply.looks,
    people: reply.people,
    archivedCount: Object.values(headers).filter((h) => h.archived).length,
    digest: "",
  };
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
    .filter((c) => !c.archived)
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
    archived_cards: Object.values(copy.free).filter((c) => c.archived === true),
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
