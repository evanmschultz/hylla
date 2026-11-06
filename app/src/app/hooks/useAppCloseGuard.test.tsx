// @vitest-environment jsdom

import type { UnsavedDraft } from "@/features/kanban/boardDraft";
import { DeviceDrafts, type StoreRecord } from "@/lib/deviceDrafts";
import { installDeviceDrafts, writeParts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import { mockIPC } from "@tauri-apps/api/mocks";
import type { Tab } from "@/modules/tabs";
import {
  clearLayoutRowIpc,
  deferredLayoutWrite,
  layoutRowIpc,
} from "@/modules/workbench/layoutIpc.test-support";
import {
  chooseView,
  flushWorkbench,
  initWorkbench,
  seedChosen,
  seedSidebar,
} from "@/modules/workbench/store";
import { act, cleanup, renderHook } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type QuitClient,
  type QuitReason,
  quitReasonOf,
  tauriQuitClient,
  useAppCloseGuard,
} from "./useAppCloseGuard";

afterEach(async () => {
  cleanup();
  await initWorkbench({ persist: false });
  clearLayoutRowIpc();
  vi.restoreAllMocks();
});

async function layout(scheduleWrite = true) {
  const ipc = layoutRowIpc();
  await initWorkbench({ persist: true, client: ipc.client });
  seedSidebar({
    primarySide: "left",
    groups: { primary: ["explorer", "terminals"], secondary: [] },
    active: { primary: "terminals", secondary: null },
  });
  if (scheduleWrite) chooseView("primary", "terminals");
  else seedChosen("primary", "terminals");
  return ipc;
}

/** A pending write has reached IPC even though it has not saved a row yet. */
function recordLayoutWrites() {
  const boundary = window as unknown as {
    __TAURI_INTERNALS__: {
      invoke: (command: string, ...args: unknown[]) => Promise<unknown>;
    };
  };
  const invoke = vi.spyOn(boundary.__TAURI_INTERNALS__, "invoke");
  return () =>
    invoke.mock.calls.filter(([command]) => command === "hylla_ui_layout_set");
}

const DIRTY: Tab = {
  id: 3,
  kind: "editor",
  title: "a.md",
  path: "/w/a.md",
  dirty: true,
  preview: false,
  spaceId: "default",
};

/** A desktop whose asks the test raises, recording what the page told it. */
function desktop(ending: () => Promise<number>) {
  const told: string[] = [];
  const asks: Record<string, () => void> = {};
  let system: ((reason: QuitReason) => void) | null = null;
  const client: QuitClient = {
    onCloseRequested: async (ask) => {
      asks.close = ask;
      told.push("listen close");
      return () => told.push("unlisten close");
    },
    onQuitAsked: async (ask) => {
      asks.quit = () => ask("quit");
      system = ask;
      told.push("listen quit");
      return () => told.push("unlisten quit");
    },
    ready: async () => {
      told.push("ready");
    },
    endingTerminals: ending,
    // The real store's write, over the layout row's IPC the test holds.
    flushLayout: () => flushWorkbench({ reportError: "caller" }),
    flushDrafts: vi.fn(async (): Promise<UnsavedDraft[]> => []),
    unsavedDrafts: vi.fn((): UnsavedDraft[] => []),
    // Long enough that a write the test holds is never cut off by the bound;
    // the tests of the bound shorten it.
    saveWithinMs: 60_000,
    quit: vi.fn(async () => {
      told.push("quit");
    }),
    cancelled: async () => {
      told.push("cancelled");
    },
  };
  /** The Mac's own quit, carrying its reason. */
  const systemQuit = (reason: QuitReason) => {
    if (!system) throw new Error("nothing listens for the quit");
    system(reason);
  };
  return { client, told, asks, systemQuit };
}

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("useAppCloseGuard", () => {
  it("drains the final device generation before acknowledging quit", async () => {
    await initWorkbench({ persist: false });
    const first = deferredLayoutWrite();
    const final = deferredLayoutWrite();
    const attempted: StoreRecord[] = [];
    const persisted = new Map<string, StoreRecord>();
    const acknowledged: (StoreRecord | undefined)[] = [];
    const key = "comment/quit-drain";
    // Only native transport is replaced: the client, device queue, field writes
    // and quit's production flush remain real. Disk durability needs a native tier.
    mockIPC(async (command, args) => {
      if (command === "hylla_recovery_load") {
        return { epoch: 17, records: [], unreadable: [] };
      }
      if (command === "hylla_recovery_write") {
        const record = structuredClone(
          (args as { record: StoreRecord }).record,
        );
        attempted.push(record);
        await (attempted.length === 1 ? first.promise : final.promise);
        persisted.set(record.key, structuredClone(record));
        return { kind: "written" };
      }
      if (command === "app_quit") {
        acknowledged.push(structuredClone(persisted.get(key)));
        return null;
      }
      throw new Error(`unanswered command: ${command}`);
    });
    const drafts = new DeviceDrafts(
      createHyllaClient({ transport: { kind: "tauri" } }),
    );
    installDeviceDrafts(drafts);
    await drafts.load();
    const { client, asks } = desktop(async () => 0);
    client.flushDrafts = tauriQuitClient.flushDrafts;
    client.unsavedDrafts = tauriQuitClient.unsavedDrafts;
    client.quit = tauriQuitClient.quit;
    const { result, unmount } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    const body = {
      text: "Final words with [Plan](./ref/plan)",
      to: JSON.stringify({ names: ["orch", "builder"], seen: null }),
      links: JSON.stringify([
        {
          key: "plan",
          target: { kind: "card", id: "hylla.work@main/card/plan" },
        },
      ]),
    };
    const expected: StoreRecord = {
      key,
      generation: { epoch: 17, seq: 2 },
      body,
    };
    try {
      writeParts(key, [["text", "earlier words"]]);
      writeParts(key, Object.entries(body));
      expect(attempted).toEqual([
        {
          key,
          generation: { epoch: 17, seq: 1 },
          body: { text: "earlier words" },
        },
      ]);
      expect(drafts.read(key)).toEqual(body);
      await settle();
      await act(async () => asks.quit());
      let done!: Promise<void>;
      act(() => {
        done = result.current.confirmAppClose();
      });
      await settle();
      expect.soft(acknowledged).toEqual([]);
      expect.soft(result.current.appCloseSaving).toBe(true);
      await act(async () => first.resolve());
      await settle();
      expect(attempted).toEqual([
        {
          key,
          generation: { epoch: 17, seq: 1 },
          body: { text: "earlier words" },
        },
        expected,
      ]);
      expect(persisted.get(key)?.generation.seq).toBe(1);
      expect.soft(acknowledged).toEqual([]);
      await act(async () => {
        final.resolve();
        await drafts.flush();
        await done;
      });
      expect(persisted.get(key)).toEqual(expected);
      expect(drafts.state(key)).toEqual({
        kind: "kept",
        generation: expected.generation,
      });
      expect(acknowledged).toEqual([expected]);
      expect(result.current.pendingAppClose).toBeNull();
    } finally {
      unmount();
      first.resolve();
      final.resolve();
      await drafts.flush();
      installDeviceDrafts(null);
    }
  });

  it("counts only dirty editors among supported tab kinds", async () => {
    const { client, asks } = desktop(async () => 2);
    const clean: Tab = {
      ...DIRTY,
      id: 4,
      kind: "editor",
      path: "/w/b.md",
      dirty: false,
      preview: false,
    };
    const graph: Tab = {
      id: 5,
      kind: "graph",
      title: "Graph",
      spaceId: "default",
    };
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [DIRTY, clean, graph] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    expect(result.current.pendingAppClose).toEqual({
      reason: "quit",
      dirtyEditors: 1,
      endingTerminals: 2,
      countError: undefined,
    });
  });

  it("does not attempt a write without a live unanswered question", async () => {
    const ipc = await layout(false);
    const writes = recordLayoutWrites();
    const { client, asks } = desktop(async () => 0);
    const { result, unmount } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => result.current.confirmAppClose());
    expect(writes()).toHaveLength(0);
    expect(client.quit).not.toHaveBeenCalled();

    await act(async () => asks.quit());
    act(() => result.current.cancelAppClose());
    await act(async () => result.current.confirmAppClose());
    expect(writes()).toHaveLength(0);
    expect(client.quit).not.toHaveBeenCalled();

    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(writes()).toHaveLength(1);
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(client.quit).toHaveBeenCalledTimes(1);
    await act(async () => result.current.confirmAppClose());
    expect(writes()).toHaveLength(1);

    await act(async () => asks.quit());
    const confirm = result.current.confirmAppClose;
    unmount();
    await act(async () => confirm());
    expect(writes()).toHaveLength(1);
    expect(client.quit).toHaveBeenCalledTimes(1);
  });

  it("ignores an old terminal count resolved while disabled, then accepts a fresh ask", async () => {
    const old = deferredLayoutWrite();
    let counts = 0;
    const { client, asks, systemQuit } = desktop(async () => {
      counts += 1;
      if (counts === 1) {
        await old.promise;
        return 9;
      }
      return 2;
    });
    const tabs = { current: [DIRTY] };
    const { result, rerender } = renderHook(
      ({ enabled }) => useAppCloseGuard(tabs, { client, enabled }),
      { initialProps: { enabled: true } },
    );
    await settle();
    act(() => asks.quit());
    expect(counts).toBe(1);
    expect(result.current.pendingAppClose).toBeNull();
    rerender({ enabled: false });
    await act(async () => old.resolve());
    expect(result.current.pendingAppClose).toBeNull();
    rerender({ enabled: true });
    await settle();
    expect(result.current.pendingAppClose).toBeNull();
    await act(async () => systemQuit("restart"));
    expect(counts).toBe(2);
    expect(result.current.pendingAppClose).toEqual({
      reason: "restart",
      dirtyEditors: 1,
      endingTerminals: 2,
      countError: undefined,
    });
  });

  it.each([
    ["cancel", "success"],
    ["cancel", "failure"],
    ["disable", "success"],
    ["disable", "failure"],
  ] as const)("isolates the new pending confirmation after %s when the old save ends with %s", async (stop, outcome) => {
    const ipc = await layout(false);
    const writes = recordLayoutWrites();
    const error = vi.spyOn(console, "error");
    const old = deferredLayoutWrite();
    ipc.waitSet = old.promise;
    ipc.failSet = outcome === "failure" ? "old save failed" : null;
    const { client, asks, systemQuit } = desktop(async () => 0);
    const tabs = { current: [] as Tab[] };
    const { result, rerender } = renderHook(
      ({ enabled }) => useAppCloseGuard(tabs, { client, enabled }),
      { initialProps: { enabled: true } },
    );
    await settle();
    await act(async () => asks.quit());
    let oldDone!: Promise<void>;
    act(() => {
      oldDone = result.current.confirmAppClose();
    });
    await settle();
    expect(writes()).toHaveLength(1);
    expect(ipc.sets).toHaveLength(0);
    if (stop === "cancel") {
      act(() => result.current.cancelAppClose());
    } else {
      rerender({ enabled: false });
      rerender({ enabled: true });
      await settle();
    }
    tabs.current = [DIRTY];
    await act(async () => systemQuit("restart"));
    const next = result.current.pendingAppClose;
    expect(next).toMatchObject({ reason: "restart", dirtyEditors: 1 });
    const fresh = deferredLayoutWrite();
    ipc.waitSet = fresh.promise;
    let freshDone!: Promise<void>;
    act(() => {
      freshDone = result.current.confirmAppClose();
    });
    await settle();
    // The store serializes real writes; the fresh one waits behind the old one.
    expect(writes()).toHaveLength(1);
    await act(async () => {
      old.resolve();
      await oldDone;
    });
    await settle();
    expect(writes()).toHaveLength(2);
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.pendingAppClose).toBe(next);
    expect(result.current.appCloseError).toBeNull();
    expect(error).not.toHaveBeenCalled();

    act(() => {
      void result.current.confirmAppClose();
      void result.current.confirmAppClose();
    });
    await settle();
    expect(writes()).toHaveLength(2);
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.pendingAppClose).toBe(next);
    ipc.failSet = null;
    await act(async () => {
      fresh.resolve();
      await freshDone;
    });
    await settle();
    expect(writes()).toHaveLength(2);
    expect(ipc.sets).toHaveLength(outcome === "success" ? 2 : 1);
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(client.quit).toHaveBeenCalledTimes(1);
    expect(result.current.pendingAppClose).toBeNull();
    expect(result.current.appCloseError).toBeNull();
  });

  it("awaits the real layout write before quitting and ignores repeated Quit", async () => {
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const { client, asks } = desktop(async () => 0);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
      void result.current.confirmAppClose();
    });
    await settle();
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.pendingAppClose).not.toBeNull();
    await act(async () => {
      gate.resolve();
      await done;
    });
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(ipc.sets).toHaveLength(1);
    expect(client.quit).toHaveBeenCalledTimes(1);
    expect(result.current.pendingAppClose).toBeNull();
  });

  it.each([
    "stable",
    "replaced",
  ] as const)("keeps a pending save alive when the %s tab ref rerenders", async (identity) => {
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const { client, asks, told } = desktop(async () => 0);
    const tabs = { current: [] as Tab[] };
    const { result, rerender } = renderHook(
      ({ dirty }) => {
        tabs.current = dirty ? [DIRTY] : [];
        return useAppCloseGuard(
          identity === "stable" ? tabs : { current: tabs.current },
          { client },
        );
      },
      { initialProps: { dirty: false } },
    );
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
    });
    await settle();
    rerender({ dirty: true });
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.pendingAppClose).not.toBeNull();
    expect(told).toEqual(["listen close", "listen quit", "ready"]);
    await act(async () => {
      gate.resolve();
      await done;
    });
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(ipc.sets).toHaveLength(1);
    expect(client.quit).toHaveBeenCalledTimes(1);
    await act(async () => asks.quit());
    expect(result.current.pendingAppClose?.dirtyEditors).toBe(1);
  });

  it("says a failed layout save, and Quit then quits with no second wait", async () => {
    const toastError = vi.spyOn(toast, "error");
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const ipc = await layout();
    // As a settings.db the app can no longer write answers every write.
    ipc.failSet = "attempt to write a readonly database";
    const { client, asks, told } = desktop(async () => 0);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.pendingAppClose).not.toBeNull();
    expect(result.current.appCloseNotSaved).toEqual({
      layout: expect.stringContaining("attempt to write a readonly database"),
      drafts: [],
    });
    expect(result.current.appCloseError).toBeNull();
    expect(result.current.appCloseSaving).toBe(false);
    expect(error).toHaveBeenCalledWith(
      "quit: not saved:",
      expect.stringContaining("readonly database"),
    );
    expect(toastError).not.toHaveBeenCalled();
    // Told, the person's Quit quits: the store is not asked again.
    const writes = recordLayoutWrites();
    await act(async () => result.current.confirmAppClose());
    expect(writes()).toHaveLength(0);
    expect(client.quit).toHaveBeenCalledTimes(1);
    expect(result.current.pendingAppClose).toBeNull();

    // A new question starts with nothing told; Cancel forgets what was.
    await act(async () => asks.quit());
    expect(result.current.appCloseNotSaved).toBeNull();
    await act(async () => result.current.confirmAppClose());
    expect(result.current.appCloseNotSaved).not.toBeNull();
    act(() => result.current.cancelAppClose());
    expect(result.current.pendingAppClose).toBeNull();
    expect(result.current.appCloseNotSaved).toBeNull();
    expect(told.filter((entry) => entry === "cancelled")).toHaveLength(1);
    // Asked again after Cancel, Quit saves again, and a store back quits.
    ipc.failSet = null;
    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(writes()).toHaveLength(2);
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(client.quit).toHaveBeenCalledTimes(2);
  });

  it("a question is never shown saving before its Quit, Cancel mid-save included", async () => {
    const { client, asks } = desktop(async () => 0);
    vi.mocked(client.flushDrafts).mockImplementationOnce(
      () => new Promise<UnsavedDraft[]>(() => {}),
    );
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    expect(result.current.appCloseSaving).toBe(false);
    act(() => {
      void result.current.confirmAppClose();
    });
    expect(result.current.appCloseSaving).toBe(true);
    act(() => result.current.cancelAppClose());
    await act(async () => asks.quit());
    expect(result.current.appCloseSaving).toBe(false);
    expect(client.quit).not.toHaveBeenCalled();
  });

  it("stops waiting for a layout write that never ends, and says so", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const ipc = await layout();
    // Never answered while the quit waits; let go at the end, as the store's
    // writes queue behind it for the next test.
    const stuck = deferredLayoutWrite();
    ipc.waitSet = stuck.promise;
    const { client, asks } = desktop(async () => 0);
    client.saveWithinMs = 50;
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
    });
    expect(result.current.appCloseSaving).toBe(true);
    await act(() => done);
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.appCloseSaving).toBe(false);
    expect(result.current.appCloseNotSaved).toEqual({
      layout: "No answer within 0.05 s.",
      drafts: [],
    });
    await act(async () => result.current.confirmAppClose());
    expect(client.quit).toHaveBeenCalledOnce();
    await act(async () => {
      stuck.resolve();
      await stuck.promise;
    });
  });

  it.each([
    "cancel",
    "unmount",
  ])("does not quit after %s while saving", async (stop) => {
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const { client, asks } = desktop(async () => 0);
    const tabs = { current: [] as Tab[] };
    const { result, unmount } = renderHook(() =>
      useAppCloseGuard(tabs, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
    });
    await settle();
    act(() => {
      if (stop === "cancel") result.current.cancelAppClose();
      else unmount();
    });
    await act(async () => {
      gate.resolve();
      await done;
    });
    expect(client.quit).not.toHaveBeenCalled();
  });

  it.each([
    ["save", "success"],
    ["save", "failure"],
    ["native quit", "success"],
    ["native quit", "failure"],
  ] as const)("keeps a new question when the cancelled %s ends with %s", async (stage, outcome) => {
    const toastError = vi.spyOn(toast, "error");
    const ipc = await layout();
    const old = deferredLayoutWrite();
    const { client, asks, told, systemQuit } = desktop(async () => 0);
    if (stage === "save") {
      ipc.waitSet = old.promise;
      ipc.failSet = outcome === "failure" ? "old save failed" : null;
    } else {
      vi.mocked(client.quit).mockImplementationOnce(async () => {
        await old.promise;
        if (outcome === "failure") throw new Error("old quit failed");
      });
    }
    const tabs = { current: [] as Tab[] };
    const { result } = renderHook(() => useAppCloseGuard(tabs, { client }));
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
    });
    await settle();
    const priorQuits = stage === "native quit" ? 1 : 0;
    expect(client.quit).toHaveBeenCalledTimes(priorQuits);
    act(() => result.current.cancelAppClose());
    tabs.current = [DIRTY];
    await act(async () => systemQuit("restart"));
    const next = result.current.pendingAppClose;
    expect(next).toMatchObject({ reason: "restart", dirtyEditors: 1 });
    await act(async () => {
      old.resolve();
      await done;
    });
    expect(client.quit).toHaveBeenCalledTimes(priorQuits);
    expect(result.current.pendingAppClose).toBe(next);
    expect(result.current.appCloseError).toBeNull();
    expect(toastError).not.toHaveBeenCalled();
    expect(told.filter((entry) => entry === "cancelled")).toHaveLength(1);

    ipc.failSet = null;
    const fresh = deferredLayoutWrite();
    ipc.waitSet = fresh.promise;
    act(() => {
      done = result.current.confirmAppClose();
    });
    await settle();
    expect(client.quit).toHaveBeenCalledTimes(priorQuits);
    expect(result.current.pendingAppClose).toBe(next);
    await act(async () => {
      fresh.resolve();
      await done;
    });
    expect(client.quit).toHaveBeenCalledTimes(priorQuits + 1);
    expect(result.current.pendingAppClose).toBeNull();
    expect(result.current.appCloseError).toBeNull();
  });

  it("quits only once the drafts owed to the board are saved", async () => {
    const { client, asks } = desktop(async () => 0);
    let saved!: () => void;
    vi.mocked(client.flushDrafts).mockImplementationOnce(
      () =>
        new Promise<UnsavedDraft[]>((r) => {
          saved = () => r([]);
        }),
    );
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
    });
    await settle();
    expect(client.flushDrafts).toHaveBeenCalledOnce();
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.appCloseSaving).toBe(true);
    await act(async () => {
      saved();
      await done;
    });
    expect(client.quit).toHaveBeenCalledOnce();
    expect(result.current.appCloseError).toBeNull();
    expect(result.current.appCloseNotSaved).toBeNull();
  });

  const LEFT: UnsavedDraft = {
    id: "hylla.work@main/card/plan|",
    what: "Your comment on “Plan”",
    why: "The board had not answered its save.",
  };

  it("past the bound, says which drafts the board does not hold, then Quit quits", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { client, asks } = desktop(async () => 0);
    client.saveWithinMs = 50;
    vi.mocked(client.flushDrafts).mockImplementationOnce(
      () => new Promise<UnsavedDraft[]>(() => {}),
    );
    vi.mocked(client.unsavedDrafts).mockReturnValue([LEFT]);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.appCloseNotSaved).toEqual({
      layout: null,
      drafts: [LEFT],
    });
    expect(error).toHaveBeenCalledExactlyOnceWith(
      "quit: not saved:",
      expect.stringContaining("had not answered its save"),
    );
    // The second Quit waits for nothing: the bound is never paid twice.
    await act(async () => result.current.confirmAppClose());
    expect(client.flushDrafts).toHaveBeenCalledOnce();
    expect(client.quit).toHaveBeenCalledOnce();
  });

  it("says the drafts a flush that ended could not save, and never quits on them unasked", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { client, asks } = desktop(async () => 0);
    vi.mocked(client.flushDrafts).mockResolvedValueOnce([LEFT]);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(client.quit).not.toHaveBeenCalled();
    expect(result.current.appCloseNotSaved?.drafts).toEqual([LEFT]);
  });

  it("a flush that throws is said as what the boxes hold, not as a quit failure", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { client, asks } = desktop(async () => 0);
    vi.mocked(client.flushDrafts).mockRejectedValueOnce(new Error("boom"));
    vi.mocked(client.unsavedDrafts).mockReturnValue([LEFT]);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(result.current.appCloseError).toBeNull();
    expect(result.current.appCloseNotSaved?.drafts).toEqual([
      LEFT,
      { id: "draft/save", what: "The drafts' save", why: "boom" },
    ]);
  });

  it("shows a native quit failure and clears it for a new question", async () => {
    await layout();
    const error = vi.spyOn(console, "error");
    const refused = new Error("quit refused");
    const { client, asks } = desktop(async () => 0);
    vi.mocked(client.quit).mockRejectedValueOnce(refused);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    await act(async () => result.current.confirmAppClose());
    expect(result.current.pendingAppClose).not.toBeNull();
    expect(result.current.appCloseError).toBe("Error: quit refused");
    expect(error).toHaveBeenCalledExactlyOnceWith("quit failed:", refused);
    await act(async () => asks.close());
    expect(result.current.appCloseError).toBeNull();
  });

  it.each([
    "cancel",
    "unmount",
  ])("ignores a late save failure after %s", async (stop) => {
    const toastError = vi.spyOn(toast, "error");
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    ipc.failSet = "late disk failure";
    const { client, asks } = desktop(async () => 0);
    const { result, unmount } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    let done!: Promise<void>;
    act(() => {
      done = result.current.confirmAppClose();
    });
    await settle();
    act(() => {
      if (stop === "cancel") result.current.cancelAppClose();
      else unmount();
    });
    await act(async () => {
      gate.resolve();
      await done;
    });
    expect(result.current.appCloseError).toBeNull();
    expect(client.quit).not.toHaveBeenCalled();
    expect(toastError).not.toHaveBeenCalled();
    if (stop === "cancel") {
      expect(result.current.pendingAppClose).toBeNull();
    }
  });

  it("tells the app it asks only once both the close and the quit are heard", async () => {
    const { client, told } = desktop(async () => 0);
    const { unmount } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    expect(told).toEqual(["listen close", "listen quit", "ready"]);
    expect(document.documentElement.dataset.quitGuard).toBe("armed");
    unmount();
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
  });

  it("asks on a window close and on a quit, every time, and Quit quits", async () => {
    const { client, told, asks } = desktop(async () => 1);
    const tabs = { current: [DIRTY] };
    const { result } = renderHook(() => useAppCloseGuard(tabs, { client }));
    await settle();
    for (const way of ["close", "quit"]) {
      await act(async () => asks[way]());
      expect(result.current.pendingAppClose).toEqual({
        reason: "quit",
        dirtyEditors: 1,
        endingTerminals: 1,
        countError: undefined,
      });
      // The Cancel button, then the dialog closing: one Cancel.
      act(() => result.current.cancelAppClose());
      act(() => result.current.cancelAppClose());
      expect(result.current.pendingAppClose).toBeNull();
    }
    // Nothing dirty, nothing ending: still asked.
    tabs.current = [];
    const quiet = desktop(async () => 0);
    const second = renderHook(() =>
      useAppCloseGuard(tabs, { client: quiet.client }),
    );
    await settle();
    await act(async () => quiet.asks.quit());
    expect(second.result.current.pendingAppClose).toEqual({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: 0,
      countError: undefined,
    });
    await act(async () => second.result.current.confirmAppClose());
    // The dialog closing after Quit is no Cancel.
    act(() => second.result.current.cancelAppClose());
    expect(quiet.told).toContain("quit");
    expect(second.result.current.pendingAppClose).toBeNull();
    expect(told).not.toContain("quit");
    // Each Cancel tells the app, so it forgets the frame kept for a quit.
    expect(told.filter((t) => t === "cancelled")).toHaveLength(2);
    expect(quiet.told).not.toContain("cancelled");
  });

  it("still asks when the terminal count fails, and says why", async () => {
    const { client, asks } = desktop(async () => {
      throw new Error("no daemon");
    });
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    await act(async () => asks.quit());
    expect(result.current.pendingAppClose).toEqual({
      reason: "quit",
      dirtyEditors: 0,
      endingTerminals: null,
      countError: "Error: no daemon",
    });
  });

  // DL-653 item 2: the question must know a shutdown from a quit to say
  // whether the terminals end.
  it("carries the Mac's reason for a shutdown, restart or logout into the question", async () => {
    const { client, systemQuit } = desktop(async () => 0);
    const { result } = renderHook(() =>
      useAppCloseGuard({ current: [] }, { client }),
    );
    await settle();
    for (const reason of ["shutdown", "restart", "logout"] as const) {
      await act(async () => systemQuit(reason));
      expect(result.current.pendingAppClose?.reason).toBe(reason);
      act(() => result.current.cancelAppClose());
    }
  });

  it("reads the app's reason words, and a missing reason as a quit", () => {
    for (const word of ["quit", "shutdown", "restart", "logout"]) {
      expect(quitReasonOf(word)).toBe(word);
    }
    expect(quitReasonOf(null)).toBe("quit");
    expect(quitReasonOf(undefined)).toBe("quit");
  });

  it("listens to nothing and arms nothing where it is off", async () => {
    const { client, told } = desktop(async () => 0);
    renderHook(() =>
      useAppCloseGuard({ current: [] }, { enabled: false, client }),
    );
    await settle();
    expect(told).toEqual([]);
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
  });
});
