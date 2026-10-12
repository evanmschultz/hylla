import type { KanbanBoard, KanbanBoardChanges } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import vectors from "./board-sync-vectors.json";
import { applyChanges, boardDigest, digestOf } from "./boardSync";
import { wholeChanges } from "./boardSync.test-support";

describe("the test desktop's board answers", () => {
  // `board-sync-vectors.json` is the real desktop's whole board and its first
  // changes answer over one real work.db (`board_sync_tests.rs`,
  // `the_test_desktops_whole_answer_is_held_to_the_real_one`).
  const board = vectors.board as unknown as KanbanBoard;
  const real = vectors.changes as unknown as KanbanBoardChanges;

  it("answers a board whole exactly as the desktop does", () => {
    const stood = wholeChanges(board, real.store_id);
    // `at` counts the stand-in's own asks; `held` is empty because it answers
    // every ask whole, so a reader of it never holds a fingerprint.
    const { at: _a, held: _h, ...want } = real;
    const { at: _b, held: stoodHeld, ...got } = stood;
    expect(got).toEqual(want);
    expect(stoodHeld).toEqual({});
  });

  it("lets the production reader match the desktop's digest", () => {
    const copy = applyChanges(null, real);
    expect(digestOf(copy)).toBe(real.ids_digest);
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
