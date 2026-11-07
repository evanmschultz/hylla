import type {
  KanbanBoard,
  KanbanBoardChanges,
  KanbanReceipt,
} from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import vectors from "./board-sync-vectors.json";
import { applyChanges, boardDigest, boardOf, digestOf } from "./boardSync";
import { wholeChanges } from "./boardSync.test-support";

describe("the test desktop's board answers", () => {
  // `board-sync-vectors.json` is the real desktop's whole board and its first
  // changes answer over one real work.db (`board_sync_tests.rs`,
  // `the_test_desktops_whole_answer_is_held_to_the_real_one`).
  const board = vectors.board as unknown as KanbanBoard;
  const real = vectors.changes as unknown as KanbanBoardChanges;

  it("answers a board whole exactly as the desktop does", () => {
    const stood = wholeChanges(board, real.store_id);
    // The stand-in counts its own asks and has no declaration fingerprints.
    const { at: _a, held: _h, ...want } = real;
    const { at: _b, held: stoodHeld, ...got } = stood;
    expect(got).toEqual(want);
    expect(stoodHeld).toEqual({
      metadata_revision: 0,
      receipt_items: real.held.receipt_items,
    });
  });

  it("returns per-card completeness hints unchanged for the next poll", () => {
    const held = {
      ...real.held,
      receipt_cards: { "server-card": "public-identity-digest" },
    };
    const copy = applyChanges(null, { ...real, held });
    expect(copy.held.receipt_cards).toEqual(held.receipt_cards);
    const next = applyChanges(copy, {
      ...real,
      since: copy.at,
      cards: [],
      free_cards: [],
      receipt_metadata: undefined,
      held,
    });
    expect(next.held).toEqual(held);
  });

  it("merges receipt replacements for every item kind and prunes removed cards", () => {
    const receipt: KanbanReceipt = {
      to: "developer",
      stage: "received",
      at: "2026-11-06T00:00:00Z",
    };
    const first = applyChanges(null, real);
    const patch = (
      copy: typeof first,
      metadata: KanbanBoardChanges["receipt_metadata"],
    ) =>
      applyChanges(copy, {
        ...real,
        since: copy.at,
        cards: [],
        free_cards: [],
        receipt_metadata: metadata,
      });
    const itemIds = Object.keys(real.receipt_metadata ?? {});
    expect(itemIds.some((id) => id.includes("/answer/"))).toBe(true);
    expect(itemIds.some((id) => id.includes("/question/"))).toBe(true);
    expect(itemIds.some((id) => id.includes("/outcome/"))).toBe(true);
    const marked = patch(
      first,
      Object.fromEntries(itemIds.map((id) => [id, [receipt]])),
    );
    const clearedId = itemIds[0];
    const cleared = patch(marked, { [clearedId]: [] });
    for (const id of itemIds) {
      expect(cleared.receiptMetadata?.[id]).toEqual(
        id === clearedId ? [] : [receipt],
      );
    }
    const cards = [
      ...Object.values(cleared.free),
      ...Object.values(cleared.runCards),
    ];
    for (const card of cards) {
      for (const entry of [
        ...("run_id" in card ? [] : [card]),
        ...card.comments,
        ...card.outcomes,
        ...card.questions.flatMap((question) => [
          question,
          ...question.answers,
        ]),
      ]) {
        expect(entry.receipts).toEqual(entry.id === clearedId ? [] : [receipt]);
      }
    }
    const empty = applyChanges(cleared, {
      ...real,
      since: cleared.at,
      cards: [],
      free_cards: [],
      receipt_metadata: null,
      removed: cards.map((card) => card.id),
    });
    expect(empty.receiptMetadata).toEqual({});
  });

  it("lets the production reader match the desktop's digest", () => {
    const copy = applyChanges(null, real);
    expect(digestOf(copy)).toBe(real.ids_digest);
  });

  it("keeps who the pickers offer across answers that do not resend it", () => {
    const people = {
      participants: ["planner", "developer"],
      sessions: ["planner"],
      aliases: { plan: "planner" },
    };
    const first = applyChanges(null, { ...real, people });
    const quiet = applyChanges(first, {
      ...real,
      since: first.at,
      at: first.at + 1,
      cards: [],
      free_cards: [],
      people: null,
    });
    const shown = boardOf(quiet);
    expect([shown.participants, shown.sessions, shown.aliases]).toEqual([
      people.participants,
      people.sessions,
      people.aliases,
    ]);
    // A copy saved without them shows none until the desktop sends them.
    const { people: _p, ...older } = quiet;
    expect(boardOf(older).participants).toBeUndefined();
  });
});

describe("the board digest", () => {
  // The vector the desktop pins (`board_sync_tests.rs`,
  // `the_board_digest_is_pinned_and_order_free`): equal digests on both sides
  // are what "the copy matches the desktop" means.
  it("is the desktop's own, byte for byte, whatever order the cards come in", () => {
    expect(boardDigest([])).toBe("cbf29ce484222325");
    const pinned = boardDigest([
      ["work:card/b", 7],
      ["work:card/a", 12],
    ]);
    expect(pinned).toBe("839b32a2c69d4898");
    expect(
      boardDigest([
        ["work:card/a", 12],
        ["work:card/b", 7],
      ]),
    ).toBe(pinned);
    expect(
      boardDigest([
        ["work:card/a", 12],
        ["work:card/b", 8],
      ]),
    ).not.toBe(pinned);
  });

  it("orders ids by their UTF-8 bytes, as Rust orders a str", () => {
    // By bytes U+FF21 (EF BC A1) comes before U+1F600 (F0 ...); by UTF-16
    // units it comes after (FF21 > D83D). The value is the byte order's.
    expect(
      boardDigest([
        ["\u{1F600}", 1],
        ["Ａ", 1],
      ]),
    ).toBe("09db0b1deedc078c");
  });
});
