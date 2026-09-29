// @vitest-environment jsdom

import type { HyllaClient, WorkbenchLayout } from "@/lib/hylla";
import {
  LEGACY_SIDEBAR_LAYOUT_KEY,
  LEGACY_SIDEBAR_WIDTH_KEY,
} from "@/modules/sidebar/layout";
import type { SidebarLayout } from "@/modules/sidebar/types";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
  minimized: ["board"],
  sizes: { primary: 300 },
};

function fakeClient(over: Partial<HyllaClient> = {}) {
  const set = vi.fn(async (_l: WorkbenchLayout) => {});
  const client = {
    uiLayoutGet: vi.fn(async () => null),
    uiLayoutSet: set,
    ...over,
  } as unknown as HyllaClient;
  return { client, set: (over.uiLayoutSet as typeof set | undefined) ?? set };
}

async function load() {
  vi.resetModules();
  return import("./store");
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

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("workbench store", () => {
  it("serves the saved row to the shell before first render", async () => {
    const s = await load();
    const { client } = fakeClient({ uiLayoutGet: vi.fn(async () => ROW) });
    await s.initWorkbench({ persist: true, client });
    expect(s.workbenchBoot()).toMatchObject({
      row: ROW,
      loadError: null,
      persist: true,
    });
  });

  it("writes the whole row once, after the user stops changing it", async () => {
    vi.useFakeTimers();
    const s = await load();
    const { client, set } = fakeClient();
    await s.initWorkbench({ persist: true, client });
    s.seedSidebar(SIDEBAR);
    s.seedSize("primary", 260);

    s.saveSize("primary", 280.4);
    s.saveSize("primary", 301.6);
    s.saveMain({ order: [TABS_VIEW, "board"], minimized: [] });
    expect(set).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(set).toHaveBeenCalledTimes(1);
    expect(set).toHaveBeenCalledWith({
      version: 1,
      primarySide: "left",
      regions: {
        primary: ["explorer"],
        secondary: ["graph", "board"],
        main: [TABS_VIEW, "board"],
      },
      active: { primary: "explorer", secondary: "board" },
      minimized: [],
      sizes: { primary: 302 },
    });
  });

  it("says a failed save out loud, and the next save still goes", async () => {
    vi.useFakeTimers();
    const s = await load();
    let fail = true;
    const set = vi.fn(async () => {
      if (fail) throw new Error("disk full");
    });
    const { client } = fakeClient({ uiLayoutSet: set });
    await s.initWorkbench({ persist: true, client });
    s.seedSidebar(SIDEBAR);

    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(toastError).toHaveBeenCalledWith("Layout not saved", {
      description: "disk full",
    });

    fail = false;
    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(set).toHaveBeenCalledTimes(2);
    expect(toastError).toHaveBeenCalledTimes(1);
  });

  it("after a failed read, shows the default, says so, and never overwrites the row", async () => {
    vi.useFakeTimers();
    const s = await load();
    const { client, set } = fakeClient({
      uiLayoutGet: vi.fn(async () => {
        throw new Error("corrupt row");
      }),
    });
    await s.initWorkbench({ persist: true, client });
    expect(s.workbenchBoot()).toMatchObject({ row: null, persist: false });

    s.reportLoadError();
    expect(toastError).toHaveBeenCalledWith(
      "Layout not loaded. Using the default.",
      { description: "Changes are not saved this session. corrupt row" },
    );

    s.seedSidebar(SIDEBAR);
    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(set).not.toHaveBeenCalled();
  });

  it("imports the old localStorage layout once, removing it only after the row is saved", async () => {
    window.localStorage.setItem(LEGACY_SIDEBAR_WIDTH_KEY.primary, "300");
    window.localStorage.setItem(LEGACY_SIDEBAR_LAYOUT_KEY, "{}");
    const s = await load();
    const { client, set } = fakeClient();
    await s.initWorkbench({ persist: true, client });
    expect(s.workbenchBoot().hadLegacy).toBe(true);
    s.seedSidebar(SIDEBAR);

    await s.importLegacyLayout();
    expect(set).toHaveBeenCalledTimes(1);
    expect(
      window.localStorage.getItem(LEGACY_SIDEBAR_WIDTH_KEY.primary),
    ).toBeNull();
    expect(window.localStorage.getItem(LEGACY_SIDEBAR_LAYOUT_KEY)).toBeNull();

    await s.importLegacyLayout();
    expect(set).toHaveBeenCalledTimes(1);
  });

  it("keeps the old keys when the import cannot be saved", async () => {
    window.localStorage.setItem(LEGACY_SIDEBAR_WIDTH_KEY.primary, "300");
    const s = await load();
    const { client } = fakeClient({
      uiLayoutSet: vi.fn(async () => {
        throw new Error("locked");
      }),
    });
    await s.initWorkbench({ persist: true, client });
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
    const { client } = fakeClient({ uiLayoutGet: vi.fn(async () => ROW) });
    await s.initWorkbench({ persist: true, client });
    expect(s.workbenchBoot().hadLegacy).toBe(false);
  });

  it("a panel size read from the row is served and written back with it", async () => {
    vi.useFakeTimers();
    const s = await load();
    const { client, set } = fakeClient({
      uiLayoutGet: vi.fn(async () => ({
        ...ROW,
        sizes: { primary: 300, "kanban.answer.height": 180 },
      })),
    });
    await s.initWorkbench({ persist: true, client });
    expect(s.uiSize("kanban.answer.height")).toBe(180);
    expect(s.uiSize("kanban.card-sheet.width")).toBeUndefined();

    // The sheet was never opened this session: its size must survive a
    // write the sidebar makes.
    s.seedSidebar(SIDEBAR);
    s.saveSize("primary", 320);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(set).toHaveBeenLastCalledWith(
      expect.objectContaining({
        sizes: { primary: 320, "kanban.answer.height": 180 },
      }),
    );

    s.saveUiSize("kanban.card-sheet.width", 612.6);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(set).toHaveBeenLastCalledWith(
      expect.objectContaining({
        sizes: {
          primary: 320,
          "kanban.answer.height": 180,
          "kanban.card-sheet.width": 613,
        },
      }),
    );
    expect(s.uiSize("kanban.card-sheet.width")).toBe(613);
  });

  it("where nothing persists, a chosen size still lasts the session", async () => {
    vi.useFakeTimers();
    const s = await load();
    const { client, set } = fakeClient();
    await s.initWorkbench({ persist: false, client });
    s.saveUiSize("kanban.answer.height", 200);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(s.uiSize("kanban.answer.height")).toBe(200);
    expect(set).not.toHaveBeenCalled();
  });

  it("the phone neither reads nor writes a desktop layout", async () => {
    vi.useFakeTimers();
    const s = await load();
    const { client, set } = fakeClient();
    await s.initWorkbench({ persist: false, client });
    s.seedSidebar(SIDEBAR);
    s.saveSidebar(SIDEBAR);
    await vi.advanceTimersByTimeAsync(s.SAVE_QUIET_MS);
    expect(client.uiLayoutGet).not.toHaveBeenCalled();
    expect(set).not.toHaveBeenCalled();
  });
});
