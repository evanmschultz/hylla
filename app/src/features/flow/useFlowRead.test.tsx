// @vitest-environment jsdom

import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import {
  type FlowMapping,
  type FlowReadWords,
  type FlowState,
  useFlowRead,
} from "./useBoardFlow";

/** An answer that is not a board's: a list of names. */
type Names = readonly string[];

const WORDS: FlowReadWords = {
  none: "Nothing is named.",
  loading: "Reading the names…",
  failed: "Could not read the names",
};

const mapping: FlowMapping<Names> = {
  key: () => "",
  state: (names) =>
    names === null
      ? { state: "missing", words: "No names." }
      : {
          state: "ready",
          input: {
            nodes: names.map((id) => ({ id, label: id })),
            edges: [],
          } as unknown as Extract<FlowState, { state: "ready" }>["input"],
          leftOut: [],
          error: null,
        },
};

function fakeRead() {
  const pending: {
    ok: (n: Names | null) => void;
    fail: (e: unknown) => void;
  }[] = [];
  let asked = 0;
  const read = () => {
    asked += 1;
    return new Promise<Names | null>((ok, fail) => pending.push({ ok, fail }));
  };
  return { read, pending, asked: () => asked };
}

const ids = (s: FlowState) =>
  s.state === "ready"
    ? (s.input.nodes as unknown as { id: string }[]).map((n) => n.id)
    : s.state;

describe("useFlowRead", () => {
  it("reads a non-board answer one at a time, keeps the last graph, and keeps identity for the same JSON", async () => {
    const f = fakeRead();
    const { result, rerender } = renderHook(
      ({ version }: { version: number }) =>
        useFlowRead<Names>(f.read, WORDS, mapping, version, false),
      { initialProps: { version: 1 } },
    );
    expect(result.current).toEqual({ state: "loading", words: WORDS.loading });
    await act(async () => f.pending.shift()?.ok(["x", "y"]));
    expect(ids(result.current)).toEqual(["x", "y"]);
    const first = result.current;

    // A change while a read runs waits; the last graph stays shown.
    rerender({ version: 2 });
    rerender({ version: 3 });
    expect(f.asked()).toBe(2);
    expect(result.current).toBe(first);
    await act(async () => f.pending.shift()?.ok(["x", "y"]));
    // The same JSON keeps the same object, and one more read follows.
    expect(result.current).toBe(first);
    expect(f.asked()).toBe(3);

    // A failed read keeps the graph and says why beside it.
    await act(async () => f.pending.shift()?.fail(new Error("gone")));
    expect(ids(result.current)).toEqual(["x", "y"]);
    expect(result.current.state === "ready" && result.current.error).toBe(
      "Could not read the names: gone — the last graph read stays shown.",
    );
  });

  it("says nothing is named for a null read", () => {
    const { result } = renderHook(() =>
      useFlowRead<Names>(null, WORDS, mapping, 0, false),
    );
    expect(result.current).toEqual({ state: "none", words: WORDS.none });
  });
});
