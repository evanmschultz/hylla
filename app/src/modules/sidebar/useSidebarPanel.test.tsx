// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  clearLayoutRowIpc,
  layoutRowIpc,
} from "@/modules/workbench/layoutIpc.test-support";
import {
  flushWorkbench,
  initWorkbench,
  SAVE_QUIET_MS,
} from "@/modules/workbench/store";
import { act, renderHook } from "@testing-library/react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LEGACY_SIDEBAR_LAYOUT_KEY } from "./layout";
import type { SidebarPanel } from "./types";
import {
  SIDEBAR_MIN_WIDTH,
  sidebarFoldedByPerson,
  useSidebarLayout,
} from "./useSidebarPanel";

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

describe("the person's sidebar fold state", () => {
  it.each([
    { collapsed: false, inPixels: 219.999, folded: false },
    { collapsed: false, inPixels: 100, folded: false },
    { collapsed: true, inPixels: 300, folded: true },
  ])("honours panel state $collapsed at $inPixels pixels", ({
    collapsed,
    inPixels,
    folded,
  }) => {
    expect(sidebarFoldedByPerson(collapsed, inPixels)).toBe(folded);
  });

  it.each([
    { inPixels: 219.999, folded: false },
    { inPixels: 219.5, folded: false },
    { inPixels: 219.499, folded: true },
    { inPixels: 220, folded: false },
    { inPixels: 300, folded: false },
    { inPixels: 32, folded: true },
  ])("uses rounded pixels without a panel ref at $inPixels pixels", ({
    inPixels,
    folded,
  }) => {
    const panelRef: { current: PanelImperativeHandle | null } = {
      current: null,
    };
    expect(
      sidebarFoldedByPerson(panelRef.current?.isCollapsed(), inPixels),
    ).toBe(folded);
  });
});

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

// Found by the entropy pass on the real app (DL-576): a narrow first window
// starts the second sidebar folded with a view still chosen in it; unfolding
// it changed nothing in the layout, so nothing was saved, and the relaunch
// started it folded again.
describe("a sidebar a narrow window started folded, unfolded by the person", () => {
  it("is saved open, so a relaunch shows it open", async () => {
    const ipc = layoutRowIpc();
    await initWorkbench({ persist: true, client: ipc.client });
    const explorer = { current: null };
    const hook = renderHook(() => useSidebarLayout(PANELS, explorer));
    const secondary = () => hook.result.current.groups.secondary;
    expect(secondary().activeView).toBe("board");
    // Drawn folded by the window, the view still chosen in it.
    secondary().panelRef.current = fakePanel(true);
    expect(ipc.sets).toEqual([]);
    act(() => secondary().toggle());
    // Written by the press itself, after the store's quiet period: no flush,
    // which writes whatever the store holds.
    await new Promise((r) => setTimeout(r, SAVE_QUIET_MS + 200));
    expect(ipc.sets.map((s) => s.active.secondary)).toEqual(["board"]);
    hook.unmount();
    await initWorkbench({ persist: false });
  });
});

describe("unfolding a sidebar where the window has no room for both", () => {
  it("folds the other one, so the press always opens what was asked", () => {
    const explorer = { current: null };
    const hook = renderHook(() => useSidebarLayout(PANELS, explorer));
    const groups = () => hook.result.current.groups;
    const primary = fakePanel(false);
    // The layout cannot fit the second beside the first: it refuses to
    // unfold it, as the real one does, until the first is folded.
    let secondaryCollapsed = true;
    const secondary = {
      ...fakePanel(true),
      expand: () => {
        if (primary.isCollapsed()) secondaryCollapsed = false;
      },
      isCollapsed: () => secondaryCollapsed,
    } as unknown as PanelImperativeHandle;
    groups().primary.panelRef.current = primary;
    groups().secondary.panelRef.current = secondary;
    act(() => groups().secondary.toggle());
    expect(secondary.isCollapsed()).toBe(false);
    expect(primary.isCollapsed()).toBe(true);
    // The first stays the person's choice, given back when room comes.
    expect(groups().primary.activeView).toBe("explorer");
    hook.unmount();
  });
});

describe("a sidebar's width (DL-615)", () => {
  it("opens at its minimum on a fresh install, both sidebars", async () => {
    const { client } = layoutRowIpc();
    await initWorkbench({ persist: true, client });
    const explorer = { current: null };
    const hook = renderHook(() => useSidebarLayout(PANELS, explorer));
    expect(hook.result.current.groups.primary.widthRef.current).toBe(
      SIDEBAR_MIN_WIDTH,
    );
    expect(hook.result.current.groups.secondary.widthRef.current).toBe(
      SIDEBAR_MIN_WIDTH,
    );
    hook.unmount();
    await initWorkbench({ persist: false });
  });

  it("keeps the width the person dragged each to through a relaunch", async () => {
    const { client } = layoutRowIpc();
    await initWorkbench({ persist: true, client });
    const explorer = { current: null };
    const first = renderHook(() => useSidebarLayout(PANELS, explorer));
    act(() => first.result.current.groups.primary.persistWidth(333));
    act(() => first.result.current.groups.secondary.persistWidth(401));
    await flushWorkbench();
    first.unmount();

    await initWorkbench({ persist: true, client });
    const second = renderHook(() => useSidebarLayout(PANELS, explorer));
    expect(second.result.current.groups.primary.widthRef.current).toBe(333);
    expect(second.result.current.groups.secondary.widthRef.current).toBe(401);
    second.unmount();
    await initWorkbench({ persist: false });
  });
});
