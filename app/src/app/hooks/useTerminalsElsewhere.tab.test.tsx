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
const { useTabs } = await import("@/modules/tabs/lib/useTabs");
const { useTerminalsOpenedElsewhere } = await import("./useTerminalsElsewhere");

afterEach(cleanup);

/**
 * A terminal the terminal service opens that no window asked for, as a board
 * launch opens one, is a tab in the window at once: in the space on screen,
 * with the screen and its focus left where the person had them.
 */
describe("a terminal the service opened for someone else", () => {
  it("gets a tab in the space on screen and takes no focus", async () => {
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

    for (const [index, space] of [undefined, "default"].entries()) {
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
        shown: made?.id === result.current.activeId,
      }).toEqual({
        space: space ?? "work",
        active: before.active,
        shown: false,
      });
    }
  });
});
