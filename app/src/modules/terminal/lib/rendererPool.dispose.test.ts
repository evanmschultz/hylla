// @vitest-environment jsdom

import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, vi } from "vitest";
import {
  bufferText,
  DesktopIpc,
  DesktopMirror,
  DesktopShells,
  dropOrphanedStyleSheets,
  fitMeasures,
  installTerminalHost,
  it,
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
  shells.reattachReply = null;
  thrown.length = 0;
});
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  dropOrphanedStyleSheets();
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

/** Every grid the pool may make, on screen: a new tab now takes a kept one. */
async function fillPool(): Promise<void> {
  while (pool.poolSize() < pool.POOL_MAX_SIZE) {
    await mountSession(nextLeaf++);
  }
}

/** A tab opening on screen, which takes whichever grid the pool hands it. */
function openTab(): number {
  const leafId = nextLeaf++;
  renderHook(() =>
    session.useTerminalSession({
      leafId,
      container: { current: document.createElement("div") },
      visible: true,
    }),
  );
  return leafId;
}

/** The grid `leafId` draws in now. */
function gridOf(leafId: number) {
  const term = pool.getSlotForLeaf(leafId)?.term;
  if (!term) throw new Error(`leaf ${leafId} has no grid`);
  return term;
}

const REPLAY = "prompt$ ";
/** The size the desktop's shell had when it recorded the replay. */
const REPLAY_SIZE = [120, 40];

/**
 * A tab a reload handed its live shell `pty` back, on screen and drawn, its
 * replay not yet sent.
 */
async function reattachedLeaf(pty: number, replay = REPLAY) {
  const leafId = nextLeaf++;
  shells.reattachReply = {
    cols: REPLAY_SIZE[0],
    rows: REPLAY_SIZE[1],
    replayed: "full",
    replayBytes: new TextEncoder().encode(replay).length,
    exited: null,
    lost: null,
  };
  session.claimRestoredPty(leafId, pty);
  const tab = await mountSession(leafId);
  expect(tab.pty).toBe(pty);
  await parsed(tab.term);
  await settle();
  return tab;
}

/**
 * xterm parses a write in a later timer, which outlives its dispose. A reset
 * the session queued behind a write would land on a disposed terminal and ask
 * for a frame, where the scrollbar sync still waiting from before the dispose
 * reads a renderer that is gone. A grid still parsing is never handed to
 * another tab, so a size queued behind a write lands on its own leaf's grid; a
 * snap queued outside the write queue must still ask whose grid it is.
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

  it("a hidden mirror's size never lands on the grid another tab opens with", async () => {
    const { tab: mirrored, desktop } = await mirroredLeaf();
    await fillPool();
    const grid = mirrored.term;
    const before = [grid.cols, grid.rows];
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    // Hidden, then a new tab opens, all before xterm parses.
    mirrored.show(false);
    await microtasks();
    const next = openTab();
    await microtasks();
    const opened = gridOf(next);
    const own = [opened.cols, opened.rows];
    // Control: the size was still queued when the new tab got its grid.
    expect([grid.cols, grid.rows]).toEqual(before);
    await parsed(grid);
    await settle();
    expect([opened.cols, opened.rows]).toEqual(own);
    // The size was the mirror's, and its own grid took it.
    expect([grid.cols, grid.rows]).toEqual([120, 40]);
    expect(said()).toEqual([]);
  });

  it("a size another device set never lands on the grid another tab opens with", async () => {
    const local = await mountSession(nextLeaf++);
    await fillPool();
    const grid = local.term;
    const { TERMINAL_OWNER_EVENT } = await import("./terminalOwner");
    const takenAt = (cols: number, rows: number) =>
      ipc.emit(TERMINAL_OWNER_EVENT, {
        pty: local.pty,
        holder: null,
        holdMs: 400,
        owner: { device: "iPhone", connection: 7 },
        size: { cols, rows },
      });
    // Control: the word is heard, and sizes the tab's own grid.
    takenAt(100, 30);
    await parsed(grid);
    expect([grid.cols, grid.rows]).toEqual([100, 30]);
    takenAt(120, 40);
    // Hidden, then a new tab opens, all before xterm parses.
    local.show(false);
    await microtasks();
    const next = openTab();
    await microtasks();
    const opened = gridOf(next);
    const own = [opened.cols, opened.rows];
    // Control: the size was still queued when the new tab got its grid.
    expect([grid.cols, grid.rows]).toEqual([100, 30]);
    await parsed(grid);
    await settle();
    expect([opened.cols, opened.rows]).toEqual(own);
    expect([grid.cols, grid.rows]).toEqual([120, 40]);
    expect(said()).toEqual([]);
  });

  it("a reattached tab's replay never sizes the grid another tab opens with", async () => {
    const restored = await reattachedLeaf(901);
    await fillPool();
    const grid = restored.term;
    const own = [grid.cols, grid.rows];
    // Control: the replay was recorded at a size this grid is not at.
    expect(own).not.toEqual(REPLAY_SIZE);
    shells.output(901, REPLAY);
    // Hidden, then a new tab opens, all before xterm parses.
    restored.show(false);
    await microtasks();
    const next = openTab();
    await microtasks();
    const opened = gridOf(next);
    const openedAt = [opened.cols, opened.rows];
    // Control: the replay was still queued when the new tab got its grid.
    expect(bufferText(grid)).not.toContain(REPLAY.trim());
    await parsed(grid);
    await settle();
    expect([opened.cols, opened.rows]).toEqual(openedAt);
    expect(bufferText(opened)).not.toContain(REPLAY.trim());
    // The replay drew on the restored tab's grid, which went back to its size.
    expect(bufferText(grid)).toContain(REPLAY.trim());
    expect([grid.cols, grid.rows]).toEqual(own);
    expect(said()).toEqual([]);
  });

  it("a tab opening mid-replay never takes the replaying grid's sizes", async () => {
    const replay = `\x1b]7777;pause\x07${REPLAY}`;
    const restored = await reattachedLeaf(902, replay);
    await fillPool();
    const grid = restored.term;
    const own = [grid.cols, grid.rows];
    expect(own).not.toEqual(REPLAY_SIZE);
    // Hold the real parser after the replay's size lands but before its text.
    // A promise keeps that boundary fixed even when other timers or frames run.
    let entered!: () => void;
    const paused = new Promise<void>((resolve) => {
      entered = resolve;
    });
    let resume!: (handled: boolean) => void;
    const released = new Promise<boolean>((resolve) => {
      resume = resolve;
    });
    const pause = grid.parser.registerOscHandler(7777, () => {
      entered();
      return released;
    });
    const midway: unknown[] = [];
    let opened: typeof grid | null = null;
    let openedAt: number[] = [];
    try {
      shells.output(902, replay);
      await paused;
      midway.push(grid.cols, grid.rows, bufferText(grid).includes(REPLAY));
      // Hidden, then a new tab opens, before the replay parses.
      restored.show(false);
      await microtasks();
      const next = openTab();
      await microtasks();
      opened = gridOf(next);
      openedAt = [opened.cols, opened.rows];
      expect(opened).not.toBe(grid);
      expect([grid.cols, grid.rows]).toEqual(REPLAY_SIZE);
      expect(bufferText(grid)).not.toContain(REPLAY.trim());
    } finally {
      resume(true);
      try {
        await parsed(grid);
      } finally {
        pause.dispose();
      }
    }
    await settle();
    // Control: the replay's size landed, and the replay itself had not.
    expect(midway).toEqual([...REPLAY_SIZE, false]);
    if (!opened) throw new Error("the new tab never got a grid");
    expect([opened.cols, opened.rows]).toEqual(openedAt);
    expect(bufferText(opened)).not.toContain(REPLAY.trim());
    // The replay drew on the restored tab's grid, which went back to its size.
    expect(bufferText(grid)).toContain(REPLAY.trim());
    expect([grid.cols, grid.rows]).toEqual(own);
    expect(said()).toEqual([]);
  });

  it("a mirror's snap back to the desktop's size never lands on the grid another pane takes", async () => {
    const { tab: mirrored, desktop } = await mirroredLeaf();
    // On screen but not focused: of the panes shown, the first given up.
    mirrored.show(true, false);
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    await parsed(mirrored.term);
    await fillPool();
    const other = await mountSession(nextLeaf++, { visible: false });
    const grid = mirrored.term;
    await parsed(grid);
    await settle();
    // Control: whatever resizes the mirror's grid, its lock snaps it back.
    grid.resize(100, 30);
    await microtasks();
    expect([grid.cols, grid.rows]).toEqual([120, 40]);
    fitMeasures({ cols: 90, rows: 20 });
    try {
      // No Hylla path resizes a mirror's grid in the task that hands it over,
      // so a direct resize stands in for one: it queues the snap, then a pane
      // coming on screen takes the grid before the snap runs.
      grid.resize(100, 30);
      other.show(true);
      await microtasks();
      // Control: the other pane got the mirror's grid.
      expect(gridOf(other.leafId)).toBe(grid);
      await parsed(grid);
      await settle();
    } finally {
      fitMeasures(null);
    }
    expect([grid.cols, grid.rows]).toEqual([90, 20]);
    const told = shells.sizes(other.pty);
    expect(told[told.length - 1]).toEqual([90, 20]);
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

/**
 * A hidden tab's output is written to its grid at once and parsed in a later
 * timer. A tab opening in between may be handed that grid; what is still
 * queued in it must neither draw on the new tab's screen nor have its queries
 * answered into the new tab's shell, and the hidden tab must keep it.
 */
describe("a hidden tab's output still queued when another tab opens", () => {
  /** A cursor-position query: xterm answers it as if typed. */
  const ASKS = "\x1b[6n";

  it("stays the hidden tab's, on its screen and nowhere else", async () => {
    const hidden = await mountSession(nextLeaf++);
    await fillPool();
    const grid = hidden.term;
    const slots = pool.poolSize();
    shells.output(hidden.pty, `queued-output${ASKS}`);
    // Hidden, then a new tab opens, all before xterm parses.
    hidden.show(false);
    await microtasks();
    const next = openTab();
    await microtasks();
    const nextGrid = pool.getSlotForLeaf(next)?.term;
    // Control: the new tab has its grid before the queued output parsed.
    expect(nextGrid).toBeDefined();
    expect(bufferText(grid)).not.toContain("queued-output");
    await vi.waitFor(() => expect(session.ptyIdForLeaf(next)).not.toBeNull());
    const nextPty = session.ptyIdForLeaf(next) as number;
    await parsed(grid);
    await settle();
    // Control: the queued output, query and all, was parsed, on its own grid.
    expect(bufferText(grid)).toContain("queued-output");
    expect(shells.typed(nextPty)).toEqual([]);
    expect(bufferText(nextGrid as typeof grid)).not.toContain("queued-output");
    // The pool went over its size only until the queued output parsed.
    expect(pool.poolSize()).toBe(slots);
    hidden.show(true);
    await parsed(hidden.term);
    expect(bufferText(hidden.term)).toContain("queued-output");
    expect(said()).toEqual([]);
  });

  it("a tab shown again before its own output parses keeps its own grid", async () => {
    const hidden = await mountSession(nextLeaf++);
    await fillPool();
    const grid = hidden.term;
    const slots = pool.poolSize();
    const held = () =>
      pool
        .poolSlotStats()
        .filter(
          (s) =>
            s.leafId === hidden.leafId || s.retainedLeafId === hidden.leafId,
        ).length;
    shells.output(hidden.pty, "queued-output");
    // Hidden, then shown again, all before xterm parses.
    hidden.show(false);
    await microtasks();
    hidden.show(true);
    await microtasks();
    // Control: the output was still queued when the tab came back.
    expect(bufferText(grid)).not.toContain("queued-output");
    // It took its own grid back: no second grid made for it.
    expect(gridOf(hidden.leafId)).toBe(grid);
    expect(held()).toBe(1);
    expect(pool.poolSize()).toBe(slots);
    await parsed(grid);
    await settle();
    // The output the tab was sent is on the grid it shows, once.
    const shown = bufferText(gridOf(hidden.leafId));
    expect(shown.split("queued-output")).toHaveLength(2);
    expect(held()).toBe(1);
    expect(pool.poolSize()).toBe(slots);
    expect(said()).toEqual([]);
  });

  it("no pane on screen gives up its grid while the hidden tab's still parses", async () => {
    const hidden = await mountSession(nextLeaf++);
    await fillPool();
    const shown = pool
      .poolSlotStats()
      .map((s) => s.leafId)
      .filter((id) => id !== null && id !== hidden.leafId);
    const grid = hidden.term;
    // Hold the hidden grid's parser before its queued output, so the new
    // tab's grid parses first whatever the timers or the machine's load do.
    let resume!: (handled: boolean) => void;
    const released = new Promise<boolean>((resolve) => {
      resume = resolve;
    });
    const hold = grid.parser.registerOscHandler(7777, () => released);
    const stillQueued: boolean[] = [];
    let next = 0;
    let duringHold: (number | null)[] = [];
    try {
      shells.output(hidden.pty, "\x1b]7777;hold\x07");
      shells.output(hidden.pty, "queued-output");
      hidden.show(false);
      await microtasks();
      next = openTab();
      await microtasks();
      const opened = gridOf(next);
      // Control: the pool ran over its size rather than take the hidden grid.
      expect(opened).not.toBe(grid);
      await new Promise<void>((done) =>
        opened.write("", () => {
          stillQueued.push(!bufferText(grid).includes("queued-output"));
          done();
        }),
      );
      // The shrink the new grid's parse asked for has run.
      await microtasks();
      duringHold = [...shown, next].map(
        (leafId) =>
          pool.getSlotForLeaf(leafId as number)?.currentLeafId ?? null,
      );
    } finally {
      resume(true);
      try {
        await parsed(grid);
      } finally {
        hold.dispose();
      }
    }
    await settle();
    // Control: the new tab's grid parsed while the hidden tab's had not.
    expect(stillQueued).toEqual([true]);
    expect(shown).toHaveLength(pool.POOL_MAX_SIZE - 1);
    // While the hidden grid still parsed, every pane on screen kept its grid.
    expect(duringHold).toEqual([...shown, next]);
    for (const leafId of [...shown, next]) {
      expect(pool.getSlotForLeaf(leafId as number)).not.toBeNull();
    }
    expect(bufferText(grid)).toContain("queued-output");
    expect(pool.poolSize()).toBe(pool.POOL_MAX_SIZE);
    expect(said()).toEqual([]);
  });
});
