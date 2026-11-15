// @vitest-environment jsdom

import { cleanup, renderHook } from "@testing-library/react";
import { useLayoutEffect } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useCommentTo } from "./commentTo";
import type { KeptRecipients } from "./keptRecipients";

// The store as the hook sees it: closed or open, and what it keeps. No
// listener ever tells the hook anything here.
const store = vi.hoisted(() => ({
  paused: true,
  kept: null as { names: string[]; seen: string | null } | null,
}));

vi.mock("@/lib/fieldDraft", () => ({
  fieldPaused: () => store.paused,
  useBoxChanges: () => {},
}));
vi.mock("./keptRecipients", () => ({
  commentToKey: (id: string) => `to:${id}`,
  readKept: (): KeptRecipients | null => (store.paused ? null : store.kept),
  keepRecipients: vi.fn(),
}));

afterEach(() => {
  cleanup();
  store.paused = true;
  store.kept = null;
});

describe("useCommentTo", () => {
  it("shows what the store keeps when it opened between a draw and the listener's start", () => {
    const { result } = renderHook(() => {
      const to = useCommentTo("card");
      // After the draw read the closed store, before any listener could run.
      useLayoutEffect(() => {
        store.paused = false;
        store.kept = { names: ["builder"], seen: null };
      }, []);
      return to;
    });
    expect(result.current[0]).toEqual({ names: ["builder"], seen: null });
  });
});
