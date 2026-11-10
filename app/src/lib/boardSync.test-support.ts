/**
 * The app's test desktop for the board's lazy reads. It is held to the real
 * desktop by `board-sync-vectors.json`, which `board_sync_tests.rs` writes
 * from a real `work.db` and `boardSync.test.ts` checks this file against.
 */
import type {
  KanbanBoard,
  KanbanBoardChanges,
  KanbanCard,
  KanbanEntry,
  KanbanFreeCard,
} from "@/lib/hylla";
import { boardDigest } from "./boardSync";

let at = 0;

/** A whole number that differs whenever the card's JSON does. */
function contentSeq(card: unknown): number {
  let hash = 0;
  for (const ch of JSON.stringify(card)) {
    hash = (Math.imul(hash, 31) + ch.charCodeAt(0)) | 0;
  }
  return hash >>> 0;
}

/**
 * A card as the desktop lists it (`withhold_free`/`withhold_run` in
 * `board_sync.rs`): every entry keeps its id, author, files and receipts, and
 * its text waits for `hylla_kanban_card`.
 */
function withheld<T extends KanbanFreeCard | KanbanCard>(card: T): T {
  const entry = (e: KanbanEntry): KanbanEntry => ({
    ...e,
    receipts_unavailable: e.receipts_unavailable ?? false,
    body: "",
  });
  return {
    ...card,
    comments: card.comments.map(entry),
    outcomes: card.outcomes.map(entry),
    questions: card.questions.map((q) => ({
      ...q,
      receipts_unavailable: q.receipts_unavailable ?? false,
      body: "",
      answers: q.answers.map(entry),
    })),
    thread_held: false,
  };
}

/** The `board.sync` a test desktop declares: the shipped cadence. */
export const TEST_BOARD_SYNC = {
  mark_poll_ms: 1000,
  archived_page_bytes: 262144,
  comment_timeout_ms: 60_000,
};

/** Not one of the board's lazy reads: the test's own switch answers it. */
export const NOT_A_BOARD_READ: unique symbol = Symbol("not a board read");

/**
 * A test desktop's answer to the board's lazy reads, from the board it
 * would answer `hylla_kanban_board` with: the changes (always whole), the
 * declared cadence, and one card read whole.
 */
export function answerBoardRead(
  cmd: string,
  args: unknown,
  board: KanbanBoard,
): unknown {
  switch (cmd) {
    case "hylla_kanban_board_since":
      return wholeChanges(board);
    case "hylla_board_sync_settings":
      return TEST_BOARD_SYNC;
    case "hylla_kanban_card": {
      const id = (args as { cardId?: unknown } | undefined)?.cardId;
      return {
        card: board.cards.find((c) => c.id === id) ?? null,
        free_card: board.free_cards.find((c) => c.id === id) ?? null,
      };
    }
    default:
      return NOT_A_BOARD_READ;
  }
}

/**
 * A test desktop's whole-board answer to `kanbanBoardSince`, made from the
 * board it would answer `kanbanBoard` with: every card, every declaration,
 * `since` 0, so a reader replaces what it held with exactly this board. The
 * digest is the one `boardDigest` computes, as the desktop's own is.
 */
export function wholeChanges(
  given: KanbanBoard,
  storeId = "test-store",
): KanbanBoardChanges {
  at += 1;
  // A fixture written before cards carried `touched_seq` still changes it
  // whenever the card changes, as every write on the desktop does.
  const touched = <T extends { touched_seq?: number }>(c: T): T => ({
    ...c,
    touched_seq: c.touched_seq ?? contentSeq(c),
  });
  const board: KanbanBoard = {
    ...given,
    free_cards: given.free_cards
      .map((card) => ({
        ...card,
        receipts_unavailable: card.receipts_unavailable ?? false,
      }))
      .map(touched)
      .map(withheld),
    cards: given.cards.map(touched).map(withheld),
  };
  const orders: Record<string, string[]> = {};
  for (const column of board.columns) {
    const placed = [...board.free_cards, ...board.cards]
      .filter((c) => c.column === column.name && typeof c.position === "number")
      .sort((a, b) => (a.position ?? 0) - (b.position ?? 0))
      .map((c) => c.id);
    orders[column.name] = column.order ?? placed;
  }
  const receiptMetadata = Object.fromEntries(
    [...board.free_cards, ...board.cards]
      .flatMap((card) => [
        { id: card.id, receipts: "run_id" in card ? [] : card.receipts },
        ...card.comments,
        ...card.outcomes,
        ...card.questions.flatMap((question) => [
          question,
          ...question.answers,
        ]),
      ])
      .map((item) => [item.id, item.receipts ?? []]),
  );
  const receiptItems = Object.fromEntries(
    Object.entries(receiptMetadata).map(([id, rows]) => {
      let hash = 0xcbf29ce484222325n;
      for (const row of rows) {
        for (const field of [row.to, row.stage, row.at]) {
          for (const byte of [...new TextEncoder().encode(field), 0]) {
            hash =
              ((hash ^ BigInt(byte)) * 0x100000001b3n) & ((1n << 64n) - 1n);
          }
        }
      }
      return [id, hash.toString(16).padStart(16, "0")];
    }),
  );
  return {
    at,
    since: 0,
    store_id: storeId,
    ids_digest: boardDigest(
      [...board.free_cards, ...board.cards].map((c) => [
        c.id,
        c.touched_seq ?? 0,
      ]),
    ),
    open_count: board.free_cards.length + board.cards.length,
    person: board.person ?? null,
    cards: board.cards,
    free_cards: board.free_cards,
    removed: [],
    archived: [],
    archived_count: board.archived_count ?? 0,
    columns: board.columns.map((c) => ({ ...c, order: [] })),
    orders,
    runs: board.runs,
    recipients_default: board.recipients_default ?? [],
    looks: {
      archived_lane_shown: board.archived_lane_shown ?? false,
      sub_cards_separate: board.sub_cards_separate ?? false,
      card_kinds: board.card_kinds ?? [],
      entry_labels: board.entry_labels ?? [],
      colours: board.colours ?? [],
    },
    people: {
      participants: board.participants ?? [],
      sessions: board.sessions ?? [],
      aliases: board.aliases ?? {},
    },
    receipt_metadata: receiptMetadata,
    held: { metadata_revision: 0, receipt_items: receiptItems },
  };
}
