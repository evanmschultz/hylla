// @vitest-environment jsdom

import type { KanbanCardGraph } from "@/lib/hylla";
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import {
  EMPTY_WORDS,
  LOADING_WORDS,
  MISSING_WORDS,
  NO_CARD_WORDS,
  type ReadCardGraph,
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
};

function graphOf(...ids: string[]): KanbanCardGraph {
  return {
    cards: ids.map((id) => ({
      id,
      key: id,
      title: id,
      column: "Ready",
      archived: false,
    })),
    edges: [],
    waits_on_focus: "not_read",
    left_out: NONE_LEFT,
  };
}

/**
 * A hand-written fake of the client's read: it records each card asked for
 * and answers only when the test says so.
 */
function fakeRead() {
  const asked: string[] = [];
  const pending = new Map<
    string,
    { ok: (g: KanbanCardGraph | null) => void; fail: (e: unknown) => void }
  >();
  const read: ReadCardGraph = (cardId) => {
    asked.push(cardId);
    return new Promise((ok, fail) => pending.set(cardId, { ok, fail }));
  };
  const answer = async (cardId: string, g: KanbanCardGraph | null) => {
    await act(async () => pending.get(cardId)?.ok(g));
  };
  const refuse = async (cardId: string, e: unknown) => {
    await act(async () => pending.get(cardId)?.fail(e));
  };
  return { read, asked, answer, refuse };
}

describe("useBoardFlow", () => {
  it("says each state of one read in words", async () => {
    const cases: {
      name: string;
      settle: (f: ReturnType<typeof fakeRead>) => Promise<void>;
      state: string;
      words?: string;
    }[] = [
      {
        name: "no card",
        settle: (f) => f.answer("a", null),
        state: "missing",
        words: MISSING_WORDS,
      },
      {
        name: "no cards in the read",
        settle: (f) => f.answer("a", graphOf()),
        state: "empty",
        words: EMPTY_WORDS,
      },
      {
        name: "a failed read",
        settle: (f) => f.refuse("a", new Error("the desktop is gone")),
        state: "error",
        words: "Could not read the card's ties: the desktop is gone",
      },
      {
        name: "a graph",
        settle: (f) => f.answer("a", graphOf("a", "b")),
        state: "ready",
      },
    ];
    for (const c of cases) {
      const f = fakeRead();
      const { result } = renderHook(() => useBoardFlow(f.read, "a"));
      expect(result.current, c.name).toEqual({
        state: "loading",
        words: LOADING_WORDS,
      });
      await c.settle(f);
      expect(result.current.state, c.name).toBe(c.state);
      if (c.words !== undefined && "words" in result.current)
        expect(result.current.words, c.name).toBe(c.words);
      expect(f.asked, c.name).toEqual(["a"]);
    }
  });

  it("reads nothing when no card is named", () => {
    const f = fakeRead();
    const { result } = renderHook(() => useBoardFlow(f.read, null));
    expect(result.current).toEqual({ state: "none", words: NO_CARD_WORDS });
    expect(f.asked).toEqual([]);
  });

  it("reads once per card, and ignores an older card's late answer", async () => {
    const f = fakeRead();
    const { result, rerender } = renderHook(
      ({ id }: { id: string }) => useBoardFlow(f.read, id),
      { initialProps: { id: "a" } },
    );
    await f.answer("a", graphOf("a"));
    rerender({ id: "a" });
    expect(f.asked).toEqual(["a"]);

    rerender({ id: "b" });
    expect(result.current.state).toBe("loading");
    await f.answer("b", graphOf("b", "c"));
    await f.answer("a", graphOf("a"));
    const now = result.current;
    expect(now.state).toBe("ready");
    if (now.state === "ready")
      expect(now.input.nodes.map((n) => n.id)).toEqual(["b", "c"]);
    expect(f.asked).toEqual(["a", "b"]);
  });
});
