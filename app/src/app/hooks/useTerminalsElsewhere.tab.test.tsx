// @vitest-environment jsdom

import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it } from "vitest";

// The desktop answers at the true boundary, Tauri's own IPC mock, and its
// events travel the same way.
await import("@tauri-apps/api/mocks").then((mocks) => {
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

const { emit } = await import("@tauri-apps/api/event");
const { hearOpenedElsewhere, OPENED_EVENT } = await import(
  "@/modules/terminal/lib/openedElsewhere"
);
const { useSpaces } = await import("@/modules/spaces/lib/useSpaces");
const { useTabs } = await import("@/modules/tabs/lib/useTabs");
const { useTerminalsOpenedElsewhere } = await import("./useTerminalsElsewhere");

afterEach(() => {
  cleanup();
  useSpaces.setState(useSpaces.getInitialState());
});

describe("a terminal the service opened for someone else", () => {
  it("uses a requested space if it still exists, without changing the selected space or tab", async () => {
    const spaces = useSpaces.getState();
    spaces.hydrate(
      ["work", "default"].map((id) => ({
        id,
        name: id,
        root: null,
        env: { kind: "local" as const },
        createdAt: 0,
        updatedAt: 0,
      })),
      "work",
    );
    await hearOpenedElsewhere();
    const { result } = renderHook(() => {
      const tabs = useTabs();
      const tabsRef = useRef(tabs.tabs);
      tabsRef.current = tabs.tabs;
      useTerminalsOpenedElsewhere(true, tabs.adoptShellTab, tabsRef);
      return tabs;
    });
    act(() => {
      result.current.setActiveSpaceForNewTabs("work");
    });
    const before = {
      active: result.current.activeId,
      count: result.current.tabs.length,
    };

    const cases = [
      { space: undefined, expected: "work" },
      { space: "default", expected: "default" },
      { space: "default", expected: "work", removeDefault: true },
      { space: "unknown", expected: "work" },
    ];
    for (const [index, { space, expected, removeDefault }] of cases.entries()) {
      if (removeDefault) {
        act(() => {
          spaces.remove("default");
        });
      }
      const id = 23 + index;
      await emit(OPENED_EVENT, { id, shellPid: 2300 + index, space });
      await waitFor(() =>
        expect(result.current.tabs.length).toBe(before.count + index + 1),
      );
      const made = result.current.tabs.find(
        (t) =>
          t.kind === "terminal" &&
          t.paneTree.kind === "leaf" &&
          t.paneTree.pty === id,
      );
      expect({
        space: made?.spaceId,
        active: result.current.activeId,
        selectedSpace: useSpaces.getState().activeId,
      }).toEqual({
        space: expected,
        active: before.active,
        selectedSpace: "work",
      });
    }
  });
});
