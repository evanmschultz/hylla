// @vitest-environment jsdom

import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopMirror,
  DesktopShells,
  installTerminalHost,
  mountSession,
  parsed,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering());

installTerminalHost();
const session = await import("./useTerminalSession");
const pool = await import("./rendererPool");

/**
 * Whatever the page threw outside a test's own call stack: xterm draws in
 * animation frames and parses in timers, so a fault there reaches only this.
 */
const thrown: unknown[] = [];
window.addEventListener("error", (e) => thrown.push(e.error ?? e.message));
const said = () =>
  thrown.map((e) => (e instanceof Error ? `${e.name}: ${e.message}` : e));

beforeEach(() => {
  ipc.reset(shells.answering());
  thrown.length = 0;
});
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
});

/** Long enough for a queued parse to run and the frames it asks for to draw. */
async function settle(): Promise<void> {
  await new Promise((r) => setTimeout(r, 20));
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => requestAnimationFrame(() => r(null)));
  }
}

/** Every promise step queued, and no timer: xterm has parsed nothing new. */
async function microtasks(): Promise<void> {
  for (let i = 0; i < 50; i++) await Promise.resolve();
}

let nextLeaf = 1;

/** A leaf mirroring desktop session 3, its stream up, its grid drawn. */
async function mirroredLeaf() {
  const desktop = new DesktopMirror(ipc, shells.answering());
  const connection = await desktop.connection();
  const tab = await mountSession(nextLeaf++, {
    remote: { connection, sessionId: 3 },
  });
  await vi.waitFor(() => expect(connection.streaming).toBe(true));
  await parsed(tab.term);
  await settle();
  return { tab, desktop };
}

/** Enough output to scroll the grid, which then waits a frame to sync its scrollbar. */
const SCROLLING = new TextEncoder().encode("line\r\n".repeat(200));

/**
 * xterm parses a write in a later timer, which outlives its dispose and the
 * grid passing to another leaf. A reset the session queued behind a write
 * would land on a disposed terminal and ask for a frame, where the scrollbar
 * sync still waiting from before the dispose reads a renderer that is gone;
 * and a size queued for one leaf would land on another's grid.
 */
describe("a reset or size queued for a grid that is no longer the leaf's", () => {
  it("control: a throw in an animation frame is heard", async () => {
    requestAnimationFrame(() => {
      throw new TypeError("control");
    });
    await settle();
    expect(said()).toEqual(["TypeError: control"]);
  });

  it("a pane closed as the desktop's replay begins", async () => {
    const { tab, desktop } = await mirroredLeaf();
    const slots = pool.poolSize();
    desktop.send({ kind: "output", data: SCROLLING });
    await parsed(tab.term);
    desktop.send({ kind: "replay-begin", truncated: false });
    tab.close();
    await settle();
    expect(pool.poolSize()).toBe(slots - 1);
    expect(said()).toEqual([]);
  });

  it("a hidden mirror's size never lands on the grid handed to another tab", async () => {
    const { tab: mirrored, desktop } = await mirroredLeaf();
    while (pool.poolSize() < pool.POOL_MAX_SIZE) {
      await mountSession(nextLeaf++);
    }
    const grid = mirrored.term;
    const before = [grid.cols, grid.rows];
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    // Hidden, then its grid taken by a new tab, all before xterm parses.
    mirrored.show(false);
    await microtasks();
    const next = nextLeaf++;
    renderHook(() =>
      session.useTerminalSession({
        leafId: next,
        container: { current: document.createElement("div") },
        visible: true,
      }),
    );
    await microtasks();
    // Control: the pool is full, so the new tab got the mirror's kept grid.
    expect(pool.getSlotForLeaf(next)?.term).toBe(grid);
    await parsed(grid);
    expect([grid.cols, grid.rows]).toEqual(before);
    expect(said()).toEqual([]);
  });

  it("a hidden grid reaped with its replay's reset still queued", async () => {
    const { tab: mirrored, desktop } = await mirroredLeaf();
    const local = await mountSession(nextLeaf++);
    const kept = () => pool.poolSlotStats().map((s) => s.retainedLeafId);
    const slots: (number | null)[][] = [];
    // The pool's reap timer, xterm's parse timer and frames, on one clock: a
    // wall-clock frame would draw the scrollbar sync before the reap and hide
    // the fault.
    vi.useFakeTimers({
      toFake: [
        "setTimeout",
        "clearTimeout",
        "requestAnimationFrame",
        "cancelAnimationFrame",
      ],
    });
    try {
      // The mirror is hidden first, so it is the older idle grid: the one reaped.
      mirrored.show(false);
      await vi.advanceTimersByTimeAsync(0);
      local.show(false);
      await vi.advanceTimersByTimeAsync(0);
      slots.push(kept());
      // Output parsed two ticks before the reap; its scrollbar sync waits on a frame.
      await vi.advanceTimersByTimeAsync(44_998);
      desktop.send({ kind: "output", data: SCROLLING });
      await vi.advanceTimersByTimeAsync(0);
      // A zero-delay timer set inside a tick is due a tick later: the reset
      // sent in the tick before the reap is parsed in the reap's tick, after it.
      setTimeout(
        () => desktop.send({ kind: "replay-begin", truncated: false }),
        1,
      );
      await vi.advanceTimersByTimeAsync(2);
      slots.push(kept());
      // The frames that parse asked for; a throw in one rejects the advance.
      await vi
        .advanceTimersByTimeAsync(100)
        .catch((e: unknown) => thrown.push(e));
    } finally {
      vi.useRealTimers();
    }
    await settle();
    expect(slots).toEqual([[mirrored.leafId, local.leafId], [local.leafId]]);
    expect(said()).toEqual([]);
  });
});
