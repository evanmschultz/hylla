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
  WHOLE_READ,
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

  it("reads one at a time, and once more after it when the board changed meanwhile", async () => {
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

    // Three changes while one read runs: no read starts beside it, the last
    // graph stays shown, and its answer is shown when it comes.
    rerender({ version: 2 });
    rerender({ version: 3 });
    rerender({ version: 4 });
    expect(f.asked).toEqual(["board", "board"]);
    expect(ids(result.current)).toEqual(["a"]);
    await f.answer("board", boardOf("a", "b"));
    expect(ids(result.current)).toEqual(["a", "b"]);

    // Then exactly one more read, for all three changes.
    expect(f.asked).toEqual(["board", "board", "board"]);
    await f.answer("board", boardOf("a", "b", "c"));
    expect(ids(result.current)).toEqual(["a", "b", "c"]);
    expect(f.asked).toEqual(["board", "board", "board"]);
  });

  it("waits for the read on its way before it reads another graph, and shows only the newest graph", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ id }: { id: string }) => useBoardFlow(f.of(id), CARD_FLOW_WORDS),
      { initialProps: { id: "a" } },
    );
    rerender({ id: "b" });
    rerender({ id: "c" });
    expect(f.asked).toEqual(["a"]);
    await f.answer("a", graphOf("a"));
    expect(result.current.state).toBe("loading");
    expect(f.asked).toEqual(["a", "c"]);
    await f.answer("c", graphOf("c"));
    expect(ids(result.current)).toEqual(["c"]);
  });

  it("keeps the last graph drawn when a later read fails, and says the failure beside it", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ version }: { version: number }) =>
        useBoardFlow(f.of("board"), BOARD_FLOW_WORDS, version),
      { initialProps: { version: 1 } },
    );
    await f.answer("board", boardOf("a"));
    expect(result.current.state === "ready" && result.current.error).toBe(null);

    rerender({ version: 2 });
    await f.refuse("board", new Error("the link dropped"));
    expect(ids(result.current)).toEqual(["a"]);
    expect(result.current.state === "ready" && result.current.error).toBe(
      "Could not read the board's cards and ties: the link dropped — the last graph read stays shown.",
    );

    // The next read that lands clears it.
    rerender({ version: 3 });
    await f.answer("board", boardOf("d"));
    expect(ids(result.current)).toEqual(["d"]);
    expect(result.current.state === "ready" && result.current.error).toBe(null);
  });

  it("shows only the cards it is told to keep, and says how many it leaves out", async () => {
    const f = fakeReads();
    const label = (id: string) => (id === "Ready" ? "Ready to start" : id);
    const { result, rerender } = renderHook(
      ({ keep }: { keep: ReadonlySet<string> | null }) =>
        useBoardFlow(f.of("board"), BOARD_FLOW_WORDS, 1, {
          keep,
          columnLabel: label,
        }),
      {
        initialProps: {
          keep: new Set(["a", "c"]) as ReadonlySet<string> | null,
        },
      },
    );
    await f.answer("board", {
      ...boardOf("a", "b", "c"),
      edges: [
        { from: "b", to: "a", kind: "parent" },
        { from: "c", to: "a", kind: "link" },
      ],
    });
    const first = result.current;
    if (first.state !== "ready") throw new Error(first.state);
    expect(ids(first)).toEqual(["a", "c"]);
    expect(first.input.edges.map((e) => e.id)).toEqual(["link:c->a"]);
    expect(first.input.nodes[0].detail).toBe("Ready to start");
    expect(first.leftOut).toEqual([
      "1 card the board's search and filters leave out.",
    ]);

    // The same cards kept again, in a new set, map nothing again.
    rerender({ keep: new Set(["c", "a"]) });
    expect(result.current.state === "ready" && result.current.input).toBe(
      first.input,
    );

    // A narrower set maps the same read again, with no new read.
    rerender({ keep: new Set(["b"]) });
    expect(ids(result.current)).toEqual(["b"]);
    rerender({ keep: new Set() });
    expect(result.current).toEqual({
      state: "empty",
      words: `${EMPTY_WORDS} 3 cards the board's search and filters leave out.`,
    });
    rerender({ keep: null });
    expect(ids(result.current)).toEqual(["a", "b", "c"]);
    expect(f.asked).toEqual(["board"]);
  });

  it("maps nothing again for a kept card the graph does not hold yet, and once when the graph that holds it lands", async () => {
    const f = fakeReads();
    const inputs: unknown[] = [];
    const { result, rerender } = renderHook(
      ({
        version,
        keep,
        label,
      }: {
        version: number;
        keep: ReadonlySet<string>;
        label: (id: string) => string;
      }) => {
        const state = useBoardFlow(f.of("board"), BOARD_FLOW_WORDS, version, {
          keep,
          columnLabel: label,
        });
        if (state.state === "ready" && !inputs.includes(state.input))
          inputs.push(state.input);
        return state;
      },
      {
        initialProps: {
          version: 1,
          keep: new Set(["a", "c"]) as ReadonlySet<string>,
          label: (id: string) => id,
        },
      },
    );
    await f.answer("board", boardOf("a", "b", "c"));
    const first = result.current;
    if (first.state !== "ready") throw new Error(first.state);
    expect(inputs).toHaveLength(1);

    // The board read names a new card before the graph read answers.
    rerender({ version: 2, keep: new Set(["a", "c", "n"]), label: (id) => id });
    expect(result.current.state === "ready" && result.current.input).toBe(
      first.input,
    );
    expect(inputs).toHaveLength(1);

    // A new label function that says the kept cards' columns the same way.
    rerender({
      version: 2,
      keep: new Set(["a", "c", "n"]),
      label: (id) => `${id}`,
    });
    expect(inputs).toHaveLength(1);

    await f.answer("board", boardOf("a", "b", "c", "n"));
    expect(ids(result.current)).toEqual(["a", "c", "n"]);
    expect(inputs).toHaveLength(2);
  });

  it("keeps the same input when a read answers the same graph again", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ version }: { version: number }) =>
        useBoardFlow(f.of("board"), BOARD_FLOW_WORDS, version),
      { initialProps: { version: 1 } },
    );
    await f.answer("board", boardOf("a", "b"));
    const first = result.current;
    if (first.state !== "ready") throw new Error(first.state);

    rerender({ version: 2 });
    await f.answer("board", boardOf("a", "b"));
    expect(result.current.state === "ready" && result.current.input).toBe(
      first.input,
    );

    rerender({ version: 3 });
    await f.answer("board", boardOf("a", "b", "c"));
    expect(ids(result.current)).toEqual(["a", "b", "c"]);
  });

  it("maps again for a new column label function, and not for the same one", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ label }: { label: (id: string) => string }) =>
        useBoardFlow(f.of("board"), BOARD_FLOW_WORDS, 1, {
          keep: null,
          columnLabel: label,
        }),
      { initialProps: { label: (id: string) => id } },
    );
    await f.answer("board", boardOf("a"));
    const first = result.current;
    if (first.state !== "ready") throw new Error(first.state);
    const stable = (id: string) => `Column ${id}`;
    rerender({ label: stable });
    const second = result.current;
    if (second.state !== "ready") throw new Error(second.state);
    expect(second.input.nodes[0].detail).toBe("Column Ready");
    rerender({ label: stable });
    expect(result.current.state === "ready" && result.current.input).toBe(
      second.input,
    );
  });

  it("while hidden reads nothing and maps nothing; shown again, it reads once if the board moved", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({
        version,
        hidden,
        keep,
      }: {
        version: number;
        hidden: boolean;
        keep: ReadonlySet<string> | null;
      }) =>
        useBoardFlow(
          f.of("board"),
          BOARD_FLOW_WORDS,
          version,
          { ...WHOLE_READ, keep },
          hidden,
        ),
      {
        initialProps: {
          version: 1,
          hidden: false,
          keep: null as ReadonlySet<string> | null,
        },
      },
    );
    await f.answer("board", boardOf("a", "b"));
    const first = result.current;
    if (first.state !== "ready") throw new Error(first.state);

    rerender({ version: 1, hidden: true, keep: null });
    rerender({ version: 2, hidden: true, keep: null });
    rerender({ version: 3, hidden: true, keep: new Set(["a"]) });
    expect(f.asked).toEqual(["board"]);
    expect(result.current.state === "ready" && result.current.input).toBe(
      first.input,
    );

    rerender({ version: 3, hidden: false, keep: new Set(["a"]) });
    expect(f.asked).toEqual(["board", "board"]);
    expect(ids(result.current)).toEqual(["a"]);
    await f.answer("board", boardOf("a", "b", "c"));
    expect(ids(result.current)).toEqual(["a"]);

    // Hidden and shown again with no board change: no read.
    rerender({ version: 3, hidden: true, keep: new Set(["a"]) });
    rerender({ version: 3, hidden: false, keep: new Set(["a"]) });
    expect(f.asked).toEqual(["board", "board"]);
  });

  it("a read that lands while hidden shows only once the view shows again, with no read more", async () => {
    const f = fakeReads();
    const { result, rerender } = renderHook(
      ({ version, hidden }: { version: number; hidden: boolean }) =>
        useBoardFlow(
          f.of("board"),
          BOARD_FLOW_WORDS,
          version,
          WHOLE_READ,
          hidden,
        ),
      { initialProps: { version: 1, hidden: false } },
    );
    await f.answer("board", boardOf("a"));
    rerender({ version: 2, hidden: false });
    rerender({ version: 2, hidden: true });
    await f.answer("board", boardOf("a", "b"));
    expect(ids(result.current)).toEqual(["a"]);

    rerender({ version: 2, hidden: false });
    expect(ids(result.current)).toEqual(["a", "b"]);
    expect(f.asked).toEqual(["board", "board"]);
  });
});
