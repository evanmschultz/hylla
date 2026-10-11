// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  clearLayoutRowIpc,
  layoutRowIpc,
} from "@/modules/workbench/layoutIpc.test-support";
import { flushWorkbench, initWorkbench } from "@/modules/workbench/store";
import { act, renderHook } from "@testing-library/react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LEGACY_SIDEBAR_LAYOUT_KEY } from "./layout";
import type { SidebarPanel } from "./types";
import { useSidebarLayout } from "./useSidebarPanel";

/**
 * A sidebar remembers which view the person chose in it: folding it, by hand
 * or by a narrow window, and opening it again shows that view, never the
 * first one in its rail (C9: the Board must not come back as the Graph).
 */

const panel = (id: string, group: "primary" | "secondary"): SidebarPanel => ({
  id,
  label: id,
  icon: [] as unknown as SidebarPanel["icon"],
  group,
  render: () => null,
});
const PANELS = [
  panel("explorer", "primary"),
  panel("graph", "secondary"),
  panel("board", "secondary"),
];

/**
 * The resizable panel's handle, at the true boundary: a third-party
 * library's panel, folded and unfolded as it would be.
 */
function fakePanel(startCollapsed = false): PanelImperativeHandle {
  let collapsed = startCollapsed;
  return {
    collapse: () => {
      collapsed = true;
    },
    expand: () => {
      collapsed = false;
    },
    isCollapsed: () => collapsed,
    resize: () => {},
    getSize: () => ({ asPercentage: 20, inPixels: 260 }),
  } as unknown as PanelImperativeHandle;
}

// The layout as the person left it, where the app reads it with no saved row.
beforeEach(() => {
  stubDraftStorage().setItem(
    LEGACY_SIDEBAR_LAYOUT_KEY,
    JSON.stringify({
      primarySide: "left",
      groups: { primary: ["explorer"], secondary: ["graph", "board"] },
      active: { primary: "explorer", secondary: "board" },
    }),
  );
});
afterEach(() => {
  vi.unstubAllGlobals();
  clearLayoutRowIpc();
});

function mount() {
  const explorer = { current: null };
  const hook = renderHook(() => useSidebarLayout(PANELS, explorer));
  hook.result.current.groups.secondary.panelRef.current = fakePanel(
    hook.result.current.groups.secondary.initialCollapsed,
  );
  const secondary = () => hook.result.current.groups.secondary;
  return { secondary, unmount: hook.unmount };
}

describe("a sidebar keeps the view the person chose", () => {
  it("shows it again after the person folds and unfolds the sidebar", () => {
    const { secondary } = mount();
    expect(secondary().activeView).toBe("board");
    act(() => secondary().toggle());
    expect(secondary().activeView).toBeNull();
    act(() => secondary().toggle());
    expect(secondary().activeView).toBe("board");
  });

  it("shows it again after a fold and an unfold by dragging its edge", () => {
    const { secondary } = mount();
    act(() => secondary().persistCollapsed(true));
    act(() => secondary().persistCollapsed(false));
    expect(secondary().activeView).toBe("board");
  });

  it("follows a new choice made while the sidebar was folded", () => {
    const { secondary } = mount();
    act(() => secondary().select("graph"));
    act(() => secondary().toggle());
    // A rail press on a folded sidebar unfolds it on the view pressed.
    act(() => secondary().select("board"));
    expect(secondary().activeView).toBe("board");
    act(() => secondary().persistCollapsed(true));
    act(() => secondary().persistCollapsed(false));
    expect(secondary().activeView).toBe("board");
  });

  it("shows it again when a sidebar folded before a relaunch is unfolded", async () => {
    // The row the desktop keeps in settings.db, across the two launches.
    const { client } = layoutRowIpc();
    await initWorkbench({ persist: true, client });
    const first = mount();
    expect(first.secondary().activeView).toBe("board");
    act(() => first.secondary().toggle());
    await flushWorkbench();
    first.unmount();

    await initWorkbench({ persist: true, client });
    const second = mount();
    expect(second.secondary().activeView).toBeNull();
    act(() => second.secondary().toggle());
    expect(second.secondary().activeView).toBe("board");
    second.unmount();
    await initWorkbench({ persist: false });
  });
});
