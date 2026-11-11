// @vitest-environment jsdom

import type { UnsavedDraft } from "@/features/kanban/boardDraft";
import { DeviceDrafts, type StoreRecord } from "@/lib/deviceDrafts";
import { installDeviceDrafts, writeParts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import {
  layoutRowIpc,
  deferredLayoutWrite as layoutWriteGate,
} from "@/modules/workbench/layoutIpc.test-support";
import {
  chooseView,
  flushWorkbench,
  initWorkbench,
  seedChosen,
  seedSidebar,
} from "@/modules/workbench/store";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { Profiler } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  tauriUpdatingClient,
  type UpdatingClient,
  UpdatingNotice,
} from "./UpdatingNotice";

const pendingWrites = new Set<ReturnType<typeof layoutWriteGate>>();

function deferredLayoutWrite() {
  const gate = layoutWriteGate();
  pendingWrites.add(gate);
  return gate;
}

/** A failed assertion must not leave the store's shared write chain blocked. */
async function unmountAll() {
  try {
    await act(async () => {
      cleanup();
      for (const gate of pendingWrites) gate.resolve();
      await Promise.all([...pendingWrites].map((gate) => gate.promise));
      await initWorkbench({ persist: false });
      // Disabled persistence makes this join the queue without adding a write.
      await flushWorkbench();
      await new Promise((r) => setTimeout(r, 0));
    });
  } finally {
    pendingWrites.clear();
    installDeviceDrafts(null);
    vi.restoreAllMocks();
    clearMocks();
  }
}

afterEach(unmountAll);

type Asked = { cmd: string; args: unknown }[];

/** The desktop as the webview reaches it, recording each update answer. */
function desktop(asked: Asked) {
  installDeviceDrafts(
    DeviceDrafts.loaded(createHyllaClient({ transport: { kind: "tauri" } }), 1),
  );
  mockIPC(
    (cmd, args) => {
      if (cmd === "app_update_answer") {
        asked.push({ cmd, args });
        return null;
      }
      if (cmd.startsWith("plugin:event|")) return null;
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
}

const answers = (asked: Asked) => asked.map((a) => a.args);

async function savedLayout(scheduleWrite = true) {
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

/** Counts attempts too: a blocked or rejected write never enters `ipc.sets`. */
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

function updateBoundary() {
  let updating!: (requester: string) => void;
  let calledOff!: (why: string) => void;
  const frames: FrameRequestCallback[] = [];
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => {
    frames.push(callback);
    return frames.length;
  });
  const client: UpdatingClient = {
    onUpdating: async (callback) => {
      updating = callback;
      return () => {};
    },
    onCalledOff: async (callback) => {
      calledOff = callback;
      return () => {};
    },
    shown: vi.fn(async () => {}),
    hold: vi.fn(async () => {}),
    decline: vi.fn(async () => {}),
    flushDrafts: vi.fn(async (): Promise<UnsavedDraft[]> => []),
    unsavedDrafts: vi.fn((): UnsavedDraft[] => []),
    saveWithinMs: 60_000,
  };
  return {
    client,
    ask: (requester = "installer") => updating(requester),
    off: () => calledOff("installer stopped"),
    releasePaint: () => {
      frames.shift()?.(0);
      frames.shift()?.(0);
    },
    paint: async () => {
      await act(async () => {
        frames.shift()?.(0);
        frames.shift()?.(0);
      });
    },
  };
}

const LEFT: UnsavedDraft = {
  id: "hylla.work@main/card/plan|",
  what: "Your comment on “Plan”",
  why: "The board had not answered its save.",
};

describe("an update's drafts", () => {
  // Core data-loss guard: update-exit-loses-unsaved-draft-2026-11-05.
  it.each(
    (["unreadable", "rejected", "pending"] as const).flatMap((outcome) =>
      (["Continue", "Not now"] as const).map((decision) => ({
        outcome,
        decision,
      })),
    ),
  )("holds a $outcome device save until the person chooses $decision", async ({
    outcome,
    decision,
  }) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await initWorkbench({ persist: false });
    const gate = deferredLayoutWrite();
    const asked: Asked = [];
    const writes: StoreRecord[] = [];
    mockIPC(
      async (command, args) => {
        if (command === "hylla_recovery_load") {
          return { epoch: 23, records: [], unreadable: [] };
        }
        if (command === "hylla_recovery_write") {
          writes.push(
            structuredClone((args as { record: StoreRecord }).record),
          );
          if (outcome === "rejected") return Promise.reject("disk refused");
          if (outcome === "unreadable")
            return { kind: "unreadable", why: "record cannot be read" };
          await gate.promise;
          return { kind: "written" };
        }
        if (command === "app_update_answer") {
          asked.push({ cmd: command, args });
          return null;
        }
        throw new Error(`unanswered command: ${command}`);
      },
      { shouldMockEvents: true },
    );
    const drafts = new DeviceDrafts(
      createHyllaClient({ transport: { kind: "tauri" } }),
    );
    installDeviceDrafts(drafts);
    await drafts.load();
    const frames: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => {
      frames.push(callback);
      return frames.length;
    });
    const paint = async () => {
      expect(frames).toHaveLength(1);
      await act(async () => {
        frames.shift()!(0);
        frames.shift()!(0);
      });
    };
    const body = { title: "Keep my title", details: "Keep my unsent details" };
    try {
      writeParts("new-card", Object.entries(body));
      render(
        <UpdatingNotice
          client={{ ...tauriUpdatingClient, saveWithinMs: 10 }}
        />,
      );
      await act(async () => {
        await emit("hylla:updating", "installer");
      });
      await paint();
      const warning = await screen.findByTestId("update-drafts-not-saved");
      expect(warning.getAttribute("role")).toBe("alert");
      expect(warning.textContent).toContain("new-card");
      expect(warning.textContent).toContain(
        outcome === "rejected"
          ? "disk refused"
          : outcome === "unreadable"
            ? "record cannot be read"
            : "pending",
      );
      expect(writes).toEqual([
        { key: "new-card", generation: { epoch: 23, seq: 1 }, body },
      ]);
      expect(drafts.unsuccessfulKeys()).toEqual(["new-card"]);
      await waitFor(() =>
        expect(answers(asked)).toEqual([{ answer: "held", unsaved: 1 }]),
      );
      await act(async () => {
        frames.shift()?.(0);
        frames.shift()?.(0);
      });
      expect(answers(asked)).toEqual([{ answer: "held", unsaved: 1 }]);
      const choice = screen.getByRole("button", { name: decision });
      await act(() => {
        choice.dispatchEvent(new MouseEvent("click", { bubbles: true }));
        choice.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      });
      if (decision === "Continue") await paint();
      await waitFor(() =>
        expect(answers(asked)).toEqual([
          { answer: "held", unsaved: 1 },
          { answer: decision === "Continue" ? "shown" : "declined" },
        ]),
      );
    } finally {
      cleanup();
      gate.resolve();
      await drafts.flush();
    }
  });

  it("drains the final device generation before acknowledging update", async () => {
    await initWorkbench({ persist: false });
    const first = deferredLayoutWrite();
    const final = deferredLayoutWrite();
    const attempted: StoreRecord[] = [];
    let kept: StoreRecord | undefined;
    const acknowledged: (StoreRecord | undefined)[] = [];
    mockIPC(async (command, args) => {
      if (command === "hylla_recovery_load") {
        return { epoch: 23, records: [], unreadable: [] };
      }
      if (command === "hylla_recovery_write") {
        const record = structuredClone(
          (args as { record: StoreRecord }).record,
        );
        attempted.push(record);
        await (attempted.length === 1 ? first.promise : final.promise);
        kept = record;
        return { kind: "written" };
      }
      if (command === "app_update_answer") {
        acknowledged.push(structuredClone(kept));
        return null;
      }
      throw new Error(`unanswered command: ${command}`);
    });
    const drafts = new DeviceDrafts(
      createHyllaClient({ transport: { kind: "tauri" } }),
    );
    installDeviceDrafts(drafts);
    await drafts.load();
    const app = updateBoundary();
    app.client.flushDrafts = tauriUpdatingClient.flushDrafts;
    app.client.unsavedDrafts = tauriUpdatingClient.unsavedDrafts;
    app.client.shown = tauriUpdatingClient.shown;
    const body = {
      title: "Final update title",
      details: "Final update words [Plan][plan]",
      to: JSON.stringify({ names: ["orch"], seen: null }),
      links: JSON.stringify([
        {
          key: "plan",
          target: { kind: "card", id: "hylla.work@main/card/plan" },
        },
      ]),
    };
    try {
      writeParts("new-card", [["title", "earlier title"]]);
      writeParts("new-card", Object.entries(body));
      render(<UpdatingNotice client={app.client} />);
      await act(() => app.ask());
      await app.paint();
      expect(acknowledged).toEqual([]);
      await act(async () => first.resolve());
      expect(attempted).toHaveLength(2);
      expect(kept?.generation.seq).toBe(1);
      expect(acknowledged).toEqual([]);
      await act(async () => final.resolve());
      await waitFor(() =>
        expect(acknowledged).toEqual([
          { key: "new-card", generation: { epoch: 23, seq: 2 }, body },
        ]),
      );
    } finally {
      cleanup();
      first.resolve();
      final.resolve();
      await drafts.flush();
      installDeviceDrafts(null);
    }
  });
  it("saves every draft owed to the board before it says shown", async () => {
    await savedLayout(false);
    const app = updateBoundary();
    let saved!: () => void;
    vi.mocked(app.client.flushDrafts).mockImplementationOnce(
      () =>
        new Promise<UnsavedDraft[]>((r) => {
          saved = () => r([]);
        }),
    );
    render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask());
    await app.paint();
    await waitFor(() => expect(app.client.flushDrafts).toHaveBeenCalledOnce());
    expect(app.client.shown).not.toHaveBeenCalled();
    await act(async () => saved());
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledOnce());
    expect(screen.queryByTestId("update-drafts-not-saved")).toBeNull();
  });

  it("past the bound, holds until the person accepts the draft loss", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await savedLayout(false);
    const app = updateBoundary();
    app.client.saveWithinMs = 50;
    vi.mocked(app.client.flushDrafts).mockImplementationOnce(
      () => new Promise<UnsavedDraft[]>(() => {}),
    );
    vi.mocked(app.client.unsavedDrafts).mockReturnValue([LEFT]);
    render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask());
    await app.paint();
    const told = await screen.findByTestId("update-drafts-not-saved");
    expect(told.getAttribute("role")).toBe("alert");
    expect(told.textContent).toContain(
      "Your comment on “Plan”. The board had not answered its save.",
    );
    expect(told.textContent).toContain("may be lost");
    expect(app.client.hold).toHaveBeenCalledWith(1);
    expect(app.client.shown).not.toHaveBeenCalled();
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await app.paint();
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledOnce());
    expect(app.client.flushDrafts).toHaveBeenCalledOnce();
  });
});

describe("an update's drafts, the edges", () => {
  it("does not let Continue bypass an editor dirtied while saving drafts", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await savedLayout(false);
    const app = updateBoundary();
    vi.mocked(app.client.flushDrafts).mockResolvedValueOnce([LEFT]);
    const view = render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    await screen.findByRole("button", { name: "Continue" });
    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={1} />);
    const proceed = screen.getByRole("button", { name: "Continue" });
    expect(proceed.hasAttribute("disabled")).toBe(true);
    fireEvent.click(proceed);
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={0} />);
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    // A new dirty editor before the continuation paints still holds the update.
    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={2} />);
    await app.paint();
    expect(app.client.hold).toHaveBeenLastCalledWith(2);
    expect(app.client.shown).not.toHaveBeenCalled();
  });

  it.each([
    "Not now",
    "called off",
    "unmount",
  ] as const)("ignores Continue's pending paint after %s", async (stop) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await savedLayout(false);
    const app = updateBoundary();
    vi.mocked(app.client.flushDrafts).mockResolvedValueOnce([LEFT]);
    const view = render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
    await act(() => {
      if (stop === "unmount") view.unmount();
      else if (stop === "called off") app.off();
      else fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    });
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(app.client.decline).toHaveBeenCalledTimes(
      stop === "Not now" ? 1 : 0,
    );
  });

  it("Not now while the unsaved drafts are said sends no shown", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await savedLayout(false);
    const app = updateBoundary();
    vi.mocked(app.client.flushDrafts).mockResolvedValueOnce([LEFT]);
    render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask());
    await app.paint();
    await screen.findByTestId("update-drafts-not-saved");
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    await app.paint();
    await act(() => new Promise((r) => setTimeout(r, 0)));
    expect(app.client.decline).toHaveBeenCalledOnce();
    expect(app.client.shown).not.toHaveBeenCalled();
  });

  it("a drafts' flush that throws waits for Continue after naming the loss", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await savedLayout(false);
    const app = updateBoundary();
    vi.mocked(app.client.flushDrafts).mockRejectedValueOnce(new Error("boom"));
    vi.mocked(app.client.unsavedDrafts).mockReturnValue([LEFT]);
    render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask());
    await app.paint();
    const warning = await screen.findByTestId("update-drafts-not-saved");
    expect(warning.textContent).toContain("boom");
    expect(warning.textContent).toContain(LEFT.what);
    expect(app.client.hold).toHaveBeenCalledWith(2);
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await app.paint();
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledOnce());
  });
});

describe("UpdatingNotice", () => {
  it("awaits the real layout save before shown, with no duplicate acknowledgement", async () => {
    const ipc = await savedLayout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} />);
    await act(() => {
      app.ask();
      app.ask();
    });
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    await act(async () => {
      gate.resolve();
      await gate.promise;
    });
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledTimes(1));
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(ipc.sets).toHaveLength(1);
  });

  it("keeps the first requester when a distinct update arrives during its pending save", async () => {
    const ipc = await savedLayout();
    const writes = recordLayoutWrites();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} />);
    try {
      await act(() => app.ask("first installer"));
      await app.paint();
      expect(writes()).toHaveLength(1);
      expect(ipc.sets).toHaveLength(0);
      expect(app.client.shown).not.toHaveBeenCalled();

      await act(() => app.ask("second installer"));
      expect(screen.getByTestId("updating-notice").textContent).toContain(
        "Asked by first installer.",
      );
      expect(screen.getByTestId("updating-notice").textContent).not.toContain(
        "second installer",
      );
      await app.paint();
      expect(writes()).toHaveLength(1);
      expect(app.client.shown).not.toHaveBeenCalled();

      await act(async () => {
        gate.resolve();
        await gate.promise;
      });
      await waitFor(() => expect(app.client.shown).toHaveBeenCalledTimes(1));
      expect(writes()).toHaveLength(1);
      expect(ipc.sets).toHaveLength(1);
      expect(ipc.row?.chosen.primary).toBe("terminals");
      expect(screen.getByTestId("updating-notice").textContent).toContain(
        "Asked by first installer.",
      );
    } finally {
      await act(async () => {
        gate.resolve();
        await gate.promise;
      });
    }
  });

  it("does not start a layout write when cancelled before the notice paints", async () => {
    // No debounce write: every IPC attempt here must come from the update.
    const ipc = await savedLayout(false);
    const writes = recordLayoutWrites();
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask("installer before paint"));
    expect(screen.getByTestId("updating-notice")).not.toBeNull();
    expect(writes()).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(app.client.decline).toHaveBeenCalledTimes(1);
    await app.paint();
    expect(writes()).toHaveLength(0);
    expect(ipc.sets).toHaveLength(0);
    expect(ipc.row).toBeNull();
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(screen.queryByTestId("updating-notice")).toBeNull();
    expect(screen.queryByTestId("update-waiting")).toBeNull();
  });

  it("lets the person cancel while the real layout save is pending, without later sending shown", async () => {
    const ipc = await savedLayout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const app = updateBoundary();
    const view = render(
      <UpdatingNotice client={app.client} dirtyEditors={1} />,
    );
    try {
      await act(app.ask);
      expect(app.client.hold).toHaveBeenCalledWith(1);
      view.rerender(<UpdatingNotice client={app.client} dirtyEditors={0} />);
      await app.paint();
      expect(ipc.sets).toHaveLength(0);
      expect(app.client.shown).not.toHaveBeenCalled();

      const cancel = screen.getByRole("button", { name: "Not now" });
      expect(cancel.hasAttribute("disabled")).toBe(false);
      expect(cancel.tabIndex).toBeGreaterThanOrEqual(0);
      cancel.focus();
      expect(document.activeElement).toBe(cancel);
      fireEvent.click(cancel);
      expect(app.client.decline).toHaveBeenCalledTimes(1);
      expect(screen.queryByTestId("update-waiting")).toBeNull();
      expect(screen.queryByTestId("updating-notice")).toBeNull();

      await act(async () => {
        gate.resolve();
        await gate.promise;
      });
      await waitFor(() => expect(ipc.sets).toHaveLength(1));
      expect(app.client.shown).not.toHaveBeenCalled();
    } finally {
      await act(async () => {
        gate.resolve();
        await gate.promise;
      });
    }
  });

  it("holds again when an editor becomes dirty during the real layout save, then proceeds after saving", async () => {
    const ipc = await savedLayout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const app = updateBoundary();
    const view = render(
      <UpdatingNotice client={app.client} dirtyEditors={0} />,
    );
    try {
      await act(app.ask);
      await app.paint();
      expect(ipc.sets).toHaveLength(0);
      expect(app.client.shown).not.toHaveBeenCalled();

      view.rerender(<UpdatingNotice client={app.client} dirtyEditors={2} />);
      await act(async () => {
        gate.resolve();
        await gate.promise;
      });
      await waitFor(() => expect(ipc.sets).toHaveLength(1));
      expect(app.client.shown).not.toHaveBeenCalled();
      await waitFor(() => expect(app.client.hold).toHaveBeenCalledWith(2));
      expect(
        screen.getByRole("region", { name: "Hylla wants to update" })
          .textContent,
      ).toContain("2 files have unsaved changes.");
      expect(screen.getByRole("button", { name: "Not now" })).not.toBeNull();
      expect(screen.queryByTestId("updating-notice")).toBeNull();

      view.rerender(<UpdatingNotice client={app.client} dirtyEditors={0} />);
      await app.paint();
      await waitFor(() => expect(app.client.shown).toHaveBeenCalledTimes(1));
      expect(ipc.row?.chosen.primary).toBe("terminals");
      expect(screen.getByTestId("updating-notice")).not.toBeNull();
    } finally {
      await act(async () => {
        gate.resolve();
        await gate.promise;
      });
    }
  });

  it("shows a failed layout save, then retries without sending shown early", async () => {
    const diagnostic = vi.spyOn(console, "error");
    const toastError = vi.spyOn(toast, "error");
    const ipc = await savedLayout();
    ipc.failSet = "disk full";
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain("disk full"),
    );
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(toastError).not.toHaveBeenCalled();
    expect(diagnostic).toHaveBeenCalledWith(
      "the update could not proceed:",
      expect.objectContaining({
        name: "HyllaClientError",
        message: "disk full",
        kind: "tauri",
        cause: "disk full",
      }),
    );
    ipc.failSet = null;
    const retry = deferredLayoutWrite();
    ipc.waitSet = retry.promise;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(ipc.sets).toHaveLength(0);
    await act(async () => {
      retry.resolve();
      await retry.promise;
    });
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledTimes(1));
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(ipc.sets).toHaveLength(1);
    expect(toastError).not.toHaveBeenCalled();
    expect(app.client.hold).not.toHaveBeenCalled();
  });

  it("holds a failed update on Retry while editors are dirty, then saves only when clean", async () => {
    const ipc = await savedLayout();
    const writes = recordLayoutWrites();
    ipc.failSet = "disk full";
    const app = updateBoundary();
    const view = render(
      <UpdatingNotice client={app.client} dirtyEditors={0} />,
    );
    await act(() => app.ask("retry installer"));
    await app.paint();
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain("disk full"),
    );
    expect(writes()).toHaveLength(1);
    expect(ipc.sets).toHaveLength(0);
    expect(app.client.shown).not.toHaveBeenCalled();

    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={2} />);
    ipc.failSet = null;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    // Check the phase before a frame can conceal a wrong Retry transition.
    const waiting = screen.getByRole("region", {
      name: "Hylla wants to update",
    });
    expect(waiting.textContent).toContain("Asked by retry installer.");
    expect(waiting.textContent).toContain("2 files have unsaved changes.");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.queryByTestId("updating-notice")).toBeNull();
    expect(writes()).toHaveLength(1);
    expect(app.client.shown).not.toHaveBeenCalled();
    await app.paint();
    expect(app.client.hold).toHaveBeenCalledTimes(1);
    expect(app.client.hold).toHaveBeenCalledWith(2);
    expect(writes()).toHaveLength(1);
    expect(ipc.sets).toHaveLength(0);
    expect(app.client.shown).not.toHaveBeenCalled();

    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={1} />);
    await app.paint();
    expect(waiting.textContent).toContain("1 file has unsaved changes.");
    expect(writes()).toHaveLength(1);
    expect(app.client.shown).not.toHaveBeenCalled();

    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={0} />);
    expect(writes()).toHaveLength(1);
    expect(app.client.shown).not.toHaveBeenCalled();
    await app.paint();
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledTimes(1));
    expect(writes()).toHaveLength(2);
    expect(ipc.sets).toHaveLength(1);
    expect(ipc.row?.chosen.primary).toBe("terminals");
    expect(screen.getByTestId("updating-notice").textContent).toContain(
      "Asked by retry installer.",
    );
    expect(screen.queryByTestId("update-waiting")).toBeNull();
  });

  it("lets the person cancel after a rejected save without acknowledging the update", async () => {
    const ipc = await savedLayout();
    ipc.failSet = "disk full";
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain("disk full"),
    );
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(app.client.decline).toHaveBeenCalledTimes(1);
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(screen.queryByTestId("update-waiting")).toBeNull();
  });

  it.each([
    "called off",
    "unmount",
  ])("does not acknowledge after %s while saving", async (stop) => {
    const ipc = await savedLayout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    const app = updateBoundary();
    const view = render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    await act(() => {
      if (stop === "called off") app.off();
      else view.unmount();
    });
    await act(async () => {
      gate.resolve();
      await gate.promise;
    });
    await waitFor(() => expect(ipc.sets).toHaveLength(1));
    expect(app.client.shown).not.toHaveBeenCalled();
  });

  it.each([
    ["save", "success"],
    ["save", "failure"],
    ["shown", "success"],
    ["shown", "failure"],
  ] as const)("keeps a new request when the cancelled %s ends with %s", async (stage, outcome) => {
    const toastError = vi.spyOn(toast, "error");
    const ipc = await savedLayout();
    const old = deferredLayoutWrite();
    const app = updateBoundary();
    if (stage === "save") {
      ipc.waitSet = old.promise;
      ipc.failSet = outcome === "failure" ? "old save failed" : null;
    } else {
      vi.mocked(app.client.shown).mockImplementationOnce(async () => {
        await old.promise;
        if (outcome === "failure") throw new Error("old shown failed");
      });
    }
    const view = render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask("old installer"));
    await app.paint();
    const priorShown = stage === "shown" ? 1 : 0;
    expect(app.client.shown).toHaveBeenCalledTimes(priorShown);
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(app.client.decline).toHaveBeenCalledTimes(1);
    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={1} />);
    await act(() => app.ask("new installer"));
    const next = screen.getByRole("region", { name: "Hylla wants to update" });
    expect(next.textContent).toContain("Asked by new installer.");
    expect(app.client.hold).toHaveBeenCalledTimes(1);
    expect(app.client.hold).toHaveBeenCalledWith(1);
    await act(async () => {
      old.resolve();
      await old.promise;
    });
    expect(screen.getByRole("region", { name: "Hylla wants to update" })).toBe(
      next,
    );
    expect(next.textContent).toContain("Asked by new installer.");
    expect(next.textContent).toContain("1 file has unsaved changes.");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("updating-notice")).toBeNull();
    expect(app.client.shown).toHaveBeenCalledTimes(priorShown);
    expect(app.client.decline).toHaveBeenCalledTimes(1);
    expect(app.client.hold).toHaveBeenCalledTimes(1);
    expect(toastError).not.toHaveBeenCalled();

    ipc.failSet = null;
    const fresh = deferredLayoutWrite();
    ipc.waitSet = fresh.promise;
    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={0} />);
    await app.paint();
    expect(app.client.shown).toHaveBeenCalledTimes(priorShown);
    await act(async () => {
      fresh.resolve();
      await fresh.promise;
    });
    await waitFor(() =>
      expect(app.client.shown).toHaveBeenCalledTimes(priorShown + 1),
    );
    expect(screen.getByTestId("updating-notice").textContent).toContain(
      "Asked by new installer.",
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(toastError).not.toHaveBeenCalled();
  });

  it.each([
    "called off",
    "unmount",
  ] as const)("ignores a late save rejection after %s", async (stop) => {
    const toastError = vi.spyOn(toast, "error");
    const toastInfo = vi.spyOn(toast, "info");
    const ipc = await savedLayout();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    ipc.failSet = "late disk failure";
    const app = updateBoundary();
    const view = render(<UpdatingNotice client={app.client} />);
    await act(() => app.ask());
    await app.paint();
    expect(app.client.shown).not.toHaveBeenCalled();
    await act(() => {
      if (stop === "called off") app.off();
      else view.unmount();
    });
    expect(toastInfo).toHaveBeenCalledTimes(stop === "called off" ? 1 : 0);
    toastInfo.mockClear();
    await act(async () => {
      gate.resolve();
      await gate.promise;
    });
    expect(ipc.sets).toHaveLength(0);
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(app.client.decline).not.toHaveBeenCalled();
    expect(toastError).not.toHaveBeenCalled();
    expect(toastInfo).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("update-waiting")).toBeNull();
    expect(screen.queryByTestId("updating-notice")).toBeNull();
  });

  it("does not start a layout write after unmount before paint", async () => {
    const ipc = await savedLayout(false);
    const writes = recordLayoutWrites();
    const app = updateBoundary();
    const view = render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    expect(screen.getByTestId("updating-notice")).not.toBeNull();
    view.unmount();
    await app.paint();
    expect(writes()).toHaveLength(0);
    expect(ipc.row).toBeNull();
    expect(app.client.shown).not.toHaveBeenCalled();
  });

  it("ignores the old client's rejected save while its replacement is saving", async () => {
    const diagnostic = vi.spyOn(console, "error");
    const ipc = await savedLayout(false);
    const writes = recordLayoutWrites();
    const old = deferredLayoutWrite();
    ipc.waitSet = old.promise;
    ipc.failSet = "old client disk failure";
    const first = updateBoundary();
    const view = render(<UpdatingNotice client={first.client} />);
    await act(() => first.ask("original installer"));
    await first.paint();
    expect(writes()).toHaveLength(1);

    const replacement = updateBoundary();
    view.rerender(<UpdatingNotice client={replacement.client} />);
    await replacement.paint();
    // Keep the replacement pending so its success cannot conceal an old failure.
    const fresh = deferredLayoutWrite();
    ipc.waitSet = fresh.promise;
    await act(async () => {
      old.resolve();
      await old.promise;
    });
    expect(writes()).toHaveLength(2);
    expect(replacement.client.shown).not.toHaveBeenCalled();
    expect(diagnostic).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("updating-notice").textContent).toContain(
      "Asked by original installer.",
    );
    expect(first.client.shown).not.toHaveBeenCalled();
    ipc.failSet = null;
    await act(async () => {
      fresh.resolve();
      await fresh.promise;
    });
    await waitFor(() =>
      expect(replacement.client.shown).toHaveBeenCalledTimes(1),
    );
    expect(ipc.sets).toHaveLength(1);
  });

  it("declines only once for repeated clicks before rerender", async () => {
    await savedLayout(false);
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} dirtyEditors={1} />);
    await act(app.ask);
    const cancel = screen.getByRole("button", { name: "Not now" });
    await act(() => {
      cancel.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      expect(cancel.isConnected).toBe(true);
      cancel.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });
    expect(app.client.decline).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("update-waiting")).toBeNull();
  });

  it.each([
    "repeat",
    "cancel",
  ] as const)("ignores a retained Retry after %s before rerender", async (action) => {
    const ipc = await savedLayout(false);
    ipc.failSet = "disk full";
    const app = updateBoundary();
    const view = render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    await waitFor(() => expect(screen.getByRole("alert")).not.toBeNull());
    view.rerender(<UpdatingNotice client={app.client} dirtyEditors={2} />);
    const retry = screen.getByRole("button", { name: "Retry" });
    const cancel = screen.getByRole("button", { name: "Not now" });
    const diagnostic = vi.spyOn(console, "error");
    const errors: unknown[] = [];
    const recordError = (event: ErrorEvent) => {
      errors.push(event.error);
      event.preventDefault();
    };
    window.addEventListener("error", recordError);
    try {
      await act(() => {
        const first = action === "repeat" ? retry : cancel;
        first.dispatchEvent(new MouseEvent("click", { bubbles: true }));
        expect(retry.isConnected).toBe(true);
        retry.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      });
    } finally {
      window.removeEventListener("error", recordError);
    }
    expect(errors).toEqual([]);
    expect(diagnostic).not.toHaveBeenCalled();
    expect(app.client.hold).toHaveBeenCalledTimes(action === "repeat" ? 1 : 0);
    expect(app.client.decline).toHaveBeenCalledTimes(
      action === "cancel" ? 1 : 0,
    );
    expect(app.client.shown).not.toHaveBeenCalled();
    if (action === "repeat") {
      expect(app.client.hold).toHaveBeenCalledWith(2);
      expect(screen.getByTestId("update-waiting").textContent).toContain(
        "2 files have unsaved changes.",
      );
    } else {
      expect(screen.queryByTestId("update-waiting")).toBeNull();
    }
  });

  it.each([
    "post-save dirty",
    "dirty Retry",
  ] as const)("logs a rejected hold after %s", async (stage) => {
    const ipc = await savedLayout(false);
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    ipc.failSet = stage === "dirty Retry" ? "disk full" : null;
    const app = updateBoundary();
    const failure = new Error("hold transport failed");
    vi.mocked(app.client.hold).mockRejectedValue(failure);
    const diagnostic = vi.spyOn(console, "error");
    const view = render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    await app.paint();
    if (stage === "post-save dirty") {
      view.rerender(<UpdatingNotice client={app.client} dirtyEditors={2} />);
    }
    await act(async () => {
      gate.resolve();
      await gate.promise;
    });
    if (stage === "dirty Retry") {
      await waitFor(() => expect(screen.getByRole("alert")).not.toBeNull());
      view.rerender(<UpdatingNotice client={app.client} dirtyEditors={2} />);
      fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    }
    await waitFor(() =>
      expect(diagnostic).toHaveBeenCalledWith(
        "the update was not told files are unsaved:",
        failure,
      ),
    );
    expect(app.client.hold).toHaveBeenCalledTimes(1);
    expect(app.client.hold).toHaveBeenCalledWith(2);
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(screen.getByTestId("update-waiting").textContent).toContain(
      "2 files have unsaved changes.",
    );
  });

  it("reports a rejected decline after closing the notice", async () => {
    await savedLayout(false);
    const diagnostic = vi.spyOn(console, "error");
    const toastError = vi.spyOn(toast, "error");
    const failure = new Error("decline transport failed");
    const app = updateBoundary();
    vi.mocked(app.client.decline).mockRejectedValue(failure);
    render(<UpdatingNotice client={app.client} dirtyEditors={1} />);
    await act(app.ask);
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(screen.queryByTestId("update-waiting")).toBeNull();
    await waitFor(() =>
      expect(toastError).toHaveBeenCalledWith(
        "Hylla could not call off the update",
        { description: String(failure) },
      ),
    );
    expect(diagnostic).toHaveBeenCalledWith(
      "the update was not told not now:",
      failure,
    );
    expect(app.client.decline).toHaveBeenCalledTimes(1);
    expect(app.client.shown).not.toHaveBeenCalled();
  });

  it.each([
    "paint",
    "save success",
    "save failure",
  ] as const)("does not acknowledge or report a called-off update after %s settles", async (stage) => {
    const ipc = await savedLayout(false);
    const writes = recordLayoutWrites();
    const gate = deferredLayoutWrite();
    ipc.waitSet = gate.promise;
    ipc.failSet = stage === "save failure" ? "cancelled disk failure" : null;
    const diagnostic = vi.spyOn(console, "error");
    const app = updateBoundary();
    render(<UpdatingNotice client={app.client} />);
    await act(app.ask);
    if (stage !== "paint") {
      await app.paint();
      expect(writes()).toHaveLength(1);
    }
    await act(async () => {
      app.off();
      if (stage === "paint") app.releasePaint();
      gate.resolve();
      await gate.promise;
      // React can commit across this boundary; only settled effects are observed.
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(writes()).toHaveLength(stage === "paint" ? 0 : 1);
    expect(ipc.sets).toHaveLength(stage === "save success" ? 1 : 0);
    expect(screen.queryByTestId("updating-notice")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(app.client.shown).not.toHaveBeenCalled();
    expect(diagnostic).not.toHaveBeenCalled();
  });

  it("never commits a zero-unsaved waiting surface on a clean request or Retry", async () => {
    const ipc = await savedLayout(false);
    ipc.failSet = "disk full";
    const app = updateBoundary();
    const waitingCommits: string[] = [];
    render(
      <Profiler
        id="update-phase"
        onRender={() => {
          const waiting = screen.queryByTestId("update-waiting");
          if (waiting?.textContent?.includes("0 files have unsaved changes.")) {
            waitingCommits.push(waiting.textContent);
          }
        }}
      >
        <UpdatingNotice client={app.client} />
      </Profiler>,
    );
    await act(app.ask);
    expect(waitingCommits).toEqual([]);
    await app.paint();
    await waitFor(() => expect(screen.getByRole("alert")).not.toBeNull());
    ipc.failSet = null;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(waitingCommits).toEqual([]);
    await app.paint();
    await waitFor(() => expect(app.client.shown).toHaveBeenCalledTimes(1));
    expect(app.client.hold).not.toHaveBeenCalled();
    expect(waitingCommits).toEqual([]);
  });

  it("shows nothing until an update asks to quit the app", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice />);
    });
    expect({
      notice: screen.queryByTestId("updating-notice"),
      waiting: screen.queryByTestId("update-waiting"),
      asked,
    }).toEqual({ notice: null, waiting: null, asked: [] });
  });

  it("names who asked, says the terminals keep running, then tells the app it showed", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice dirtyEditors={0} />);
    });
    // The literal `src-tauri/src/update_now.rs` emits, so a rename fails here.
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    const status = screen.getByRole("status");
    await waitFor(() => expect(asked).toHaveLength(1));
    expect({
      text: status.textContent,
      live: status.getAttribute("aria-live"),
      answers: answers(asked),
    }).toEqual({
      text: "Updating Hylla…Asked by stable-install (pid 7).Your terminals keep running.Hylla opens again when the update is in.",
      live: "assertive",
      answers: [{ answer: "shown" }],
    });
  });

  it("with files unsaved, holds the update, waits while they are saved, then goes on", async () => {
    const asked: Asked = [];
    desktop(asked);
    const view = await act(async () =>
      render(<UpdatingNotice dirtyEditors={2} />),
    );
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    await waitFor(() => expect(asked).toHaveLength(1));
    const waiting = screen.getByRole("region", {
      name: "Hylla wants to update",
    });
    const held = {
      text: screen.getByRole("status").textContent,
      covered: screen.queryByTestId("updating-notice"),
      answers: answers(asked),
      inside: waiting.contains(screen.getByRole("button", { name: "Not now" })),
    };
    // One saved: still waiting, and the count says so.
    view.rerender(<UpdatingNotice dirtyEditors={1} />);
    const oneLeft = screen.getByRole("status").textContent;
    view.rerender(<UpdatingNotice dirtyEditors={0} />);
    await waitFor(() => expect(asked).toHaveLength(2));
    expect({
      held,
      oneLeft,
      now: screen.getByTestId("updating-notice") !== null,
      answers: answers(asked),
    }).toEqual({
      held: {
        text: "Asked by stable-install (pid 7).2 files have unsaved changes.Save them, and the update goes on.Your terminals keep running.",
        covered: null,
        answers: [{ answer: "held", unsaved: 2 }],
        inside: true,
      },
      oneLeft:
        "Asked by stable-install (pid 7).1 file has unsaved changes.Save them, and the update goes on.Your terminals keep running.",
      now: true,
      answers: [{ answer: "held", unsaved: 2 }, { answer: "shown" }],
    });
  });

  it("lets the person say not now, which calls the update off and keeps every file", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice dirtyEditors={1} />);
    });
    await act(async () => {
      await emit("hylla:updating", "an agent's install");
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    });
    await waitFor(() => expect(asked).toHaveLength(2));
    expect({
      waiting: screen.queryByTestId("update-waiting"),
      notice: screen.queryByTestId("updating-notice"),
      answers: answers(asked),
    }).toEqual({
      waiting: null,
      notice: null,
      answers: [{ answer: "held", unsaved: 1 }, { answer: "declined" }],
    });
  });

  it("takes the notice down when the app calls the update off", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice dirtyEditors={3} />);
    });
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    expect(screen.queryByTestId("update-waiting")).not.toBeNull();
    // The literal `src-tauri/src/update_now.rs` emits.
    await act(async () => {
      await emit(
        "hylla:update-called-off",
        "the program that asked stopped waiting",
      );
    });
    expect(screen.queryByTestId("update-waiting")).toBeNull();
  });
});
