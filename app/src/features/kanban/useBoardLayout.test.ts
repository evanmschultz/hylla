// @vitest-environment jsdom

import type { AppStore } from "@/lib/appStore";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LAYOUT_KEY, useBoardLayout } from "./useBoardLayout";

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

describe("useBoardLayout", () => {
  it("starts on the columns and, with no store, keeps a choice for the page only", () => {
    const { result } = renderHook(() => useBoardLayout(null));
    expect(result.current[0]).toBe("board");
    act(() => result.current[1]("flow"));
    expect(result.current[0]).toBe("flow");
    expect(toastError).not.toHaveBeenCalled();
  });

  it("shows what was saved on this device, or the columns, and says what it cannot use", async () => {
    const cases: {
      name: string;
      read: () => Promise<unknown>;
      shown: string;
      said: unknown[] | null;
    }[] = [
      {
        name: "flow saved",
        read: async () => "flow",
        shown: "flow",
        said: null,
      },
      {
        name: "nothing saved",
        read: async () => undefined,
        shown: "board",
        said: null,
      },
      {
        name: "a layout this build does not know",
        read: async () => "tree",
        shown: "board",
        said: [
          "Saved layout not known",
          { description: 'Showing Board. Saved: "tree"' },
        ],
      },
      {
        name: "a store that cannot be read",
        read: async () => {
          throw new Error("settings.db is locked");
        },
        shown: "board",
        said: [
          "Layout not loaded",
          { description: "Showing Board. settings.db is locked" },
        ],
      },
    ];
    for (const c of cases) {
      toastError.mockReset();
      const { held, calls } = store(c.read);
      const { result, unmount } = renderHook(() => useBoardLayout(held));
      await waitFor(() => expect(calls, c.name).toEqual([`get ${LAYOUT_KEY}`]));
      await act(async () => {});
      expect(result.current[0], c.name).toBe(c.shown);
      expect(toastError.mock.calls, c.name).toEqual(
        c.said === null ? [] : [c.said],
      );
      unmount();
    }
  });

  it("saves a choice under its key", async () => {
    const { held, calls } = store(async () => undefined);
    const { result } = renderHook(() => useBoardLayout(held));
    act(() => result.current[1]("flow"));
    await waitFor(() =>
      expect(calls).toEqual([
        `get ${LAYOUT_KEY}`,
        `set ${LAYOUT_KEY} flow`,
        "save",
      ]),
    );
    expect(result.current[0]).toBe("flow");
  });

  it("a choice made while the saved one is still loading stands", async () => {
    let answer: (v: unknown) => void = () => {};
    const { held } = store(() => new Promise((r) => (answer = r)));
    const { result } = renderHook(() => useBoardLayout(held));
    act(() => result.current[1]("flow"));
    await act(async () => answer("board"));
    expect(result.current[0]).toBe("flow");
  });

  it("says when a choice cannot be saved, and still shows it", async () => {
    const { held } = store(
      async () => undefined,
      async () => {
        throw new Error("disk full");
      },
    );
    const { result } = renderHook(() => useBoardLayout(held));
    act(() => result.current[1]("flow"));
    await waitFor(() => expect(toastError).toHaveBeenCalledTimes(1));
    expect(toastError.mock.calls[0]).toEqual([
      "Layout not saved",
      { description: "disk full" },
    ]);
    expect(result.current[0]).toBe("flow");
  });
});
