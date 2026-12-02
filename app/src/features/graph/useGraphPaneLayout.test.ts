// @vitest-environment jsdom

import type { AppStore } from "@/lib/appStore";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  GRAPH_FLOW_DIRECTION_KEY,
  GRAPH_FLOW_MODE_KEY,
  GRAPH_LAYOUT_KEY,
  useGraphFlowDirection,
  useGraphFlowMode,
  useGraphPaneLayout,
} from "./useGraphPaneLayout";

const { toastError } = vi.hoisted(() => ({ toastError: vi.fn() }));
vi.mock("sonner", () => ({ toast: { error: toastError } }));

afterEach(cleanup);

/** A store that keeps what is set in it, as the app's settings store does. */
function keepingStore(): AppStore {
  const held = new Map<string, unknown>();
  return {
    get: async <T>(key: string) => held.get(key) as T | undefined,
    set: async (key, value) => {
      held.set(key, value);
    },
    delete: async (key) => held.delete(key),
    entries: async <T>() => [...held] as [string, T][],
    save: async () => {},
  };
}

describe("the graph pane's kept choices", () => {
  it("starts on the map, and keeps Flow across a remount under its own key", async () => {
    const store = keepingStore();
    const first = renderHook(() => useGraphPaneLayout(store));
    expect(first.result.current[0]).toBe("graph");
    act(() => first.result.current[1]("flow"));
    await waitFor(async () =>
      expect(await store.get(GRAPH_LAYOUT_KEY)).toBe("flow"),
    );
    first.unmount();

    const again = renderHook(() => useGraphPaneLayout(store));
    await waitFor(() => expect(again.result.current[0]).toBe("flow"));
    expect(GRAPH_LAYOUT_KEY).toBe("graph.layout");
    expect(toastError).not.toHaveBeenCalled();
  });

  it("keeps the flow's direction apart from the board's", async () => {
    const store = keepingStore();
    const first = renderHook(() => useGraphFlowDirection(store));
    expect(first.result.current[0]).toBe("RIGHT");
    act(() => first.result.current[1]("DOWN"));
    await waitFor(async () =>
      expect(await store.get(GRAPH_FLOW_DIRECTION_KEY)).toBe("DOWN"),
    );
    first.unmount();
    const again = renderHook(() => useGraphFlowDirection(store));
    await waitFor(() => expect(again.result.current[0]).toBe("DOWN"));
    expect(GRAPH_FLOW_DIRECTION_KEY).toBe("graph.flow.direction");
    expect(await store.get("kanban.flow.direction")).toBeUndefined();
  });

  it("keeps the flow's mode, and says it is known only once it is read", async () => {
    const store = keepingStore();
    const first = renderHook(() => useGraphFlowMode(store));
    expect(first.result.current[0]).toBe("calls");
    expect(first.result.current[2]).toBe(false);
    await waitFor(() => expect(first.result.current[2]).toBe(true));
    act(() => first.result.current[1]("deps"));
    await waitFor(async () =>
      expect(await store.get(GRAPH_FLOW_MODE_KEY)).toBe("deps"),
    );
    first.unmount();
    const again = renderHook(() => useGraphFlowMode(store));
    expect(again.result.current[2]).toBe(false);
    await waitFor(() => expect(again.result.current[2]).toBe(true));
    expect(again.result.current[0]).toBe("deps");
    expect(GRAPH_FLOW_MODE_KEY).toBe("graph.flow.mode");
    expect(renderHook(() => useGraphFlowMode(null)).result.current[2]).toBe(
      true,
    );
  });
});
