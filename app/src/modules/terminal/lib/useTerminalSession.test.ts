// @vitest-environment jsdom

import { ConnectionError } from "@/lib/remote/connection";
import { setLinkStatus } from "@/lib/remote/linkStatus";
import { FORKED_APP_NAME } from "@/lib/storageNames";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteTarget } from "./remote-bridge";
import { type FakeConnection, fakeConnection } from "./remoteFake.test-support";
// Static, so its cold transform lands in collection rather than inside the
// first spec's 5 s, where it costs seconds under load.
import * as session from "./useTerminalSession";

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
  // Block mode's decorations subscribe to these; the fake never fires them.
  onWriteParsed: () => { dispose: () => void };
  onScroll: () => { dispose: () => void };
  onRender: () => { dispose: () => void };
  parser: {
    registerOscHandler: (
      id: number,
      fn: (data: string) => boolean,
    ) => { dispose: () => void };
  };
};

// An OSC sequence as xterm's parser hands it to a handler: id, then the data.
const OSC = /\x1b\](\d+);([^\x07\x1b]*)(?:\x07|\x1b\\)/g;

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
        inputRefusal(): string | null;
        resizePty(c: number, r: number): void;
        kickPty(c: number, r: number): void;
      } | null;
    } | null;
    // Each focus asked of the pool, and whether it came from a show or a tap.
    focus: string[];
    // The installed terminal face's load, held open by a test; null is loaded.
    faceLoad: Promise<void> | null;
  } = {
    bound: new Map(),
    ownsSize: new Map(),
    fitOnBind: null,
    adapter: null,
    focus: [],
    faceLoad: null,
  };
  const decode = (d: string | Uint8Array) =>
    typeof d === "string" ? d : new TextDecoder().decode(d);
  const makeTerm = (): FakeTerm => {
    const queue: { d: string | Uint8Array; cb?: () => void }[] = [];
    const resizeListeners = new Set<
      (e: { cols: number; rows: number }) => void
    >();
    const osc = new Map<number, (data: string) => boolean>();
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
          for (const m of text.matchAll(OSC)) osc.get(Number(m[1]))?.(m[2]);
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
      onWriteParsed: () => ({ dispose: () => {} }),
      onScroll: () => ({ dispose: () => {} }),
      onRender: () => ({ dispose: () => {} }),
      parser: {
        registerOscHandler(id, fn) {
          osc.set(id, fn);
          return { dispose: () => osc.delete(id) };
        },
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
      registerOsc: (term: FakeTerm) => unknown;
    }) => {
      const slot = { term: pool.makeTerm() };
      pool.state.bound.set(p.leafId, slot);
      pool.state.ownsSize.set(p.leafId, p.ownsSize);
      p.registerOsc(slot.term);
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
    ensureTerminalFace: () => pool.state.faceLoad ?? Promise.resolve(),
    isLeafAltScreen: () => false,
    parkLeafSlot: noop,
    refreshLeafSlot: noop,
    setLeafOwnsSize: (id: number, owns: boolean) => {
      pool.state.ownsSize.set(id, owns);
    },
    setSlotFocused: noop,
    focusSlot: (id: number) => pool.state.focus.push(`focus:${id}`),
    focusSlotOnShow: (id: number) => pool.state.focus.push(`show:${id}`),
    poolSize: () => 0,
    poolSlotStats: () => [],
    applyBackgroundActive: noop,
    applyCursorBlink: noop,
    applyTheme: noop,
    applyScrollback: noop,
    applyWebglPreference: noop,
  };
});

type OwnerHandler = (event: { payload: unknown }) => void;
const link = vi.hoisted(() => ({ heard: [] as OwnerHandler[] }));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_event: string, fn: OwnerHandler) => {
    link.heard.push(fn);
    return () => {
      link.heard = link.heard.filter((f) => f !== fn);
    };
  },
}));

/** `share.rs`'s `Ownership`, as `hylla:terminal-owner` carries it. */
function ownerWord(
  connection: number,
  device: string,
  size: { cols: number; rows: number } | null,
) {
  const holder = { device, connection };
  return { pty: 41, holder, holdMs: 400, owner: holder, size };
}

function sayOwner(word: unknown): void {
  for (const fn of link.heard) fn({ payload: word });
}

vi.mock("@/lib/fonts", () => ({ ensureMonoFontsLoaded: async () => {} }));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: () => null }));
vi.mock("@/modules/settings/preferences", () => {
  const prefs = { terminalShell: "", terminalReplayRingBytes: 65_536 };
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

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  clearMocks();
  pool.state.bound.clear();
  pool.state.ownsSize.clear();
  pool.state.fitOnBind = null;
  pool.state.focus = [];
  pool.state.faceLoad = null;
  link.heard = [];
});

// WebGL draws an installed font only once it is registered as a web font; a
// terminal bound before that sizes and draws its first screen in another font.
describe("a terminal's first draw", () => {
  it("waits for the terminal's installed face to load", async () => {
    let faceLoaded = () => {};
    pool.state.faceLoad = new Promise<void>((r) => {
      faceLoaded = r;
    });
    const leafId = nextLeaf++;
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container: { current: document.createElement("div") },
        visible: true,
      }),
    );
    // Long enough for everything else the session waits on to settle.
    await new Promise((r) => setTimeout(r, 50));
    expect(pool.state.bound.has(leafId)).toBe(false);
    faceLoaded();
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
  });
});

// Whether a show may focus is the pool's to say (`focusSlotOnShow`); the
// session must ask it rather than focus outright, or the phone's keyboard
// rises every time a terminal is opened from the tab bar.
describe("a terminal coming on screen", () => {
  it("asks the pool's on-show focus, never a bare focus", async () => {
    const { leafId, hook } = await mount();
    await waitFor(() => expect(pool.state.focus).toContain(`show:${leafId}`));
    expect(pool.state.focus).not.toContain(`focus:${leafId}`);
    // A tap is a different thing: it focuses outright.
    hook.result.current.focus();
    expect(pool.state.focus).toContain(`focus:${leafId}`);
  });
});

let nextLeaf = 1000;

async function mount(remote?: RemoteTarget) {
  const mod = session;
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

  /**
   * DL-524: the computer sends up to its declared 2 MiB. A tab out of sight
   * parks the replay until it binds, and must not cut it to a smaller size of
   * its own.
   */
  it("a 2 MiB replay to a tab out of sight comes back whole when it binds", async () => {
    const { mod, leafId, conn, hook } = await mountRemote();
    hook.unmount();
    const line = `${"replayed line ".padEnd(62, ".")}\r\n`;
    const chunk = line.repeat(1024);
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    conn.emit("frame", { kind: "output", data: bytes("first-line\r\n") });
    for (let i = 0; i < 32; i++) {
      conn.emit("frame", { kind: "output", data: bytes(chunk) });
    }
    conn.emit("frame", { kind: "output", data: bytes("last-line\r\n") });
    conn.emit("frame", { kind: "replay-end" });
    const sent = 12 + 32 * chunk.length + 11;
    expect(sent).toBeGreaterThan(2 * 1024 * 1024);
    expect(statsOf(mod, leafId)?.ringBytes).toBe(sent);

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
    term.flush();
    const drawn = term.events.join("");
    expect(drawn).toContain("first-line");
    expect(drawn).toContain("last-line");
    expect(drawn).not.toContain("dropped");
  });

  /**
   * A cut replay is all the phone has of what scrolled away on the computer.
   * The pane says so beside the grid (`historyTop.ts`); written into the grid
   * it sat at the program's cursor and the program's next redraw wrote over it.
   */
  it("a cut replay marks the leaf cut and writes nothing into the grid", async () => {
    const { mod, leafId, conn } = await mountRemote();
    const term = termOf(leafId);
    term.flush();
    term.events.length = 0;
    let heard = 0;
    const off = mod.subscribeReplayCut(leafId, () => {
      heard += 1;
    });
    conn.emit("frame", { kind: "replay-begin", truncated: true });
    conn.emit("frame", { kind: "output", data: bytes("replayed") });
    conn.emit("frame", { kind: "replay-end" });
    term.flush();
    expect(mod.leafReplayCut(leafId)).toBe(true);
    expect(heard).toBe(1);
    expect(term.events).toEqual(["reset", "write:replayed"]);

    // A later whole replay has the computer's every line again.
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    conn.emit("frame", { kind: "replay-end" });
    expect(mod.leafReplayCut(leafId)).toBe(false);
    expect(heard).toBe(2);
    off();
  });

  /**
   * A replay opens with the modes the desktop's terminal is in, focus
   * reporting among them, and xterm answers a mode switch or a query as if
   * typed. Sent on, every reconnect told the program its terminal lost focus.
   */
  it("a replay's own answers reach nobody, and typing after it does", async () => {
    const { leafId, conn } = await mountRemote();
    const term = termOf(leafId);
    term.flush();
    const bridge = pool.state.adapter?.resolveLeaf(leafId);
    conn.emit("frame", { kind: "replay-begin", truncated: true });
    conn.emit("frame", { kind: "output", data: bytes("\x1b[?1004h\x1b[c") });
    conn.emit("frame", { kind: "replay-end" });
    // xterm's answers while it parses the replay.
    bridge?.writeToPty("\x1b[O\x1b[?1;2c");
    term.flush();
    bridge?.writeToPty("k");
    // A second replay, cut short by a dropped link, then a whole one: one
    // end releases the mute however many began.
    conn.emit("frame", { kind: "replay-begin", truncated: true });
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    conn.emit("frame", { kind: "replay-end" });
    term.flush();
    bridge?.writeToPty("j");
    await waitFor(() =>
      expect(conn.sendInput.mock.calls.map(([d]) => d)).toEqual(["k", "j"]),
    );
  });

  // A drop pastes through the pool, which asks this before pasting: typing
  // muted for a replay must never be shown as delivered.
  it("says it refuses typing while a replay parses, and takes it after", async () => {
    const { leafId, conn } = await mountRemote();
    const term = termOf(leafId);
    term.flush();
    const bridge = pool.state.adapter?.resolveLeaf(leafId);
    expect(bridge?.inputRefusal()).toBeNull();
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    conn.emit("frame", { kind: "output", data: bytes("hello") });
    conn.emit("frame", { kind: "replay-end" });
    expect(bridge?.inputRefusal()).toMatch(/redrawing its screen/);
    term.flush();
    expect(bridge?.inputRefusal()).toBeNull();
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
    const mod = session;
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
    const mod = session;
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

  /**
   * The screen is said BEFORE it is needed: the desktop resizes the terminal to
   * it the instant this phone takes control, so a phone that measured and told
   * nobody takes control at the other device's size.
   */
  it("tells the desktop this phone's screen, and repeats nothing unchanged", async () => {
    const { mod, leafId } = await mountRemote();
    mod.reportRemoteScreen(leafId, 51, 43);
    mod.reportRemoteScreen(leafId, 51, 43);
    mod.reportRemoteScreen(leafId, 40, 30);
    await microtasks();

    expect(calls).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 51, rows: 43 } },
      { cmd: "pty_resize", args: { id: 3, cols: 40, rows: 30 } },
    ]);
  });

  it("says this phone's screen again on a replay: a fresh attach forgot it", async () => {
    const { mod, leafId, conn } = await mountRemote();
    mod.reportRemoteScreen(leafId, 51, 43);
    await microtasks();
    calls.length = 0;

    conn.emit("frame", { kind: "replay-begin", truncated: false });
    await microtasks();

    expect(calls).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 51, rows: 43 } },
    ]);
  });

  /** A refused screen leaves this phone taking control at the desktop's size. */
  it("shows a refused screen in the pane rather than swallowing it", async () => {
    const { mod, leafId } = await mountRemote();
    mockIPC((cmd) => {
      if (cmd === "pty_resize") throw new Error("no session");
      return null;
    });

    mod.reportRemoteScreen(leafId, 51, 43);
    await microtasks();
    await microtasks();

    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).toContain(
      "[hylla] this phone's size was refused: Error: no session",
    );
  });

  /**
   * A link that is away is the link dot's to say. Grid text about it stays in
   * the scrollback after the link is back, reading as a fault; and the screen
   * the phone measured meanwhile still has to reach the desktop, once.
   */
  it("holds a screen measured with the link away and says it once on the next attach", async () => {
    const { mod, leafId, conn } = await mountRemote();
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    let linkUp = false;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      if (!linkUp) throw new RemoteNotConnected(cmd);
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      return null;
    });

    mod.reportRemoteScreen(leafId, 51, 43);
    mod.reportRemoteScreen(leafId, 40, 30);
    await microtasks();
    await microtasks();
    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).not.toContain("[hylla]");
    expect(calls).toEqual([]);

    linkUp = true;
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    await microtasks();

    expect(calls).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 40, rows: 30 } },
    ]);
  });

  /**
   * A resize already in flight when the link closes is rejected by the rpc
   * client as `disconnected`, not by the shim: the same drop, in the other shape.
   */
  it("keeps a resize the closing link rejected in flight out of the grid", async () => {
    const { mod, leafId, conn } = await mountRemote();
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    let linkUp = false;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      if (!linkUp) {
        throw new RemoteError(
          "disconnected",
          "link to the desktop closed (1006)",
        );
      }
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      return null;
    });

    mod.reportRemoteScreen(leafId, 44, 33);
    await microtasks();
    await microtasks();
    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).not.toContain("[hylla]");

    linkUp = true;
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    await microtasks();
    expect(calls).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 44, rows: 33 } },
    ]);
  });

  /**
   * A desktop that breaks the protocol ends the link, and the rpc client rejects
   * every call in flight with that reason. It is the link's fault, said on the
   * link dot, never this terminal's: grid text would blame the pane for it.
   */
  it("keeps a resize a protocol failure ended out of the grid, and says it on the next attach", async () => {
    const { mod, leafId, conn } = await mountRemote();
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    let linkUp = false;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      if (!linkUp) {
        throw new RemoteError(
          "protocol",
          "desktop sent OK_JSON for id 9, which has no call in flight",
        );
      }
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      return null;
    });

    mod.reportRemoteScreen(leafId, 46, 31);
    await microtasks();
    await microtasks();
    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).not.toContain("[hylla]");
    expect(term.events.join("")).not.toContain("no call in flight");

    linkUp = true;
    conn.emit("frame", { kind: "replay-begin", truncated: false });
    await microtasks();
    expect(calls).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 46, rows: 31 } },
    ]);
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
  /** A desktop leaf's grid IS its terminal, so it has no screen to report. */
  it("reports no screen: nothing mirrors it", async () => {
    const { mod, leafId } = await mount();
    calls.length = 0;

    mod.reportRemoteScreen(leafId, 51, 43);
    await microtasks();

    expect(calls.map((c) => c.cmd)).toEqual([]);
  });

  it("owns its size, so the pool still fits it to its container", async () => {
    const { leafId } = await mount();
    expect(pool.state.ownsSize.get(leafId)).toBe(true);
  });

  it("still calls the existing pty commands", async () => {
    const { mod, leafId } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    expect(calls[0].cmd).toBe("pty_open");
    // The terminal's own replay ring, so a reload needs no phone link.
    expect(calls[0].args.replayRingBytes).toBe(65_536);
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(true);
    pool.state.adapter?.resolveLeaf(leafId)?.resizePty(90, 20);
    mod.disposeSession(leafId);
    await waitFor(() =>
      // `terminal_owner` is the mount read: a desktop leaf asks who has its
      // session rather than waiting for a keystroke to learn it lost the size.
      expect(calls.map((c) => c.cmd)).toEqual([
        "pty_open",
        "terminal_owner",
        "pty_has_foreground_process",
        "pty_resize",
        "pty_close",
      ]),
    );
    expect(calls[3].args).toEqual({ id: 41, cols: 90, rows: 20 });
  });

  /**
   * One PTY, one size (DL-361). The desktop's own resize is REFUSED while a
   * phone has the terminal, so a window that keeps fitting to its container
   * draws every line wrapped at a column the shell is not using.
   */
  it("follows the owner's size while a phone has it, and fits again when it comes back", async () => {
    const { mod, leafId } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    await waitFor(() => expect(link.heard.length).toBeGreaterThan(0));
    const term = termOf(leafId);
    const sized = () => calls.filter((c) => c.cmd === "pty_resize").length;

    sayOwner(ownerWord(3, "iPhone", { cols: 43, rows: 28 }));
    await waitFor(() => expect(pool.state.ownsSize.get(leafId)).toBe(false));
    term.flush();
    const followed: [number, number] = [term.cols, term.rows];
    const before = sized();
    pool.state.adapter?.resolveLeaf(leafId)?.resizePty(120, 40);
    // The SIGWINCH kick moves the PTY twice; it is this window's to send only
    // while the size is this window's.
    pool.state.adapter?.resolveLeaf(leafId)?.kickPty(120, 40);
    const theirs = sized() - before;

    sayOwner(ownerWord(0, "this Mac", { cols: 43, rows: 28 }));
    await waitFor(() => expect(pool.state.ownsSize.get(leafId)).toBe(true));
    pool.state.adapter?.resolveLeaf(leafId)?.resizePty(120, 40);
    const back = sized() - before - theirs;

    expect([followed, theirs, back, calls[calls.length - 1].args]).toEqual([
      [43, 28],
      0,
      1,
      { id: 41, cols: 120, rows: 40 },
    ]);
  });

  /**
   * A slot is handed back and re-taken constantly. A rebind that declared this
   * grid its own would fit it to the container and undo the follow, and the
   * release would feed the owner's size back as this leaf's own.
   */
  it("re-binding while a phone has it keeps the owner's size and never adopts it", async () => {
    const { mod, leafId, hook } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    await waitFor(() => expect(link.heard.length).toBeGreaterThan(0));
    sayOwner(ownerWord(3, "iPhone", { cols: 43, rows: 28 }));
    await waitFor(() => expect(pool.state.ownsSize.get(leafId)).toBe(false));

    hook.unmount();
    // The fit a rebind would land on if this grid declared itself its own.
    pool.state.fitOnBind = [100, 30];
    const container = { current: document.createElement("div") };
    renderHook(() =>
      mod.useTerminalSession({ leafId, container, visible: true }),
    );
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    term.flush();

    expect([
      pool.state.ownsSize.get(leafId),
      [term.cols, term.rows],
      calls.filter((c) => c.cmd === "pty_resize").length,
      // The release must not feed the phone's grid back as this leaf's own.
      [statsOf(mod, leafId)?.cols, statsOf(mod, leafId)?.rows],
    ]).toEqual([false, [43, 28], 0, [0, 0]]);
  });

  it("stops watching who owns the terminal when the leaf goes", async () => {
    const before = link.heard.length;
    const { mod, leafId } = await mount();
    await waitFor(() => expect(link.heard.length).toBe(before + 1));

    mod.disposeSession(leafId);

    await waitFor(() => expect(link.heard.length).toBe(before));
  });

  it("a leaf restored after a reload takes over its live shell and starts none", async () => {
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        return { cols: 80, rows: 24, replayed: "truncated", replayBytes: 0 };
      }
      return null;
    });
    const leafId = nextLeaf;
    session.claimRestoredPty(leafId, 57);
    const { mod } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(57)).toBe(leafId));
    const term = termOf(leafId);
    term.flush();

    expect(calls.map((c) => c.cmd)).not.toContain("pty_open");
    expect(calls.find((c) => c.cmd === "pty_reattach")?.args.id).toBe(57);
    expect(term.events.join("")).toContain("Older output was trimmed");
  });

  type Sent = { onmessage: (m: ArrayBuffer) => void };
  const send = (channel: unknown, text: string) =>
    (channel as Sent).onmessage(bytes(text).buffer as ArrayBuffer);
  const typed = () =>
    calls
      .filter((c) => c.cmd === "pty_write")
      .map((c) => new TextDecoder().decode(c.args as unknown as Uint8Array));

  /** A reattach whose `pty_reattach` runs `during` with the page's data channel. */
  async function reattachWith(
    reply: Record<string, unknown>,
    during: (onData: unknown, leafId: number) => void,
  ) {
    const leafId = nextLeaf;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        during((args as { onData: unknown }).onData, leafId);
        return reply;
      }
      return null;
    });
    session.claimRestoredPty(leafId, 57);
    const m = await mount();
    await waitFor(() => expect(m.mod.leafIdForPty(57)).toBe(leafId));
    return m;
  }

  it("replayed output types nothing into the live shell", async () => {
    const replay = "prompt$ \x1b[c\x1b[6n";
    const { leafId } = await reattachWith(
      { cols: 80, rows: 24, replayed: "full", replayBytes: replay.length },
      (onData) => send(onData, replay),
    );
    const bridge = pool.state.adapter?.resolveLeaf(leafId);
    // xterm's answers to the replayed DA1 and DSR, while it parses the replay.
    bridge?.writeToPty("\x1b[?1;2c\x1b[1;9R");
    termOf(leafId).flush();
    bridge?.writeToPty("ls\r");
    await waitFor(() => expect(typed()).toEqual(["ls\r"]));
  });

  it("a replay is parsed at the size it was recorded at, then the grid returns", async () => {
    const { leafId } = await reattachWith(
      { cols: 100, rows: 30, replayed: "full", replayBytes: 6 },
      (onData) => send(onData, "REPLAY"),
    );
    const term = termOf(leafId);
    term.flush();
    expect(term.events).toEqual([
      "resize:100x30",
      "write:REPLAY",
      "resize:80x24",
    ]);
  });

  it("a replay arriving after the reply still comes first, and its note after it", async () => {
    const { leafId } = await reattachWith(
      { cols: 80, rows: 24, replayed: "truncated", replayBytes: 6 },
      (onData) =>
        setTimeout(() => {
          send(onData, "REPLAY");
          send(onData, "LIVE");
        }, 0),
    );
    const term = termOf(leafId);
    await waitFor(() => {
      term.flush();
      expect(term.events.join("|")).toContain("LIVE");
    });
    const shown = term.events.join("|");
    expect(shown.indexOf("REPLAY")).toBeLessThan(shown.indexOf("trimmed"));
    expect(shown.indexOf("trimmed")).toBeLessThan(shown.indexOf("LIVE"));
  });

  it("a replay parked while the leaf had no grid stays muted until it parses", async () => {
    const replay = "prompt$ \x1b[6n";
    const leafId = nextLeaf++;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        // Another leaf took the grid, so the replay waits in the ring.
        pool.state.bound.delete(leafId);
        send((args as { onData: unknown }).onData, replay);
        return { cols: 80, rows: 24, replayed: "full", replayBytes: 14 };
      }
      return null;
    });
    session.claimRestoredPty(leafId, 57);
    const mod = session;
    const first = renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container: { current: document.createElement("div") },
        visible: true,
      }),
    );
    await waitFor(() => expect(mod.leafIdForPty(57)).toBe(leafId));
    expect(pool.state.bound.has(leafId)).toBe(false);
    first.unmount();
    const container = { current: document.createElement("div") };
    renderHook(() =>
      mod.useTerminalSession({ leafId, container, visible: true }),
    );
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const bridge = pool.state.adapter?.resolveLeaf(leafId);
    bridge?.writeToPty("\x1b[1;9R");
    const term = termOf(leafId);
    term.flush();
    expect(term.events.join("")).toContain("prompt$");
    bridge?.writeToPty("ls\r");
    await waitFor(() => expect(typed()).toEqual(["ls\r"]));
  });

  it("a respawn after a parked replay types into the new shell", async () => {
    const leafId = nextLeaf++;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        pool.state.bound.delete(leafId);
        send((args as { onData: unknown }).onData, "old$ ");
        return { cols: 80, rows: 24, replayed: "full", replayBytes: 5 };
      }
      if (cmd === "pty_open") return 41;
      return null;
    });
    session.claimRestoredPty(leafId, 57);
    const mod = session;
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container: { current: document.createElement("div") },
        visible: true,
      }),
    );
    await waitFor(() => expect(mod.leafIdForPty(57)).toBe(leafId));
    expect(pool.state.bound.has(leafId)).toBe(false);

    await mod.respawnSession(leafId);
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("ls\r");
    await waitFor(() => expect(typed()).toEqual(["ls\r"]));
  });

  it.each([
    ["plain", false],
    ["blocks", true],
  ])("a replay neither copies to the clipboard nor moves the directory (%s)", async (_mode, blocks) => {
    const copied: string[] = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async (t: string) => void copied.push(t) },
    });
    const dirs: string[] = [];
    const clip = (t: string) => `\x1b]52;c;${btoa(t)}\x07`;
    const cwd = (d: string) => `\x1b]7;file://host${d}\x07`;
    const replay = `${clip("old-copy")}${cwd("/old/dir")}old$ `;
    const leafId = nextLeaf++;
    let onData: unknown = null;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        onData = (args as { onData: unknown }).onData;
        send(onData, replay);
        return {
          cols: 80,
          rows: 24,
          replayed: "full",
          replayBytes: bytes(replay).length,
        };
      }
      return null;
    });
    session.claimRestoredPty(leafId, 57);
    const mod = session;
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container: { current: document.createElement("div") },
        visible: true,
        blocks,
        onCwd: (d: string) => dirs.push(d),
      }),
    );
    await waitFor(() => expect(mod.leafIdForPty(57)).toBe(leafId));
    const term = termOf(leafId);
    term.flush();
    await microtasks();
    expect([copied, dirs]).toEqual([[], []]);
    // A file dropped on it goes to the folder the shell reports now, never one
    // a replay re-parsed.
    expect(mod.leafCwd(leafId)).toBeNull();

    // Live output after the replay still reaches both.
    send(onData, `${clip("new-copy")}${cwd("/new/dir")}new$ `);
    term.flush();
    await microtasks();
    expect([copied, dirs]).toEqual([["new-copy"], ["/new/dir"]]);
    expect(mod.leafCwd(leafId)).toBe("/new/dir");
  });

  it("a restored shell that is gone falls back to a new one", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach")
        throw new Error("pty_reattach: no session 57");
      if (cmd === "pty_open") return 41;
      return null;
    });
    try {
      const leafId = nextLeaf;
      session.claimRestoredPty(leafId, 57);
      const { mod } = await mount();
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      expect(calls.map((c) => c.cmd).slice(0, 2)).toEqual([
        "pty_reattach",
        "pty_open",
      ]);
    } finally {
      warn.mockRestore();
    }
  });

  it("a restored shell that ended while no window held it keeps its screen, says so, and starts none", async () => {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        send((args as { onData: unknown }).onData, "LASTOUT");
        return {
          cols: 80,
          rows: 24,
          replayed: "full",
          replayBytes: 7,
          exited: 9,
          lost: null,
        };
      }
      if (cmd === "pty_open") return 41;
      return null;
    });
    session.claimRestoredPty(leafId, 57);
    const container = { current: document.createElement("div") };
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container,
        visible: true,
        onExit: (code: number) => exits.push(code),
      }),
    );
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    await waitFor(() => {
      term.flush();
      expect(term.events.join("")).toContain("has ended");
    });
    const shown = term.events.join("|");
    expect(shown.indexOf("LASTOUT")).toBeLessThan(shown.indexOf("has ended"));
    expect(shown).toContain("exit code 9");
    // Closing the pane is what an exit does; this shell's screen must stay.
    expect(exits).toEqual([]);
    expect(calls.map((c) => c.cmd)).not.toContain("pty_open");
    // Kept until the user is done with it: a quit now must find it again.
    expect(calls.map((c) => c.cmd)).not.toContain("pty_close");
    expect(session.ptyIdForLeaf(leafId)).toBe(57);

    // Enter asks for a new shell, as after any shell that could not start,
    // and only then lets the ended one go.
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("\r");
    await waitFor(() => expect(session.leafIdForPty(41)).toBe(leafId));
    expect(
      calls.filter((c) => c.cmd === "pty_close").map((c) => c.args.id),
    ).toEqual([57]);
  });

  it("a restored shell whose terminal service stopped says so in plain words and is kept", async () => {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_reattach") {
        // After the reply, as a channel message may be: the words must still
        // land under the screen, never above it.
        const onData = (args as { onData: unknown }).onData;
        setTimeout(() => send(onData, "BEFORE"), 30);
        return {
          cols: 80,
          rows: 24,
          replayed: "full",
          replayBytes: 6,
          exited: null,
          lost: "The terminal service stopped, so this shell has ended.",
        };
      }
      return null;
    });
    session.claimRestoredPty(leafId, 58);
    const container = { current: document.createElement("div") };
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container,
        visible: true,
        onExit: (code: number) => exits.push(code),
      }),
    );
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    await waitFor(() => {
      term.flush();
      expect(term.events.join("")).toContain("terminal service stopped");
    });
    const shown = term.events.join("");
    expect(shown).toContain("Press Enter for a new shell.");
    expect(shown).not.toContain("exit code");
    expect(shown.indexOf("BEFORE")).toBeGreaterThan(-1);
    expect(shown.indexOf("BEFORE")).toBeLessThan(
      shown.indexOf("terminal service stopped"),
    );
    expect(exits).toEqual([]);
    expect(session.ptyIdForLeaf(leafId)).toBe(58);
    expect(calls.map((c) => c.cmd)).not.toContain("pty_close");
  });

  it("a shown shell lost to a stopped service keeps its pane, says so, and Enter starts a new one", async () => {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    let opened = 0;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_open") {
        opened += 1;
        return opened === 1 ? 61 : 62;
      }
      return null;
    });
    const container = { current: document.createElement("div") };
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container,
        visible: true,
        onExit: (code: number) => exits.push(code),
      }),
    );
    await waitFor(() => expect(session.leafIdForPty(61)).toBe(leafId));
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    session.markPtyLost(
      61,
      "The terminal service stopped, so this shell has ended.\x1b[2J",
    );
    term.flush();
    const shown = term.events.join("");
    expect(shown).toContain("The terminal service stopped");
    expect(shown).not.toContain("\x1b[2J");
    expect(exits).toEqual([]);
    expect(session.ptyIdForLeaf(leafId)).toBe(61);

    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("\r");
    await waitFor(() => expect(session.leafIdForPty(62)).toBe(leafId));
    expect(
      calls.filter((c) => c.cmd === "pty_close").map((c) => c.args.id),
    ).toEqual([61]);
  });

  /** Mounts a desktop leaf whose `pty_open` hands back its exit channel. */
  async function mountWithExit(visible: boolean) {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    let exitChannel: unknown = null;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_open") {
        exitChannel = (args as { onExit: unknown }).onExit;
        return 41;
      }
      return null;
    });
    const container = { current: document.createElement("div") };
    const hook = renderHook(
      ({ shown }: { shown: boolean }) =>
        session.useTerminalSession({
          leafId,
          container,
          visible: shown,
          onExit: (code: number) => exits.push(code),
        }),
      { initialProps: { shown: visible } },
    );
    await waitFor(() => expect(session.leafIdForPty(41)).toBe(leafId));
    const exit = (code: number) =>
      (exitChannel as { onmessage: (c: number) => void }).onmessage(code);
    return { leafId, exits, exit, hook };
  }

  it("a shell that ends in a tab out of sight keeps its tab, marked ended, and its session", async () => {
    const { leafId, exits, exit, hook } = await mountWithExit(false);
    exit(3);
    await microtasks();
    // Closing the pane is what an exit in the tab being looked at does.
    expect(exits).toEqual([]);
    expect(session.ptyIdForLeaf(leafId)).toBe(41);
    expect(calls.map((c) => c.cmd)).not.toContain("pty_close");

    hook.rerender({ shown: true });
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    term.flush();
    const shown = term.events.join("");
    expect(shown).toContain("This shell has ended (exit code 3).");
    expect(shown).toContain("Press Enter for a new shell.");
    expect(exits).toEqual([]);
    expect(pool.state.adapter?.resolveLeaf(leafId)?.inputRefusal()).toMatch(
      /press Enter in it for a new shell/,
    );

    // Enter starts a new shell, and only then lets the ended one go.
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("\r");
    await waitFor(() =>
      expect(
        calls.filter((c) => c.cmd === "pty_close").map((c) => c.args.id),
      ).toEqual([41]),
    );
  });

  it("a shell that ends in the tab being looked at closes its pane and its session", async () => {
    const { leafId, exits, exit } = await mountWithExit(true);
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    exit(0);
    await waitFor(() => expect(exits).toEqual([0]));
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: "pty_close", args: { id: 41 } }),
    );
    expect(termOf(leafId).events.join("")).not.toContain("has ended");
  });

  it("a tab whose shell was gone at launch says its new shell is new, before anything else", async () => {
    let opened: unknown = null;
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_open") {
        opened = (args as { onData: unknown }).onData;
        return 41;
      }
      return null;
    });
    const leafId = nextLeaf;
    session.claimGoneShell(leafId);
    await mount();
    await waitFor(() => expect(session.leafIdForPty(41)).toBe(leafId));
    send(opened, "fresh$ ");
    const term = termOf(leafId);
    term.flush();
    const shown = term.events.join("");
    const said = shown.indexOf(
      "The shell this tab had ended while Hylla was closed. This is a new shell.",
    );
    expect(said).toBeGreaterThan(-1);
    expect(said).toBeLessThan(shown.indexOf("fresh$ "));

    // Once: a later new shell in the same leaf says nothing of the kind.
    await session.respawnSession(leafId);
    expect(
      termOf(leafId).events.join("").split("This is a new shell").length,
    ).toBe(2);
  });

  it("closing a restored leaf never shown still ends its shell", async () => {
    session.claimRestoredPty(999_001, 58);
    session.disposeSession(999_001);
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: "pty_close", args: { id: 58 } }),
    );
  });

  it("a shell that cannot start is reported as Hylla", async () => {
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
      expect(shown).not.toMatch(FORKED_APP_NAME);
      expect(spawnError.mock.calls.flat().join(" ")).not.toMatch(
        FORKED_APP_NAME,
      );
    } finally {
      spawnError.mockRestore();
    }
  });

  describe("a declared launch command", () => {
    const CMD = "tmux new -A -s orch";

    it("is typed into the new shell a relaunch gives the leaf, once", async () => {
      const leafId = nextLeaf;
      session.claimRestoreLaunch(leafId, CMD);
      const { mod } = await mount();
      await waitFor(() => expect(typed()).toEqual([`${CMD}\r`]));

      // The shell exiting and a new one starting is not a restart.
      await mod.respawnSession(leafId);
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      await microtasks();
      expect(typed()).toEqual([`${CMD}\r`]);
    });

    it("is never typed into a live shell a reload takes back", async () => {
      const { mod, leafId } = await reattachWith(
        { cols: 80, rows: 24, replayed: "full", replayBytes: 0 },
        (_onData, leaf) => session.claimRestoreLaunch(leaf, CMD),
      );
      await microtasks();
      expect(typed()).toEqual([]);

      // Nor held for the next shell: it already ran in this one.
      mockIPC((cmd, args) => {
        if (cmd.startsWith("plugin:event|")) return null;
        calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
        return cmd === "pty_open" ? 41 : null;
      });
      await mod.respawnSession(leafId);
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      await microtasks();
      expect(typed()).toEqual([]);
    });

    it("runs in the new shell when the reloaded one is gone", async () => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      mockIPC((cmd, args) => {
        if (cmd.startsWith("plugin:event|")) return null;
        calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
        if (cmd === "pty_reattach")
          throw new Error("pty_reattach: no session 57");
        if (cmd === "pty_open") return 41;
        return null;
      });
      try {
        const leafId = nextLeaf;
        session.claimRestoredPty(leafId, 57);
        session.claimRestoreLaunch(leafId, CMD);
        await mount();
        await waitFor(() => expect(typed()).toEqual([`${CMD}\r`]));
      } finally {
        warn.mockRestore();
      }
    });

    it("holding a control byte is refused in the terminal and never typed", async () => {
      const leafId = nextLeaf;
      session.claimRestoreLaunch(leafId, "tmux\rrm -rf ~");
      await mount();
      const term = termOf(leafId);
      await waitFor(() => {
        term.flush();
        expect(term.events.join("")).toContain(
          "restart command was not run: it holds a control character",
        );
      });
      expect(typed()).toEqual([]);
    });

    it("is dropped with a leaf closed before it was shown", async () => {
      const leafId = nextLeaf;
      session.claimRestoreLaunch(leafId, CMD);
      session.disposeSession(leafId);
      const { mod } = await mount();
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      await microtasks();
      expect(typed()).toEqual([]);
    });
  });
});

describe("useTerminalSession writes that fail", () => {
  /** `gone` in `src-tauri/src/modules/pty/mod.rs`, as the phone link carries it. */
  const GONE =
    "pty-gone: pty_write: terminal 41 is gone; the desktop no longer has it";

  /** A desktop leaf whose `pty_write` answers `refuse(body)` when it throws. */
  async function mountRefusing(refuse: (body: Uint8Array) => unknown) {
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_open") return 41;
      if (cmd === "pty_write") throw refuse(args as unknown as Uint8Array);
      return null;
    });
    const m = await mount();
    await waitFor(() => expect(m.mod.leafIdForPty(41)).toBe(m.leafId));
    return m;
  }

  const shownIn = async (leafId: number) => {
    await new Promise((r) => setTimeout(r, 0));
    const term = termOf(leafId);
    term.flush();
    return term.events.join("");
  };

  it("a terminal the desktop no longer has is said in the pane and handed to whoever closes it", async () => {
    const { mod, leafId } = await mountRefusing(() => GONE);
    const gone: number[] = [];
    const off = mod.subscribePtyGone((leaf) => gone.push(leaf));
    try {
      pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("touch file\r");
      await waitFor(() => expect(gone).toEqual([leafId]));
      const shown = await shownIn(leafId);
      expect(shown).toContain("The desktop no longer has this terminal.");
      expect(statsOf(mod, leafId)?.shellExited).toBe(true);
    } finally {
      off();
    }
  });

  it("a refusal is shown in the pane, once, never swallowed", async () => {
    const { leafId, hook } = await mountRefusing(
      () =>
        "pty_write: terminal 41 was opened by another phone; only that phone may use it",
    );
    hook.result.current.write("a");
    hook.result.current.write("b");
    const shown = await shownIn(leafId);
    expect(shown.split("was opened by another phone").length).toBe(2);
    expect(shown).toContain("[hylla] Typing did not reach this shell:");
  });

  it("a link that is away says Not sent once, not per keystroke", async () => {
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const { leafId } = await mountRefusing(
      () => new RemoteNotConnected("pty_write"),
    );
    const bridge = pool.state.adapter?.resolveLeaf(leafId);
    bridge?.writeToPty("l");
    bridge?.writeToPty("s");
    const shown = await shownIn(leafId);
    expect(shown.split("not sent").length).toBe(2);
    // The same words the cover over this terminal says.
    expect(shown).toContain(
      "Typing is not sent. Type it again once it is back.",
    );
  });

  it("a write the desktop took before the link paused never says Not sent", async () => {
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const { leafId } = await mountRefusing(
      () => new RemoteError("disconnected", "the desktop paused the link"),
    );
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("ls\r");
    const shown = await shownIn(leafId);
    expect(shown.toLowerCase()).not.toContain("not sent");
    expect(shown).not.toContain("[hylla]");
  });

  it("a write that never left the phone still says Not sent", async () => {
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const { leafId } = await mountRefusing(
      () =>
        new RemoteError(
          "disconnected",
          "the desktop paused the link: cannot run `pty_write`",
          undefined,
          true,
        ),
    );
    pool.state.adapter?.resolveLeaf(leafId)?.writeToPty("ls\r");
    const shown = await shownIn(leafId);
    expect(shown.split("not sent").length).toBe(2);
  });
});

// The phone's own terminal is bound to channels on one link. A dropped link
// ends them, so typing still reaches the shell while its output reaches
// nobody, until the new link takes the output back.
describe("useTerminalSession own terminal across a dropped link", () => {
  /** `gone` in `src-tauri/src/modules/pty/mod.rs`, as the phone link carries it. */
  const GONE =
    "pty-gone: remote_pty_reattach: terminal 41 is gone; the desktop no longer has it";

  type Sent = { onmessage: (m: ArrayBuffer) => void };
  const send = (channel: unknown, text: string) =>
    (channel as Sent).onmessage(bytes(text).buffer as ArrayBuffer);
  const reattaches = () =>
    calls.filter((c) => c.cmd === "remote_pty_reattach").map((c) => c.args.id);

  afterEach(() => {
    setLinkStatus("connecting");
  });

  /** An own leaf whose `remote_pty_reattach` answers `answer(onData)`. */
  async function mountOwn(answer: (onData: unknown) => unknown) {
    mockIPC((cmd, args) => {
      if (cmd.startsWith("plugin:event|")) return null;
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "pty_open") return 41;
      if (cmd === "remote_pty_reattach")
        return answer((args as { onData: unknown }).onData);
      return null;
    });
    const m = await mount();
    await waitFor(() => expect(m.mod.leafIdForPty(41)).toBe(m.leafId));
    return m;
  }

  const relink = () => {
    setLinkStatus("live");
    setLinkStatus("lost");
    setLinkStatus("live");
  };

  it("takes its output back on the new link, the screen redrawn from the replay", async () => {
    let channel: unknown = null;
    const { leafId } = await mountOwn((onData) => {
      channel = onData;
      send(onData, "SCREEN-AGAIN");
      return {
        cols: 80,
        rows: 24,
        replayed: "full",
        replayBytes: 12,
        exited: null,
        lost: null,
      };
    });
    const term = termOf(leafId);
    term.flush();
    term.events = [];

    relink();
    await waitFor(() => expect(reattaches()).toContain(41));
    await waitFor(() => {
      term.flush();
      expect(term.events).toContain("write:SCREEN-AGAIN");
    });
    send(channel, "LIVE-AFTER");
    term.flush();

    const shown = term.events;
    // The phone's screen already holds what the replay redraws; drawing it
    // over that would show every line twice.
    expect(shown.indexOf("reset")).toBeGreaterThan(-1);
    expect(shown.indexOf("reset")).toBeLessThan(
      shown.indexOf("write:SCREEN-AGAIN"),
    );
    expect(shown.indexOf("write:SCREEN-AGAIN")).toBeLessThan(
      shown.indexOf("write:LIVE-AFTER"),
    );
  });

  /**
   * DL-524: the desktop sends back up to its declared 2 MiB. A tab out of
   * sight parks the replay until it binds, and must not cut it to a smaller
   * size of its own.
   */
  it("a 2 MiB replay to its own tab out of sight comes back whole when it binds", async () => {
    const line = `${"replayed line ".padEnd(62, ".")}\r\n`;
    const replay = bytes(
      `first-line\r\n${line.repeat(32 * 1024)}last-line\r\n`,
    );
    const sent = replay.length;
    expect(sent).toBeGreaterThan(2 * 1024 * 1024);
    const { mod, leafId, hook } = await mountOwn((onData) => {
      (onData as Sent).onmessage(replay.buffer as ArrayBuffer);
      return {
        cols: 80,
        rows: 24,
        replayed: "full",
        replayBytes: sent,
        exited: null,
        lost: null,
      };
    });
    hook.unmount();
    expect(pool.state.bound.has(leafId)).toBe(false);

    relink();
    await waitFor(() => expect(reattaches()).toContain(41));
    await waitFor(() => expect(statsOf(mod, leafId)?.ringBytes).toBe(sent));

    const container = { current: document.createElement("div") };
    renderHook(() =>
      mod.useTerminalSession({ leafId, container, visible: true }),
    );
    await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
    const term = termOf(leafId);
    term.flush();
    const drawn = term.events.join("");
    expect(drawn).toContain("first-line");
    expect(drawn).toContain("last-line");
  });

  it("says a terminal the desktop no longer has, and never takes back a mirrored one", async () => {
    const { mod, leafId } = await mountOwn(() => {
      throw GONE;
    });
    const { conn } = await mountRemote();
    const gone: number[] = [];
    const off = mod.subscribePtyGone((leaf) => gone.push(leaf));
    try {
      relink();
      await waitFor(() => expect(gone).toEqual([leafId]));
      const term = termOf(leafId);
      term.flush();
      expect(term.events.join("")).toContain(
        "The desktop no longer has this terminal.",
      );
      expect(reattaches()).toEqual([41]);
      expect(conn.sendInput).not.toHaveBeenCalled();
    } finally {
      off();
    }
  });
});
