import type { KanbanBoard, KanbanBoardChanges } from "@/lib/hylla";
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

  it("keeps who is on the board the same object while an answer resends it unchanged", () => {
    const people = () => ({
      participants: ["planner", "developer"],
      sessions: ["planner"],
      aliases: { plan: "planner" },
    });
    const first = applyChanges(null, { ...real, people: people() });
    // A whole answer replaces the copy, and still keeps what did not change.
    const again = applyChanges(first, { ...real, people: people() });
    expect(boardOf(again).aliases).toBe(boardOf(first).aliases);
    const changed = applyChanges(again, {
      ...real,
      people: { ...people(), aliases: { plan: "planner", dev: "developer" } },
    });
    expect(boardOf(changed).aliases).toEqual({
      plan: "planner",
      dev: "developer",
    });
    expect(boardOf(changed).participants).toBe(boardOf(first).participants);
  });

  it("keeps the default recipients the same object while an answer resends them unchanged", () => {
    const first = applyChanges(null, {
      ...real,
      recipients_default: ["lead", "planner"],
    });
    const again = applyChanges(first, {
      ...real,
      recipients_default: ["lead", "planner"],
    });
    expect(boardOf(again).recipients_default).toBe(
      boardOf(first).recipients_default,
    );
    const changed = applyChanges(again, {
      ...real,
      recipients_default: ["lead"],
    });
    expect(boardOf(changed).recipients_default).toEqual(["lead"]);
  });

  // Card phone-board-redraws-everything-slow-2026-11-12: a card the answer
  // left alone is the same object, so the board draws only what changed.
  it("keeps each card the changes left alone, and makes only the changed one anew", () => {
    const first = applyChanges(null, real);
    const before = boardOf(first);
    expect(before.free_cards.length).toBeGreaterThan(1);
    const [changed, ...rest] = before.free_cards;
    const next = applyChanges(first, {
      ...real,
      since: first.at,
      at: first.at + 1,
      cards: [],
      free_cards: [{ ...first.free[changed.id], title: "Changed" }],
      columns: null,
      orders: {},
    });
    const after = boardOf(next);
    const byId = new Map(after.free_cards.map((c) => [c.id, c]));
    expect(byId.get(changed.id)).not.toBe(changed);
    expect(byId.get(changed.id)?.title).toBe("Changed");
    for (const card of rest) expect(byId.get(card.id)).toBe(card);
    for (const card of before.cards)
      expect(after.cards.find((c) => c.id === card.id)).toBe(card);
  });

  it("makes anew only the cards whose place in their column moved", () => {
    const first = applyChanges(null, real);
    const before = boardOf(first);
    const column = Object.keys(first.orders).find(
      (c) => (first.orders[c]?.length ?? 0) > 2,
    );
    expect(column).toBeDefined();
    const order = first.orders[column as string];
    // The first two swap places; the rest keep theirs.
    const swapped = [order[1], order[0], ...order.slice(2)];
    const after = boardOf(
      applyChanges(first, {
        ...real,
        since: first.at,
        at: first.at + 1,
        cards: [],
        free_cards: [],
        columns: null,
        orders: { [column as string]: swapped },
      }),
    );
    const was = new Map(
      [...before.free_cards, ...before.cards].map((c) => [c.id, c]),
    );
    for (const card of [...after.free_cards, ...after.cards]) {
      if (card.id === order[0] || card.id === order[1]) {
        expect(card).not.toBe(was.get(card.id));
        expect(card.position).toBe(swapped.indexOf(card.id));
      } else expect(card).toBe(was.get(card.id));
    }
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

  it("is FNV-1a 64 over every id and seq, for a large board of any ids", () => {
    // FNV-1a 64 written plainly with BigInt, the definition the desktop's
    // digest follows; the shipped one works in 32-bit halves for speed.
    const plain = (pairs: [string, number][]): string => {
      const utf8 = new TextEncoder();
      const sorted = pairs
        .map(([id, seq]) => [utf8.encode(id), seq] as const)
        .sort(([a, x], [b, y]) => {
          const n = Math.min(a.length, b.length);
          for (let i = 0; i < n; i++) if (a[i] !== b[i]) return a[i] - b[i];
          return a.length !== b.length ? a.length - b.length : x - y;
        });
      let h = 0xcbf29ce484222325n;
      const feed = (bytes: Uint8Array) => {
        for (const b of [...bytes, 0]) {
          h ^= BigInt(b);
          h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
        }
      };
      for (const [id, seq] of sorted) {
        feed(id);
        feed(utf8.encode(String(seq)));
      }
      return h.toString(16).padStart(16, "0");
    };
    const pairs: [string, number][] = Array.from({ length: 3000 }, (_, i) => [
      `hylla.work@main/card/${i % 7 === 0 ? "ünïcode-\u{1F600}-" : ""}k${i * 7919}`,
      (i * 2654435761) % 4294967296,
    ]);
    for (let n = 0; n <= pairs.length; n += 250)
      expect(boardDigest(pairs.slice(0, n))).toBe(plain(pairs.slice(0, n)));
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
