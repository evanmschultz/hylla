// @vitest-environment jsdom

import type { AppStore } from "@/lib/appStore";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SORT_KEY, useBoardSort } from "./useBoardSort";

const { toastError } = vi.hoisted(() => ({ toastError: vi.fn() }));
vi.mock("sonner", () => ({ toast: { error: toastError } }));

afterEach(cleanup);
beforeEach(() => toastError.mockReset());

/** The app store as the hook sees it, with each call recorded. */
function store(
  read: () => Promise<unknown>,
  write: () => Promise<void> = async () => {},
) {
  const calls: string[] = [];
  const held: AppStore = {
    get: async <T>(key: string) => {
      calls.push(`get ${key}`);
      return (await read()) as T | undefined;
    },
    set: async (key, value) => {
      calls.push(`set ${key} ${String(value)}`);
      return write();
    },
    delete: async () => false,
    entries: async () => [],
    save: async () => {
      calls.push("save");
    },
  };
  return { held, calls };
}

describe("useBoardSort", () => {
  it("starts in the board's own order and, with no store, keeps a choice for the page only", () => {
    const { result } = renderHook(() => useBoardSort(null));
    expect(result.current[0]).toBe("board");
    act(() => result.current[1]("title"));
    expect(result.current[0]).toBe("title");
    expect(toastError).not.toHaveBeenCalled();
  });

  it("shows the saved sort once it is read", async () => {
    const { held, calls } = store(async () => "updated");
    const { result } = renderHook(() => useBoardSort(held));
    await waitFor(() => expect(result.current[0]).toBe("updated"));
    expect(calls).toEqual([`get ${SORT_KEY}`]);
  });

  it("nothing saved keeps the board's own order and says nothing", async () => {
    const { held, calls } = store(async () => undefined);
    const { result } = renderHook(() => useBoardSort(held));
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(result.current[0]).toBe("board");
    expect(toastError).not.toHaveBeenCalled();
  });

  it("saves a choice under its key", async () => {
    const { held, calls } = store(async () => undefined);
    const { result } = renderHook(() => useBoardSort(held));
    act(() => result.current[1]("oldest"));
    await waitFor(() =>
      expect(calls).toEqual([
        `get ${SORT_KEY}`,
        `set ${SORT_KEY} oldest`,
        "save",
      ]),
    );
    expect(result.current[0]).toBe("oldest");
  });

  it("a choice made while the saved one is still loading stands", async () => {
    let answer: (v: unknown) => void = () => {};
    const { held } = store(() => new Promise((r) => (answer = r)));
    const { result } = renderHook(() => useBoardSort(held));
    act(() => result.current[1]("title"));
    await act(async () => answer("oldest"));
    expect(result.current[0]).toBe("title");
  });

  it("says when the saved sort is one this build does not know", async () => {
    const { held } = store(async () => "by-colour");
    const { result } = renderHook(() => useBoardSort(held));
    await waitFor(() => expect(toastError).toHaveBeenCalledTimes(1));
    expect(toastError.mock.calls[0][0]).toBe("Saved sort not known");
    expect(result.current[0]).toBe("board");
  });

  it("says when the sort cannot be read", async () => {
    const { held } = store(async () => {
      throw new Error("settings.db is locked");
    });
    renderHook(() => useBoardSort(held));
    await waitFor(() => expect(toastError).toHaveBeenCalledTimes(1));
    expect(toastError.mock.calls[0]).toEqual([
      "Sort not loaded",
      { description: "Showing Your order. settings.db is locked" },
    ]);
  });

  it("says when a choice cannot be saved, and still shows it", async () => {
    const { held } = store(
      async () => undefined,
      async () => {
        throw new Error("disk full");
      },
    );
    const { result } = renderHook(() => useBoardSort(held));
    act(() => result.current[1]("updated"));
    await waitFor(() => expect(toastError).toHaveBeenCalledTimes(1));
    expect(toastError.mock.calls[0]).toEqual([
      "Sort not saved",
      { description: "disk full" },
    ]);
    expect(result.current[0]).toBe("updated");
  });
});
