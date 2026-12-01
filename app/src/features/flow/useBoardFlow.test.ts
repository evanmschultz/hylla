// @vitest-environment jsdom

import type { KanbanBoardGraph, KanbanCardGraph } from "@/lib/hylla";
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { FlowRead } from "./fromBoard";
import {
  BOARD_FLOW_WORDS,
  type BoardFlowState,
  CARD_FLOW_WORDS,
  EMPTY_WORDS,
  type FlowReadWords,
  MISSING_WORDS,
  type ReadFlowGraph,
  useBoardFlow,
} from "./useBoardFlow";

const NONE_LEFT = {
  cards: 0,
  not_shown: 0,
  ties_unread: false,
  links_elsewhere: 0,
  waits_elsewhere: 0,
  waits_out_of_sight: 0,
  duties_unreadable: 0,
  archived: 0,
  ties: 0,
};

function cardsOf(ids: string[]) {
  return ids.map((id) => ({
    id,
    key: id,
    title: id,
    column: "Ready",
    archived: false,
  }));
}

function graphOf(...ids: string[]): KanbanCardGraph {
  return {
    cards: cardsOf(ids),
    edges: [],
    waits_on_focus: "not_read",
    left_out: NONE_LEFT,
  };
}

function boardOf(...ids: string[]): KanbanBoardGraph {
  return { cards: cardsOf(ids), edges: [], left_out: NONE_LEFT };
}

/**
 * A hand-written fake of the client's reads: one read function per name,
 * the same function each time it is asked for, recording each read made and
 * answering only when the test says so, the oldest read of a name first
 * unless the test names which.
 */
function fakeReads() {
  const asked: string[] = [];
  const reads = new Map<string, ReadFlowGraph>();
  const pending: {
    name: string;
    ok: (g: FlowRead | null) => void;
    fail: (e: unknown) => void;
  }[] = [];
  const of = (name: string): ReadFlowGraph => {
    let read = reads.get(name);
    if (read === undefined) {
      read = () => {
        asked.push(name);
        return new Promise((ok, fail) => pending.push({ name, ok, fail }));
      };
      reads.set(name, read);
    }
    return read;
  };
  const take = (name: string, nth = 0) => {
    const k = pending.filter((p) => p.name === name)[nth];
    pending.splice(pending.indexOf(k), 1);
    return k;
  };
  const answer = async (name: string, g: FlowRead | null, nth = 0) => {
    const p = take(name, nth);
    await act(async () => p.ok(g));
  };
  const refuse = async (name: string, e: unknown) => {
    const p = take(name);
    await act(async () => p.fail(e));
  };
  return { of, asked, answer, refuse };
}

const ids = (s: BoardFlowState) =>
  s.state === "ready" ? s.input.nodes.map((n) => n.id) : s.state;

describe("useBoardFlow", () => {
  it("says each state of one read in words, for a card and for the board", async () => {
    const cases: {
      name: string;
      words: FlowReadWords;
      settle: (f: ReturnType<typeof fakeReads>) => Promise<void>;
      state: string;
      said?: string;
    }[] = [
      {
        name: "no card",
        words: CARD_FLOW_WORDS,
        settle: (f) => f.answer("a", null),
        state: "missing",
        said: MISSING_WORDS,
      },
      {
        name: "no cards in a card read",
        words: CARD_FLOW_WORDS,
        settle: (f) => f.answer("a", graphOf()),
        state: "empty",
        said: EMPTY_WORDS,
      },
      {
        name: "an empty board",
        words: BOARD_FLOW_WORDS,
        settle: (f) => f.answer("a", boardOf()),
        state: "empty",
        said: EMPTY_WORDS,
      },
      {
        name: "a failed card read",
        words: CARD_FLOW_WORDS,
        settle: (f) => f.refuse("a", new Error("the desktop is gone")),
        state: "error",
        said: "Could not read the card's ties: the desktop is gone",
      },
      {
        name: "a failed board read",
        words: BOARD_FLOW_WORDS,
        settle: (f) => f.refuse("a", new Error("the desktop is gone")),
        state: "error",
        said: "Could not read the board's cards and ties: the desktop is gone",
      },
      {
        name: "a card's graph",
        words: CARD_FLOW_WORDS,
        settle: (f) => f.answer("a", graphOf("a", "b")),
        state: "ready",
      },
      {
        name: "the board's graph",
        words: BOARD_FLOW_WORDS,
        settle: (f) => f.answer("a", boardOf("a", "b")),
        state: "ready",
      },
    ];
    for (const c of cases) {
      const f = fakeReads();
      const { result } = renderHook(() => useBoardFlow(f.of("a"), c.words));
      expect(result.current, c.name).toEqual({
        state: "loading",
        words: c.words.loading,
      });
      await c.settle(f);
      expect(result.current.state, c.name).toBe(c.state);
      if (c.said !== undefined && "words" in result.current)
        expect(result.current.words, c.name).toBe(c.said);
      expect(f.asked, c.name).toEqual(["a"]);
    }
  });

  it("reads nothing when there is nothing to read", () => {
    for (const words of [CARD_FLOW_WORDS, BOARD_FLOW_WORDS]) {
      const { result } = renderHook(() => useBoardFlow(null, words));
      expect(result.current, words.none).toEqual({
        state: "none",
        words: words.none,
      });
    }
  });

  it("reads once per read, and ignores an older read's late answer", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ id }: { id: string }) => useBoardFlow(f.of(id), CARD_FLOW_WORDS),
      { initialProps: { id: "a" } },
    );
    await f.answer("a", graphOf("a"));
    rerender({ id: "a" });
    expect(f.asked).toEqual(["a"]);

    rerender({ id: "b" });
    expect(result.current.state).toBe("loading");
    await f.answer("b", graphOf("b", "c"));
    expect(ids(result.current)).toEqual(["b", "c"]);
    expect(f.asked).toEqual(["a", "b"]);
  });

  it("reads again each time the board changes, keeps the last graph shown meanwhile, and ignores a stale answer", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ version }: { version: number }) =>
        useBoardFlow(f.of("board"), BOARD_FLOW_WORDS, version),
      { initialProps: { version: 1 } },
    );
    await f.answer("board", boardOf("a"));
    expect(ids(result.current)).toEqual(["a"]);

    // The same version is the same board: no read.
    rerender({ version: 1 });
    expect(f.asked).toEqual(["board"]);

    // Two changes before either read answers: the older read is stale.
    rerender({ version: 2 });
    rerender({ version: 3 });
    expect(f.asked).toEqual(["board", "board", "board"]);
    expect(ids(result.current)).toEqual(["a"]);
    await f.answer("board", boardOf("a", "b", "c"), 1);
    expect(ids(result.current)).toEqual(["a", "b", "c"]);
    await f.answer("board", boardOf("a", "b"), 0);
    expect(ids(result.current)).toEqual(["a", "b", "c"]);

    // A failed read says so; the next change that reads clears it.
    rerender({ version: 4 });
    await f.refuse("board", new Error("the link dropped"));
    expect(result.current).toEqual({
      state: "error",
      words: "Could not read the board's cards and ties: the link dropped",
    });
    rerender({ version: 5 });
    await f.answer("board", boardOf("d"));
    expect(ids(result.current)).toEqual(["d"]);
  });
});
