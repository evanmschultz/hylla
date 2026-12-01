// @vitest-environment jsdom

import type { AppStore } from "@/lib/appStore";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  FLOW_DIRECTION_KEY,
  useBoardFlowDirection,
} from "./useBoardFlowDirection";

const { toastError } = vi.hoisted(() => ({ toastError: vi.fn() }));
vi.mock("sonner", () => ({ toast: { error: toastError } }));

afterEach(cleanup);
beforeEach(() => toastError.mockReset());

/** The device's settings store, held in memory across mounts. */
function deviceStore(start: Record<string, unknown> = {}) {
  const kept = new Map(Object.entries(start));
  const held: AppStore = {
    get: async <T>(key: string) => kept.get(key) as T | undefined,
    set: async (key, value) => {
      kept.set(key, value);
    },
    delete: async (key) => kept.delete(key),
    entries: async () => [],
    save: async () => {},
  };
  return { held, kept };
}

describe("useBoardFlowDirection", () => {
  it("is left to right until the person chooses, with a store or without", async () => {
    for (const store of [null, deviceStore().held]) {
      const { result, unmount } = renderHook(() =>
        useBoardFlowDirection(store),
      );
      await act(async () => {});
      expect(result.current[0]).toBe("RIGHT");
      unmount();
    }
    expect(toastError).not.toHaveBeenCalled();
  });

  it("keeps the choice on this device: a new mount shows it", async () => {
    const { held, kept } = deviceStore();
    const first = renderHook(() => useBoardFlowDirection(held));
    act(() => first.result.current[1]("DOWN"));
    await waitFor(() => expect(kept.get(FLOW_DIRECTION_KEY)).toBe("DOWN"));
    first.unmount();

    const again = renderHook(() => useBoardFlowDirection(held));
    await waitFor(() => expect(again.result.current[0]).toBe("DOWN"));
  });

  it("says a saved direction this build does not know, and shows left to right", async () => {
    const { held } = deviceStore({ [FLOW_DIRECTION_KEY]: "UP" });
    const { result } = renderHook(() => useBoardFlowDirection(held));
    await waitFor(() => expect(toastError).toHaveBeenCalledTimes(1));
    expect(toastError.mock.calls[0]).toEqual([
      "Saved flow direction not known",
      { description: 'Showing Left to right. Saved: "UP"' },
    ]);
    expect(result.current[0]).toBe("RIGHT");
  });
});
