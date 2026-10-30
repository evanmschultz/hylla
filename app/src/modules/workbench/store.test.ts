// @vitest-environment jsdom

import type { WorkbenchLayout } from "@/lib/hylla";
import {
  LEGACY_SIDEBAR_LAYOUT_KEY,
  LEGACY_SIDEBAR_WIDTH_KEY,
} from "@/modules/sidebar/layout";
import type { SidebarLayout } from "@/modules/sidebar/types";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearLayoutRowIpc,
  deferredLayoutWrite,
  layoutRowIpc,
} from "./layoutIpc.test-support";
import { TABS_VIEW } from "./mainViews";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError } }));

const SIDEBAR: SidebarLayout = {
  primarySide: "left",
  groups: { primary: ["explorer"], secondary: ["graph", "board"] },
  active: { primary: "explorer", secondary: "board" },
};

const ROW: WorkbenchLayout = {
  version: 1,
  primarySide: "right",
  regions: {
    primary: ["explorer"],
    secondary: ["graph", "board"],
    main: [TABS_VIEW, "board"],
  },
  active: { primary: null, secondary: "graph" },
  chosen: { primary: "explorer", secondary: "graph" },
  minimized: ["board"],
  sizes: { primary: 300 },
};

let activeStore: typeof import("./store") | undefined;

async function load() {
  await activeStore?.initWorkbench({ persist: false });
  vi.resetModules();
  activeStore = await import("./store");
  return activeStore;
}

// Node's own half-built `localStorage` global shadows jsdom's here.
beforeEach(() => {
  toastError.mockClear();
  const map = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
    clear: () => map.clear(),
  });
});

afterEach(async () => {
  await activeStore?.initWorkbench({ persist: false });
  vi.useRealTimers();
  vi.unstubAllGlobals();
  clearLayoutRowIpc();
});

describe("workbench store", () => {
  it("serves the saved row to the shell before first render", async () => {
    const s = await load();
    const ipc = layoutRowIpc(ROW);
    await s.initWorkbench({ persist: true, client: ipc.client });
    expect(s.workbenchBoot()).toMatchObject({
      row: ROW,
      loadError: null,
      persist: true,
    });
  });

  it("writes the whole row once, after the user stops changing it", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    s.seedSize("primary", 260);

    s.saveSize("primary", 280.4);
    s.saveSize("primary", 301.6);
    s.saveMain({ order: [TABS_VIEW, "board"], minimized: [] });
    expect(ipc.sets).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.sets).toEqual([
      {
        version: 1,
        primarySide: "left",
        regions: {
          primary: ["explorer"],
          secondary: ["graph", "board"],
          main: [TABS_VIEW, "board"],
        },
        active: { primary: "explorer", secondary: "board" },
        chosen: { primary: null, secondary: null },
        minimized: [],
        sizes: { primary: 302 },
      },
    ]);
  });

  it("writes the view chosen in a folded sidebar, and serves it back", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar({
      ...SIDEBAR,
      active: { primary: "explorer", secondary: null },
    });
    s.chooseView("secondary", "board");
    expect(s.chosenView("secondary")).toBe("board");
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.row).toMatchObject({
      active: { primary: "explorer", secondary: null },
      chosen: { primary: null, secondary: "board" },
    });

    // The next launch reads what this one saved.
    const again = await load();
    await again.initWorkbench({ persist: true, client: ipc.client });
    expect(again.chosenView("primary")).toBeNull();
    expect(again.chosenView("secondary")).toBe("board");

    const other = await load();
    await other.initWorkbench({
      persist: true,
      client: layoutRowIpc(ROW).client,
    });
    expect(other.chosenView("primary")).toBe("explorer");
    expect(other.chosenView("secondary")).toBe("graph");
  });

  it("delivers the last sidebar choice when the page leaves before the quiet period", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    s.chooseView("secondary", "graph");
    expect(ipc.sets).toHaveLength(0);

    window.dispatchEvent(new Event("pagehide"));
    // pagehide can start delivery, but cannot guarantee IPC completes before
    // reload, a crash, or WebView loss. Orderly exits await their own flush.
    await vi.advanceTimersByTimeAsync(0);
    expect(ipc.row?.chosen.secondary).toBe("graph");
  });

  it("removes the same pagehide listener when persistence is turned off", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    const add = window.addEventListener.bind(window);
    const remove = window.removeEventListener.bind(window);
    let registered: EventListenerOrEventListenerObject | null = null;
    const delivered = vi.fn<EventListener>();
    const addSpy = vi
      .spyOn(window, "addEventListener")
      .mockImplementation((type, listener, options) => {
        if (type === "pagehide" && listener !== null) {
          registered = listener;
          delivered.mockImplementation((event) => {
            if (typeof listener === "function") listener.call(window, event);
            else listener.handleEvent(event);
          });
          add(type, delivered, options);
        } else {
          add(type, listener, options);
        }
      });
    const removeSpy = vi
      .spyOn(window, "removeEventListener")
      .mockImplementation((type, listener, options) => {
        remove(type, listener === registered ? delivered : listener, options);
      });

    try {
      await s.initWorkbench({ persist: true, client: ipc.client });
      expect(registered).not.toBeNull();
      expect(addSpy).toHaveBeenCalledWith("pagehide", registered);
      s.seedSidebar(SIDEBAR);
      s.chooseView("secondary", "graph");
      window.dispatchEvent(new Event("pagehide"));
      await vi.advanceTimersByTimeAsync(0);
      expect(delivered).toHaveBeenCalledTimes(1);
      expect(ipc.row?.chosen.secondary).toBe("graph");
      expect(ipc.sets).toHaveLength(1);

      removeSpy.mockClear();
      delivered.mockClear();
      await s.initWorkbench({ persist: false, client: ipc.client });
      expect(removeSpy).toHaveBeenCalledWith("pagehide", registered);
      window.dispatchEvent(new Event("pagehide"));
      await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
      expect(delivered).not.toHaveBeenCalled();
      expect(ipc.sets).toHaveLength(1);
    } finally {
      remove("pagehide", delivered);
      addSpy.mockRestore();
      removeSpy.mockRestore();
    }
  });

  it("clears the pending debounce when an exit flush writes the choice", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    s.chooseView("secondary", "graph");
    expect(ipc.sets).toHaveLength(0);

    await s.flushWorkbench();
    expect(ipc.sets).toHaveLength(1);
    expect(ipc.row?.chosen.secondary).toBe("graph");
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS * 2);
    expect(ipc.sets).toHaveLength(1);
  });

  it("never writes a chosen view its sidebar no longer holds", async () => {
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    s.chooseView("primary", "graph");
    await s.flushWorkbench();
    expect(ipc.row).toMatchObject({
      chosen: { primary: null, secondary: null },
    });
  });

  it("starts every launch with no choice, whatever an earlier one chose", async () => {
    const s = await load();
    s.chooseView("secondary", "board");
    await s.initWorkbench({ persist: true, client: layoutRowIpc().client });
    expect(s.chosenView("secondary")).toBeNull();
    await s.initWorkbench({ persist: false });
    expect(s.chosenView("secondary")).toBeNull();
  });

  it("says a failed save out loud, and the next save still goes", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    ipc.failSet = "disk full";
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);

    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(toastError).toHaveBeenCalledWith("Layout not saved", {
      description: "disk full",
    });
    expect(ipc.row).toBeNull();

    ipc.failSet = null;
    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.sets).toHaveLength(1);
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("keeps error ownership local to each queued flush and still rejects both failures", async () => {
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    ipc.failSet = "disk full";

    const caller = expect(
      s.flushWorkbench({ reportError: "caller" }),
    ).rejects.toThrow("disk full");
    const ordinary = expect(s.flushWorkbench()).rejects.toThrow("disk full");
    gate.resolve();
    await Promise.all([caller, ordinary]);
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError).toHaveBeenCalledWith("Layout not saved", {
      description: "disk full",
    });

    ipc.failSet = null;
    await s.flushWorkbench({ reportError: "caller" });
    expect(ipc.sets).toHaveLength(1);
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("a caller-owned failure does not silence the next debounced save", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    ipc.failSet = "disk full";
    await expect(s.flushWorkbench({ reportError: "caller" })).rejects.toThrow(
      "disk full",
    );
    expect(toastError).not.toHaveBeenCalled();
    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("after a failed read, shows the default, says so, and never overwrites the row", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc(ROW);
    ipc.failGet = "corrupt row";
    await s.initWorkbench({ persist: true, client: ipc.client });
    expect(s.workbenchBoot()).toMatchObject({ row: null, persist: false });

    s.reportLoadError();
    expect(toastError).toHaveBeenCalledWith(
      "Layout not loaded. Using the default.",
      { description: "Changes are not saved this session. corrupt row" },
    );

    s.seedSidebar(SIDEBAR);
    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.sets).toHaveLength(0);
    expect(ipc.row).toEqual(ROW);
  });

  it("imports the old localStorage layout once, removing it only after the row is saved", async () => {
    window.localStorage.setItem(LEGACY_SIDEBAR_WIDTH_KEY.primary, "300");
    window.localStorage.setItem(LEGACY_SIDEBAR_LAYOUT_KEY, "{}");
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: true, client: ipc.client });
    expect(s.workbenchBoot().hadLegacy).toBe(true);
    s.seedSidebar(SIDEBAR);

    await s.importLegacyLayout();
    expect(ipc.sets).toHaveLength(1);
    expect(
      window.localStorage.getItem(LEGACY_SIDEBAR_WIDTH_KEY.primary),
    ).toBeNull();
    expect(window.localStorage.getItem(LEGACY_SIDEBAR_LAYOUT_KEY)).toBeNull();

    await s.importLegacyLayout();
    expect(ipc.sets).toHaveLength(1);
  });

  it("keeps the old keys when the import cannot be saved", async () => {
    window.localStorage.setItem(LEGACY_SIDEBAR_WIDTH_KEY.primary, "300");
    const s = await load();
    const ipc = layoutRowIpc();
    ipc.failSet = "locked";
    await s.initWorkbench({ persist: true, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    await s.importLegacyLayout();
    expect(window.localStorage.getItem(LEGACY_SIDEBAR_WIDTH_KEY.primary)).toBe(
      "300",
    );
    expect(toastError).toHaveBeenCalledWith("Layout not saved", {
      description: "locked",
    });
  });

  it("a saved row wins: nothing is imported over it", async () => {
    window.localStorage.setItem(LEGACY_SIDEBAR_WIDTH_KEY.primary, "300");
    const s = await load();
    await s.initWorkbench({ persist: true, client: layoutRowIpc(ROW).client });
    expect(s.workbenchBoot().hadLegacy).toBe(false);
  });

  it("a panel size read from the row is served and written back with it", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc({
      ...ROW,
      sizes: { primary: 300, "kanban.answer.height": 180 },
    });
    await s.initWorkbench({ persist: true, client: ipc.client });
    expect(s.uiSize("kanban.answer.height")).toBe(180);
    expect(s.uiSize("kanban.card-sheet.width")).toBeUndefined();

    // The sheet was never opened this session: its size must survive a
    // write the sidebar makes.
    s.seedSidebar(SIDEBAR);
    s.saveSize("primary", 320);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.row?.sizes).toEqual({
      primary: 320,
      "kanban.answer.height": 180,
    });

    s.saveUiSize("kanban.card-sheet.width", 612.6);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.row?.sizes).toEqual({
      primary: 320,
      "kanban.answer.height": 180,
      "kanban.card-sheet.width": 613,
    });
    expect(s.uiSize("kanban.card-sheet.width")).toBe(613);
  });

  it("where nothing persists, a chosen size still lasts the session", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc();
    await s.initWorkbench({ persist: false, client: ipc.client });
    s.saveUiSize("kanban.answer.height", 200);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(s.uiSize("kanban.answer.height")).toBe(200);
    expect(ipc.sets).toHaveLength(0);
  });

  it("the phone neither reads nor writes a desktop layout", async () => {
    vi.useFakeTimers();
    const s = await load();
    const ipc = layoutRowIpc(ROW);
    await s.initWorkbench({ persist: false, client: ipc.client });
    s.seedSidebar(SIDEBAR);
    s.saveSidebar(SIDEBAR);
    window.dispatchEvent(new Event("pagehide"));
    await s.flushWorkbench();
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(ipc.gets).toBe(0);
    expect(ipc.sets).toHaveLength(0);
  });
});
