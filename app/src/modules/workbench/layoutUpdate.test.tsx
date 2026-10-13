// @vitest-environment jsdom

import type { WorkbenchLayout } from "@/lib/hylla";
import type { SidebarPanel } from "@/modules/sidebar/types";
import { useSidebarLayout } from "@/modules/sidebar/useSidebarPanel";
import {
  clearLayoutRowIpc,
  layoutRowIpc,
} from "@/modules/workbench/layoutIpc.test-support";
import { sizeKey } from "@/modules/workbench/mainViews";
import {
  flushWorkbench,
  initWorkbench,
  uiSize,
} from "@/modules/workbench/store";
import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

/**
 * EVERY LAYOUT CHOICE SURVIVES AN APP UPDATE (DL-615 item 1). The rows below
 * are what the build before this one saved in settings.db after a person
 * sized the sidebars and the board beside the tabs, read back from the real
 * app (`tests/real-app/layout-update.test.ts`). The build after the update
 * must open every one of those sizes as saved, and keep each through its own
 * next write. The terminal split it saved: `spaces/lib/serialize.test.ts`.
 */

const SAVED_BY_EARLIER_BUILD: WorkbenchLayout = {
  version: 1,
  primarySide: "left",
  regions: {
    primary: ["explorer", "source-control", "terminals"],
    secondary: ["graph", "board"],
    main: ["terminal", "board"],
  },
  active: { primary: "explorer", secondary: "graph" },
  chosen: { primary: "explorer", secondary: "graph" },
  minimized: [],
  sizes: { primary: 480, "main-board": 383, secondary: 340 },
};

const panel = (id: string, group: "primary" | "secondary"): SidebarPanel => ({
  id,
  label: id,
  icon: [] as unknown as SidebarPanel["icon"],
  group,
  render: () => null,
});
const PANELS = [
  panel("explorer", "primary"),
  panel("source-control", "primary"),
  panel("terminals", "primary"),
  panel("graph", "secondary"),
  panel("board", "secondary"),
];

afterEach(async () => {
  clearLayoutRowIpc();
  await initWorkbench({ persist: false });
});

describe("a layout an earlier build saved, opened after an update (DL-615)", () => {
  it("opens each sidebar at the width the person set", async () => {
    const { client } = layoutRowIpc(SAVED_BY_EARLIER_BUILD);
    await initWorkbench({ persist: true, client });
    const hook = renderHook(() => useSidebarLayout(PANELS, { current: null }));
    expect(hook.result.current.groups.primary.widthRef.current).toBe(480);
    expect(hook.result.current.groups.secondary.widthRef.current).toBe(340);
    hook.unmount();
  });

  it("opens the board beside the tabs at the width the person set", async () => {
    const { client } = layoutRowIpc(SAVED_BY_EARLIER_BUILD);
    await initWorkbench({ persist: true, client });
    expect(uiSize(sizeKey("board"))).toBe(383);
  });

  it("keeps every size the earlier build saved through its own next write", async () => {
    const ipc = layoutRowIpc(SAVED_BY_EARLIER_BUILD);
    await initWorkbench({ persist: true, client: ipc.client });
    const hook = renderHook(() => useSidebarLayout(PANELS, { current: null }));
    act(() => hook.result.current.groups.primary.persistWidth(300));
    await flushWorkbench();
    expect(ipc.row?.sizes).toEqual({
      primary: 300,
      secondary: 340,
      "main-board": 383,
    });
    hook.unmount();
  });
});
