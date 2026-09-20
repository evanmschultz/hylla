// @vitest-environment jsdom

import { ConnectionError } from "@/lib/remote/connection";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteTarget } from "./remote-bridge";
import { type FakeConnection, fakeConnection } from "./remoteFake.test-support";

// Models xterm's WriteBuffer: write() only queues, parsing and each write's
// callback run later in queue order, while reset()/resize() act at once. A
// synchronous fake cannot tell a queued reset from a bare one.
type FakeTerm = {
  events: string[];
  options: Record<string, unknown>;
  textarea: undefined;
  cols: number;
  rows: number;
  write: (d: string | Uint8Array, cb?: () => void) => void;
  flush: () => void;
  resize: (c: number, r: number) => void;
  onResize: (fn: (e: { cols: number; rows: number }) => void) => {
    dispose: () => void;
  };
  reset: () => void;
  clear: () => void;
};

const pool = vi.hoisted(() => {
  const state: {
    bound: Map<number, { term: FakeTerm }>;
    // What each bind declared about who owns the grid dimensions.
    ownsSize: Map<number, boolean>;
    // Grid size FitAddon.fit() lands on inside bindSlot, before the caller's
    // listeners exist; null skips the fit.
    fitOnBind: [number, number] | null;
    adapter: {
      resolveLeaf(id: number): {
        writeToPty(d: string): void;
        resizePty(c: number, r: number): void;
      } | null;
    } | null;
  } = {
    bound: new Map(),
    ownsSize: new Map(),
    fitOnBind: null,
    adapter: null,
  };
  const decode = (d: string | Uint8Array) =>
    typeof d === "string" ? d : new TextDecoder().decode(d);
  const makeTerm = (): FakeTerm => {
    const queue: { d: string | Uint8Array; cb?: () => void }[] = [];
    const resizeListeners = new Set<
      (e: { cols: number; rows: number }) => void
    >();
    const term: FakeTerm = {
      events: [],
      options: {},
      textarea: undefined,
      cols: 80,
      rows: 24,
      write(d, cb) {
        queue.push({ d, cb });
      },
      flush() {
        while (queue.length > 0) {
          const { d, cb } = queue.shift() as (typeof queue)[number];
          const text = decode(d);
          if (text.length > 0) term.events.push(`write:${text}`);
          cb?.();
        }
      },
      resize(c, r) {
        if (c === term.cols && r === term.rows) return;
        term.cols = c;
        term.rows = r;
        term.events.push(`resize:${c}x${r}`);
        for (const fn of resizeListeners) fn({ cols: c, rows: r });
      },
      onResize(fn) {
        resizeListeners.add(fn);
        return { dispose: () => resizeListeners.delete(fn) };
      },
      reset() {
        term.events.push("reset");
      },
      clear() {
        term.events.push("clear");
      },
    };
    return term;
  };
  return { state, makeTerm };
});

vi.mock("./rendererPool", () => {
  const noop = () => {};
  return {
    acquireSlot: (p: {
      leafId: number;
      ownsSize: boolean;
      drainRing: (w: (b: Uint8Array) => void) => void;
    }) => {
      const slot = { term: pool.makeTerm() };
      pool.state.bound.set(p.leafId, slot);
      pool.state.ownsSize.set(p.leafId, p.ownsSize);
      p.drainRing((b) => slot.term.write(b));
      const fit = pool.state.fitOnBind;
      if (fit) slot.term.resize(fit[0], fit[1]);
      return slot;
    },
    configureRendererPool: (a: typeof pool.state.adapter) => {
      pool.state.adapter = a;
    },
    getLiveSlotForLeaf: (id: number) => pool.state.bound.get(id) ?? null,
    getSlotForLeaf: (id: number) => pool.state.bound.get(id) ?? null,
    releaseSlot: (id: number) => {
      const slot = pool.state.bound.get(id);
      pool.state.bound.delete(id);
      return slot ? { cols: slot.term.cols, rows: slot.term.rows } : null;
    },
    disposeLeafSlot: (id: number) => {
      pool.state.bound.delete(id);
    },
    discardRetainedSlot: noop,
    isLeafAltScreen: () => false,
    parkLeafSlot: noop,
    refreshLeafSlot: noop,
    setSlotFocused: noop,
    focusSlot: noop,
    poolSize: () => 0,
    poolSlotStats: () => [],
    applyBackgroundActive: noop,
    applyCursorBlink: noop,
    applyFontFamily: noop,
    applyFontSize: noop,
    applyFontWeight: noop,
    applyLetterSpacing: noop,
    applyTheme: noop,
    applyScrollback: noop,
    applyWebglPreference: noop,
  };
});

vi.mock("@/lib/fonts", () => ({ ensureMonoFontsLoaded: async () => {} }));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: () => null }));
vi.mock("@/modules/settings/preferences", () => {
  const prefs = { terminalShell: "" };
  const usePreferencesStore = Object.assign(
    (sel: (p: Record<string, unknown>) => unknown) => sel(prefs),
    { getState: () => prefs },
  );
  return { usePreferencesStore };
});

type Call = { cmd: string; args: Record<string, unknown> };
let calls: Call[] = [];

beforeEach(() => {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
  calls = [];
  mockIPC((cmd, args) => {
    // The agent-activity event subscription is module wiring, not a command.
    if (cmd.startsWith("plugin:event|")) return null;
    calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
    if (cmd === "pty_open") return 41;
    if (cmd === "pty_has_foreground_process") return true;
    return null;
  });
});

afterEach(async () => {
  cleanup();
  const mod = await import("./useTerminalSession");
  for (const s of mod.terminalDebugStats().sessions)
    mod.disposeSession(s.leafId);
  clearMocks();
  pool.state.bound.clear();
  pool.state.ownsSize.clear();
  pool.state.fitOnBind = null;
});

let nextLeaf = 1000;

async function mount(remote?: RemoteTarget) {
  const mod = await import("./useTerminalSession");
  const leafId = nextLeaf++;
  const container = { current: document.createElement("div") };
  const hook = renderHook(() =>
    mod.useTerminalSession({ leafId, container, visible: true, remote }),
  );
  await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
  return { mod, leafId, hook };
}

async function mountRemote() {
  const conn: FakeConnection = fakeConnection();
  const m = await mount({ connection: conn, sessionId: 3 });
  await waitFor(() => expect(conn.attach).toHaveBeenCalledWith(3));
  return { ...m, conn };
}

const bytes = (s: string) => new TextEncoder().encode(s);
const termOf = (leafId: number) =>
  pool.state.bound.get(leafId)?.term as FakeTerm;
const statsOf = (mod: typeof import("./useTerminalSession"), leafId: number) =>
  mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId);
const microtasks = () => new Promise<void>((r) => queueMicrotask(r));

describe("useTerminalSession remote leaf", () => {
  it("close() sends no kill: disposing a remote leaf detaches the socket only", async () => {
    const { mod, leafId, conn } = await mountRemote();
    await waitFor(() => expect(mod.leafIdForPty(3)).toBe(leafId));
    mod.disposeSession(leafId);
    await Promise.resolve();
    expect(conn.close).toHaveBeenCalledTimes(1);
    expect(conn.sendInput).not.toHaveBeenCalled();
    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("Replay-begin reset is queued behind output not yet parsed", async () => {
    const { leafId, conn } = await mountRemote();
    const term = termOf(leafId);
    term.flush();
    term.events.length = 0;
    conn.emit("frame", { kind: "output", data: bytes("stale") });
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    conn.emit("frame", { kind: "output", data: bytes("fresh") });
    conn.emit("frame", { kind: "replay-end" });
    // Nothing is parsed yet, so a reset outside the queue would land first.
    expect(term.events).toEqual([]);
    term.flush();
    expect(term.events).toEqual(["write:stale", "reset", "write:fresh"]);
  });

  it("Replay-begin with no bound slot drops the dormant ring before the replay", async () => {
    const { mod, leafId, conn, hook } = await mountRemote();
    hook.unmount();
    expect(pool.state.bound.has(leafId)).toBe(false);
    conn.emit("frame", { kind: "output", data: bytes("stale") });
    conn.emit("frame", { kind: "replay-begin", truncated: true });
    conn.emit("frame", { kind: "output", data: bytes("fresh") });
    expect(statsOf(mod, leafId)?.ringBytes).toBe(5);
  });

  it("incoming Size sets the phone's cols/rows and grid, sending nothing", async () => {
    const { mod, leafId, conn } = await mountRemote();
    const term = termOf(leafId);
    conn.emit("frame", { kind: "size", cols: 120, rows: 40 });
    term.flush();
    expect([term.cols, term.rows]).toEqual([120, 40]);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 120, rows: 40 });
    expect(conn.sendInput).not.toHaveBeenCalled();
    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("resizePty on a remote leaf is a no-op: the desktop's cols/rows survive", async () => {
    const { mod, leafId, conn } = await mountRemote();
    conn.emit("frame", { kind: "size", cols: 120, rows: 40 });
    termOf(leafId).flush();
    const bridge = pool.state.adapter?.resolveLeaf(leafId);
    bridge?.resizePty(20, 5);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 120, rows: 40 });
    expect(conn.sendInput).not.toHaveBeenCalled();
    expect(conn.close).not.toHaveBeenCalled();
    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("binds as not owning its size, so the pool never fits the grid to the phone", async () => {
    const { leafId } = await mountRemote();
    expect(pool.state.ownsSize.get(leafId)).toBe(false);
  });

  it("a container fit on a remote leaf snaps the grid back to the desktop size", async () => {
    const { mod, leafId, conn } = await mountRemote();
    const term = termOf(leafId);
    conn.emit("frame", { kind: "size", cols: 120, rows: 40 });
    term.flush();
    // What FitAddon.fit() does when the phone keyboard opens.
    term.resize(40, 12);
    pool.state.adapter?.resolveLeaf(leafId)?.resizePty(40, 12);
    await microtasks();
    expect([term.cols, term.rows]).toEqual([120, 40]);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 120, rows: 40 });
    expect(conn.sendInput).not.toHaveBeenCalled();
    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("releasing a remote leaf's slot never adopts the phone's grid size", async () => {
    const { mod, leafId, hook } = await mountRemote();
    // Fitted to the phone before the desktop has sent any Size.
    termOf(leafId).resize(40, 12);
    hook.unmount();
    expect(pool.state.bound.has(leafId)).toBe(false);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 0, rows: 0 });
  });

  it("a failed attach reports the detach and offers no local-shell retry", async () => {
    const mod = await import("./useTerminalSession");
    const conn = fakeConnection();
    conn.attach.mockImplementation(() => {
      throw new Error("cannot ATTACH in state connecting");
    });
    const leafId = nextLeaf++;
    const container = { current: document.createElement("div") };
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container,
        visible: true,
        remote: { connection: conn, sessionId: 3 },
      }),
    );
    await waitFor(() => expect(conn.attach).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(statsOf(mod, leafId)?.shellExited).toBe(true));
    const term = termOf(leafId);
    term.flush();
    const shown = term.events.join("");
    expect(shown).toContain("[hylla] could not attach to desktop session");
    expect(shown).not.toContain("press Enter to retry");
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("\r");
    await microtasks();
    expect(conn.attach).toHaveBeenCalledTimes(1);
    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("foreground checks return false without IPC and input reaches the socket", async () => {
    const { mod, leafId, conn, hook } = await mountRemote();
    await waitFor(() => expect(mod.leafIdForPty(3)).toBe(leafId));
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(false);
    hook.result.current.write("pwd\r");
    expect(conn.sendInput).toHaveBeenCalledWith("pwd\r");
    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("a send that throws is shown in the pane, never an unhandled rejection", async () => {
    const { mod, leafId, conn, hook } = await mountRemote();
    await waitFor(() => expect(mod.leafIdForPty(3)).toBe(leafId));
    conn.sendInput.mockImplementation(() => {
      throw new ConnectionError("transport", "socket send failed");
    });
    const rejections: unknown[] = [];
    const onRejection = (r: unknown) => rejections.push(r);
    process.on("unhandledRejection", onRejection);
    try {
      hook.result.current.write("pwd\r");
      await new Promise((r) => setTimeout(r, 0));
    } finally {
      process.off("unhandledRejection", onRejection);
    }
    expect(rejections).toEqual([]);
    expect(statsOf(mod, leafId)?.shellExited).toBe(true);
    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).toContain(
      "[hylla] detached from desktop session: socket send failed",
    );
  });

  it("the detach banner carries the whole reason, uncut", async () => {
    const mod = await import("./useTerminalSession");
    const conn = fakeConnection();
    const long = `${"x".repeat(400)}END`;
    conn.attach.mockImplementation(() => {
      throw new Error(long);
    });
    const leafId = nextLeaf++;
    const container = { current: document.createElement("div") };
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container,
        visible: true,
        remote: { connection: conn, sessionId: 3 },
      }),
    );
    await waitFor(() => expect(statsOf(mod, leafId)?.shellExited).toBe(true));
    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).toContain(`${long}\x1b[0m`);
  });

  it("re-binding a remote leaf snaps a phone-fitted grid to the desktop size", async () => {
    const { mod, leafId, conn, hook } = await mountRemote();
    conn.emit("frame", { kind: "size", cols: 120, rows: 40 });
    termOf(leafId).flush();
    hook.unmount();
    expect(pool.state.bound.has(leafId)).toBe(false);
    pool.state.fitOnBind = [40, 12];
    const container = { current: document.createElement("div") };
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container,
        visible: true,
        remote: { connection: conn, sessionId: 3 },
      }),
    );
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    expect(term.events).toContain("resize:40x12");
    expect([term.cols, term.rows]).toEqual([120, 40]);
    expect(conn.attach).toHaveBeenCalledTimes(1);
  });

  it("a remote leaf never respawns", async () => {
    const { mod, leafId, conn } = await mountRemote();
    conn.emit("close", { kind: "session-ended", code: 1001, reason: "" });
    await mod.respawnSession(leafId);
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("\r");
    expect(conn.attach).toHaveBeenCalledTimes(1);
    expect(calls.map((c) => c.cmd)).toEqual([]);
    const term = termOf(leafId);
    term.flush();
    expect(term.events.some((e) => e.includes("session-ended"))).toBe(true);
  });
});

describe("useTerminalSession desktop leaf", () => {
  it("owns its size, so the pool still fits it to its container", async () => {
    const { leafId } = await mount();
    expect(pool.state.ownsSize.get(leafId)).toBe(true);
  });

  it("still calls the existing pty commands", async () => {
    const { mod, leafId } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    expect(calls[0].cmd).toBe("pty_open");
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(true);
    pool.state.adapter?.resolveLeaf(leafId)?.resizePty(90, 20);
    mod.disposeSession(leafId);
    await waitFor(() =>
      expect(calls.map((c) => c.cmd)).toEqual([
        "pty_open",
        "pty_has_foreground_process",
        "pty_resize",
        "pty_close",
      ]),
    );
    expect(calls[2].args).toEqual({ id: 41, cols: 90, rows: 20 });
  });

  it("a shell that cannot start is reported as Hylla, never terax", async () => {
    const spawnError = vi.spyOn(console, "error").mockImplementation(() => {});
    mockIPC((cmd) => {
      if (cmd.startsWith("plugin:event|")) return null;
      if (cmd === "pty_open") throw new Error("no such shell");
      return null;
    });
    try {
      const { leafId } = await mount();
      const term = termOf(leafId);
      await waitFor(() => {
        term.flush();
        expect(term.events.join("")).toContain("failed to start shell");
      });
      const shown = term.events.join("");
      expect(shown).toContain("[hylla] failed to start shell:");
      expect(shown).toContain("no such shell");
      expect(shown).not.toMatch(/terax/i);
      expect(spawnError.mock.calls.flat().join(" ")).not.toMatch(/terax/i);
    } finally {
      spawnError.mockRestore();
    }
  });
});
