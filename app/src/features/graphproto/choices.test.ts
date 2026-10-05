// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CHOICE_NOTE, useChoices } from "./choices";

/** A browser store that remembers every write, so a test can say none came. */
function storage() {
  const data = new Map<string, string>();
  return {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: vi.fn((k: string, v: string) => void data.set(k, v)),
    removeItem: (k: string) => void data.delete(k),
    clear: () => data.clear(),
    key: (i: number) => [...data.keys()][i] ?? null,
    get length() {
      return data.size;
    },
  };
}

let local = storage();
let session = storage();
beforeEach(() => {
  local = storage();
  session = storage();
  vi.stubGlobal("localStorage", local);
  vi.stubGlobal("sessionStorage", session);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("useChoices", () => {
  it("records each choice with its node, option and time, in order", () => {
    const when = new Date("2026-10-05T09:30:00.000Z");
    const { result } = renderHook(() => useChoices(() => when));
    act(() => result.current.record("f1", "b"));
    act(() => result.current.record("f1", "t-yes"));
    expect(result.current.choices).toEqual([
      { node: "f1", option: "b", at: "2026-10-05T09:30:00.000Z" },
      { node: "f1", option: "t-yes", at: "2026-10-05T09:30:00.000Z" },
    ]);
  });

  it("keeps a choice in memory only, as the note under Choose says", () => {
    const { result, unmount } = renderHook(() => useChoices());
    act(() => result.current.record("f1", "b"));
    expect(result.current.choices).toHaveLength(1);
    expect(local.setItem).not.toHaveBeenCalled();
    expect(session.setItem).not.toHaveBeenCalled();
    unmount();
    // A fresh mount is a reload: the choice is gone.
    const again = renderHook(() => useChoices());
    expect(again.result.current.choices).toEqual([]);
    expect(CHOICE_NOTE).toMatch(/memory only/);
    expect(CHOICE_NOTE).toMatch(/reload forgets it/);
  });
});
