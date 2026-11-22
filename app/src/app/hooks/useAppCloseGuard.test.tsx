// @vitest-environment jsdom

import type { UnsavedDraft } from "@/features/kanban/boardDraft";
import { DeviceDrafts, type StoreRecord } from "@/lib/deviceDrafts";
import { installDeviceDrafts, writeParts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import {
  clearLayoutRowIpc,
  deferredLayoutWrite,
  layoutRowIpc,
} from "@/modules/workbench/layoutIpc.test-support";
import {
  chooseView,
  flushWorkbench,
  initWorkbench,
  seedSidebar,
} from "@/modules/workbench/store";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type QuitClient,
  tauriQuitClient,
  useAppCloseGuard,
} from "./useAppCloseGuard";

afterEach(async () => {
  cleanup();
  await initWorkbench({ persist: false });
  clearLayoutRowIpc();
  vi.restoreAllMocks();
});

/** A layout with one change the store has not written yet. */
async function layout() {
  const ipc = layoutRowIpc();
  await initWorkbench({ persist: true, client: ipc.client });
  seedSidebar({
    primarySide: "left",
    groups: { primary: ["explorer", "terminals"], secondary: [] },
    active: { primary: "terminals", secondary: null },
  });
  chooseView("primary", "terminals");
  return ipc;
}

/** A desktop whose quits the test raises, recording what the page told it. */
function desktop() {
  const told: string[] = [];
  const asks: Record<"close" | "quit", () => void> = {
    close: () => {
      throw new Error("nothing listens for the close");
    },
    quit: () => {
      throw new Error("nothing listens for the quit");
    },
  };
  const client: QuitClient = {
    onCloseRequested: async (quit) => {
      asks.close = quit;
      told.push("listen close");
      return () => told.push("unlisten close");
    },
    onQuitAsked: async (quit) => {
      asks.quit = quit;
      told.push("listen quit");
      return () => told.push("unlisten quit");
    },
    ready: async () => {
      told.push("ready");
    },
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
  };
  return { client, told, asks };
}

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

/** Waits until the page has told the app to quit `times` times. */
async function quits(client: QuitClient, times = 1) {
  await vi.waitFor(() => expect(client.quit).toHaveBeenCalledTimes(times));
  // The quit's own end, which frees the next one.
  await settle();
}

const LEFT: UnsavedDraft = {
  id: "hylla.work@main/card/plan|",
  what: "Your comment on “Plan”",
  why: "The board had not answered its save.",
};

describe("useAppCloseGuard", () => {
  it("drains the final device generation before telling the app to quit", async () => {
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
    const { client, asks } = desktop();
    client.flushDrafts = tauriQuitClient.flushDrafts;
    client.unsavedDrafts = tauriQuitClient.unsavedDrafts;
    client.quit = tauriQuitClient.quit;
    const { unmount } = renderHook(() => useAppCloseGuard({ client }));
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
      act(() => asks.quit());
      await settle();
      expect.soft(acknowledged).toEqual([]);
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
      });
      await vi.waitFor(() => expect(acknowledged).toEqual([expected]));
      expect(persisted.get(key)).toEqual(expected);
      expect(drafts.state(key)).toEqual({
        kind: "kept",
        generation: expected.generation,
      });
    } finally {
      unmount();
      first.resolve();
      final.resolve();
      await drafts.flush();
      installDeviceDrafts(null);
    }
  });

  it.each([
    "close",
    "quit",
  ] as const)("on a %s, saves the layout and the drafts, then quits, and asks nothing", async (how) => {
    const toastError = vi.spyOn(toast, "error");
    const error = vi.spyOn(console, "error");
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const { client, asks } = desktop();
    const { result } = renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks[how]());
    await settle();
    // The app holds the quit while the page saves.
    expect(client.flushDrafts).toHaveBeenCalledOnce();
    expect(client.quit).not.toHaveBeenCalled();
    await act(async () => gate.resolve());
    await quits(client);
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(ipc.sets).toHaveLength(1);
    // No question, no words: the hook hands the page nothing to show.
    expect(result.current).toBeUndefined();
    expect(document.querySelector('[role="alertdialog"]')).toBeNull();
    expect(toastError).not.toHaveBeenCalled();
    expect(error).not.toHaveBeenCalled();
  });

  it("ignores a quit asked again while one is in flight", async () => {
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const { client, asks } = desktop();
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => {
      asks.quit();
      asks.close();
      asks.quit();
    });
    await settle();
    expect(client.quit).not.toHaveBeenCalled();
    await act(async () => gate.resolve());
    await quits(client);
    expect(client.flushDrafts).toHaveBeenCalledOnce();
    expect(ipc.sets).toHaveLength(1);
  });

  it("a quit in flight still quits after the page's hook is gone", async () => {
    const ipc = await layout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const { client, asks } = desktop();
    const { unmount } = renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await settle();
    unmount();
    await act(async () => gate.resolve());
    // The app cancelled its own quit to wait for this one.
    await quits(client);
  });

  it("quits anyway when the layout save fails, and logs what was not saved", async () => {
    const toastError = vi.spyOn(toast, "error");
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const ipc = await layout();
    // As a settings.db the app can no longer write answers every write.
    ipc.failSet = "attempt to write a readonly database";
    const { client, asks } = desktop();
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await quits(client);
    expect(error).toHaveBeenCalledWith(
      "quit: not saved:",
      expect.stringContaining("readonly database"),
    );
    // The app's log keeps the line: the page's console ends with the app.
    expect(client.quit).toHaveBeenCalledWith(
      expect.stringContaining("readonly database"),
    );
    expect(toastError).not.toHaveBeenCalled();
  });

  it("quits anyway past the bound when the layout write never ends, and logs it", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const ipc = await layout();
    // Never answered while the quit waits; let go at the end, as the store's
    // writes queue behind it for the next test.
    const stuck = deferredLayoutWrite();
    ipc.waitSet = stuck.promise;
    const { client, asks } = desktop();
    client.saveWithinMs = 50;
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await quits(client);
    expect(error).toHaveBeenCalledExactlyOnceWith(
      "quit: not saved:",
      JSON.stringify({ layout: "No answer within 0.05 s.", drafts: [] }),
    );
    await act(async () => {
      stuck.resolve();
      await stuck.promise;
    });
  });

  it("quits anyway past the bound when the drafts' save never ends, and logs which", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { client, asks } = desktop();
    client.saveWithinMs = 50;
    vi.mocked(client.flushDrafts).mockImplementationOnce(
      () => new Promise<UnsavedDraft[]>(() => {}),
    );
    vi.mocked(client.unsavedDrafts).mockReturnValue([LEFT]);
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await quits(client);
    expect(error).toHaveBeenCalledExactlyOnceWith(
      "quit: not saved:",
      JSON.stringify({ layout: null, drafts: [LEFT] }),
    );
    expect(client.flushDrafts).toHaveBeenCalledOnce();
  });

  it("quits anyway with drafts a flush that ended could not save, and logs them", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { client, asks } = desktop();
    vi.mocked(client.flushDrafts).mockResolvedValueOnce([LEFT]);
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await quits(client);
    expect(error).toHaveBeenCalledExactlyOnceWith(
      "quit: not saved:",
      JSON.stringify({ layout: null, drafts: [LEFT] }),
    );
  });

  it("quits anyway when the drafts' save throws, and logs what the boxes hold", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { client, asks } = desktop();
    vi.mocked(client.flushDrafts).mockRejectedValueOnce(new Error("boom"));
    vi.mocked(client.unsavedDrafts).mockReturnValue([LEFT]);
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await quits(client);
    expect(error).toHaveBeenCalledWith(
      "quit: not saved:",
      JSON.stringify({
        layout: null,
        drafts: [
          LEFT,
          { id: "draft/save", what: "The drafts' save", why: "boom" },
        ],
      }),
    );
  });

  it("logs a quit the app refused, and the next quit tries again", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const refused = new Error("quit refused");
    const { client, asks } = desktop();
    vi.mocked(client.quit).mockRejectedValueOnce(refused);
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    act(() => asks.quit());
    await quits(client);
    expect(error).toHaveBeenCalledExactlyOnceWith("quit failed:", refused);
    act(() => asks.close());
    await quits(client, 2);
    expect(client.flushDrafts).toHaveBeenCalledTimes(2);
  });

  it("tells the app it saves before a quit only once both quits are heard", async () => {
    const { client, told } = desktop();
    const { unmount } = renderHook(() => useAppCloseGuard({ client }));
    await settle();
    expect(told).toEqual(["listen close", "listen quit", "ready"]);
    expect(document.documentElement.dataset.quitGuard).toBe("armed");
    unmount();
    await settle();
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
    expect(told).toEqual([
      "listen close",
      "listen quit",
      "ready",
      "unlisten close",
      "unlisten quit",
    ]);
  });

  it("logs an app that could not be told, and shows nothing", async () => {
    const toastError = vi.spyOn(toast, "error");
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const refused = new Error("no such command");
    const { client } = desktop();
    client.ready = async () => {
      throw refused;
    };
    renderHook(() => useAppCloseGuard({ client }));
    await settle();
    expect(error).toHaveBeenCalledExactlyOnceWith(
      "quit saves not armed:",
      refused,
    );
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
    expect(toastError).not.toHaveBeenCalled();
  });

  it("is off on the phone build: nothing listens and nothing is armed", async () => {
    const { client, told } = desktop();
    renderHook(() => useAppCloseGuard({ enabled: false, client }));
    await settle();
    expect(told).toEqual([]);
    expect(document.documentElement.dataset.quitGuard).toBeUndefined();
  });
});
