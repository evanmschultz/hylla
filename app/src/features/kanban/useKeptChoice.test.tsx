// @vitest-environment jsdom

/**
 * A kept choice whose saved read never answers: the choice turns known at the
 * read's deadline, with the fallback and a said failure, and a late answer
 * does not move the choice afterwards.
 */

import type { AppStore } from "@/lib/appStore";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError } }));

import {
  KEPT_CHOICE_READ_MS,
  type KeptChoice,
  useKnownKeptChoice,
} from "./useKeptChoice";

type Shown = "shown" | "hidden";

const CHOICE: KeptChoice<Shown> = {
  key: "test.choice",
  fallback: "hidden",
  isChoice: (value: unknown): value is Shown =>
    value === "shown" || value === "hidden",
  label: { shown: "Shown", hidden: "Hidden" },
  what: "choice",
};

/** A store whose read answers only when the test says so, if ever. */
function slowStore(): { store: AppStore; answer: (value: unknown) => void } {
  let answer: (value: unknown) => void = () => {};
  const store: AppStore = {
    get: <T,>() =>
      new Promise<T | undefined>((resolve) => {
        answer = (value) => resolve(value as T);
      }),
    set: async () => {},
    delete: async () => false,
    entries: async () => [],
    save: async () => {},
  };
  return { store, answer: (value) => answer(value) };
}

beforeEach(() => {
  vi.useFakeTimers();
  toastError.mockClear();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("a kept choice whose read hangs", () => {
  it("turns known at the deadline, shows the fallback and says so", async () => {
    const { store, answer } = slowStore();
    const { result } = renderHook(() => useKnownKeptChoice(CHOICE, store));
    expect(result.current[2]).toBe(false);

    await act(async () => {
      vi.advanceTimersByTime(KEPT_CHOICE_READ_MS - 1);
    });
    expect(result.current[2]).toBe(false);
    expect(toastError).not.toHaveBeenCalled();

    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(result.current[0]).toBe("hidden");
    expect(result.current[2]).toBe(true);
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError.mock.calls[0]?.[0]).toBe("Choice not loaded");

    await act(async () => {
      answer("shown");
    });
    expect(result.current[0]).toBe("hidden");
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("an answer in time clears the deadline", async () => {
    const { store, answer } = slowStore();
    const { result } = renderHook(() => useKnownKeptChoice(CHOICE, store));
    await act(async () => {
      answer("shown");
    });
    expect(result.current).toEqual(["shown", expect.any(Function), true]);

    await act(async () => {
      vi.advanceTimersByTime(KEPT_CHOICE_READ_MS);
    });
    expect(toastError).not.toHaveBeenCalled();
  });
});
