// @vitest-environment jsdom

import { FORKED_APP_NAME } from "@/lib/storageNames";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, vi } from "vitest";
import {
  asEndedTest,
  asTestSignal,
  bufferText,
  DesktopIpc,
  DesktopMirror,
  dropOrphanedStyleSheets,
  fitMeasures,
  type IpcAnswer,
  installTerminalHost,
  it,
  mountSession,
  parsed,
  recordTerminals,
  renderPane,
  resized,
  stillItsTest,
  terminalEvents,
  terminalSent,
} from "../terminalBoundary.test-support";
import type { RemoteTarget } from "./remote-bridge";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

/**
 * The desktop's own answers, across IPC: a shell opens as pty 41, is always
 * busy, and every other command succeeds with nothing to say.
 */
const local: IpcAnswer = (cmd) => {
  if (cmd === "pty_open") return 41;
  if (cmd === "pty_has_foreground_process") return true;
  return null;
};
// Before the modules load: they subscribe to the desktop's events as they do.
const ipc = new DesktopIpc().install();
ipc.reset(local);
installTerminalHost();
recordTerminals();

const session = await import("./useTerminalSession");
const pool = await import("./rendererPool");
const { usePreferencesStore } = await import("@/modules/settings/preferences");
// Loaded up top: its barrel is huge, and importing it inside a test can blow
// the per-test timeout under load.
const { useTabCloseGuards } = await import("@/app/hooks/useTabCloseGuards");

/** Every command the page sent, events excluded. */
const calls = ipc.calls;

const OWNER_EVENT = "hylla:terminal-owner";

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
  ipc.emit(OWNER_EVENT, word);
}

/** Two animation frames: whatever xterm scheduled to draw has drawn. */
const frames = async () => {
  for (let i = 0; i < 2; i++) {
    await new Promise((r) => requestAnimationFrame(() => r(null)));
  }
};

beforeEach(() => {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
  ipc.reset(local);
  fitMeasures(null);
  // The user's declared terminal settings.
  usePreferencesStore.setState({
    terminalShell: "",
    terminalReplayRingBytes: 65_536,
  });
});

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  vi.unstubAllEnvs();
  dropOrphanedStyleSheets();
});

let nextLeaf = 1000;

/** A box the test sizes, as the browser would lay the pane out. */
function container(width = 800, height = 600) {
  const box = { width, height };
  const el = document.createElement("div");
  Object.defineProperty(el, "clientWidth", { get: () => box.width });
  Object.defineProperty(el, "clientHeight", { get: () => box.height });
  return { current: el, box };
}

/** A leaf's session mounted as a pane would; `visible` false is a tab out of sight. */
async function mount(remote?: RemoteTarget, visible = true) {
  stillItsTest();
  const mod = session;
  const leafId = nextLeaf++;
  const box = container();
  const hook = renderHook(
    ({ shown }: { shown: boolean }) =>
      mod.useTerminalSession({
        leafId,
        container: box,
        visible: shown,
        remote,
      }),
    { initialProps: { shown: visible } },
  );
  if (visible) await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
  else await waitFor(() => expect(statsOf(mod, leafId)).toBeDefined());
  return { mod, leafId, hook, box };
}

/** A leaf mirroring desktop session 3, through the phone's real desktop session. */
async function mountRemote(visible = true) {
  const desktop = new DesktopMirror(ipc, local);
  const connection = await desktop.connection();
  const m = await mount({ connection, sessionId: 3 }, visible);
  await waitFor(() => expect(desktop.attaches()).toEqual([3]));
  await waitFor(() => expect(connection.streaming).toBe(true));
  return { ...m, desktop, connection };
}

/** Whether the leaf is drawn in a slot right now. */
const shownLeaf = (leafId: number) => pool.getSlotForLeaf(leafId) !== null;

/**
 * Resolves once the pool has done what a pane's new size asks of the leaf's
 * grid: its debounced fit, then the shell's resize behind it. A fixed wait
 * races the two on a loaded machine.
 */
const fitSettled = (leafId: number) =>
  waitFor(() => {
    const slot = pool.getSlotForLeaf(leafId);
    expect([slot?.fitTimer ?? null, slot?.ptyTimer ?? null]).toEqual([
      null,
      null,
    ]);
  });

/** The real xterm a leaf draws in, with what was done to its screen. */
function termOf(leafId: number) {
  const term = pool.getLiveSlotForLeaf(leafId)?.term;
  if (!term) throw new Error(`leaf ${leafId} has no grid`);
  return {
    term,
    events: terminalEvents(term),
    /** Everything written so far, parsed. */
    flush: () => parsed(term),
    get cols() {
      return term.cols;
    },
    get rows() {
      return term.rows;
    },
    /** A person typing into the grid. */
    type: (data: string) => term.input(data, true),
  };
}

/**
 * Another tab, its grid fitted to the phone at `cols`x`rows`, gone out of
 * sight in a full pool: its kept grid is the only one the next tab can take.
 */
async function anotherTabKeptAGrid(cols: number, rows: number) {
  fitMeasures({ cols, rows });
  const other = await mount();
  fitMeasures(null);
  other.hook.rerender({ shown: false });
  await waitFor(() => expect(shownLeaf(other.leafId)).toBe(false));
  while (pool.poolSize() < pool.POOL_MAX_SIZE) await mount();
}

const bytes = (s: string) => new TextEncoder().encode(s);
const statsOf = (mod: typeof import("./useTerminalSession"), leafId: number) =>
  mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId);
const microtasks = () => new Promise<void>((r) => queueMicrotask(r));
/** What reached a shell, write by write. */
const typed = () =>
  ipc.argsOf("pty_write").map((b) => new TextDecoder().decode(b as Uint8Array));

// Every grid a test opens reads its colours through every style sheet in the
// document. A closed terminal's sheets left behind made each test slower than
// the one before, until tests ran out of time on a loaded machine.
describe("the document a test starts with", () => {
  it("a test opens a terminal and closes it", async () => {
    const { leafId } = await mount();
    session.disposeSession(leafId);
    expect(shownLeaf(leafId)).toBe(false);
  });

  it("holds no style sheet of a terminal an earlier test closed", () => {
    const orphaned = [...document.styleSheets].filter(
      (s) => !s.ownerNode?.isConnected,
    );
    expect(orphaned.map((s) => s.cssRules.length)).toEqual([]);
  });
});

// Vitest moves on from a test that ran out of time while its code still runs.
// That code opening a terminal or speaking for the desktop lands in a later
// test, which then fails on a start or a call that is not its own.
describe("code of a test that ran out of time", () => {
  it("opens no terminal and speaks for no desktop", async () => {
    const before = { leaf: nextLeaf, answer: ipc.answer };
    const refusal = async (act: () => unknown) => {
      try {
        await act();
        return "done";
      } catch (e) {
        return (e as Error).message;
      }
    };
    const tried = await asEndedTest(async () => [
      await refusal(() => mount()),
      await refusal(() => mountSession(before.leaf)),
      await refusal(() => renderPane({ leafId: before.leaf })),
      await refusal(() => {
        ipc.answer = () => "theirs";
      }),
      await refusal(() => ipc.emit(OWNER_EVENT, null)),
    ]);
    const ENDED = "this test has ended; its code stops here";
    expect([tried, nextLeaf, ipc.answer, shownLeaf(before.leaf)]).toEqual([
      [ENDED, ENDED, ENDED, ENDED, ENDED],
      before.leaf,
      before.answer,
      false,
    ]);
  });
});

// WebGL draws an installed font only once it is registered as a web font; a
// terminal bound before that sizes and draws its first screen in another font.
describe("a terminal's first draw", () => {
  afterEach(() => {
    usePreferencesStore.setState({
      terminalFontOverride: false,
      terminalFontFamily: "",
    });
  });

  it("waits for the terminal's installed face to load", async () => {
    // The desktop holds its answer about the font until the test lets it go.
    let faceKnown = () => {};
    const known = new Promise<void>((r) => {
      faceKnown = r;
    });
    ipc.answer = (cmd, args) =>
      cmd === "installed_font_family"
        ? known.then(() => ({
            family: (args as { name: string }).name,
            system: true,
            bold: true,
          }))
        : local(cmd, args);
    usePreferencesStore.setState({
      terminalFontOverride: true,
      terminalFontFamily: "Held Face Mono",
    });
    const leafId = nextLeaf++;
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
      }),
    );
    // Long enough for everything else the session waits on to settle.
    await new Promise((r) => setTimeout(r, 50));
    // Control: the face was asked for, and the grid waits on the answer.
    expect(ipc.commands()).toContain("installed_font_family");
    expect(shownLeaf(leafId)).toBe(false);
    faceKnown();
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
  });
});

// Whether a show may focus is the pool's to say (`focusSlotOnShow`); the
// session must ask it rather than focus outright, or the phone's keyboard
// rises every time a terminal is opened from the tab bar.
describe("a terminal coming on screen", () => {
  it("asks the pool's on-show focus, never a bare focus", async () => {
    vi.stubEnv("MODE", "mobile");
    const focused = vi.spyOn(Terminal.prototype, "focus");
    try {
      const { leafId, hook } = await mount();
      const term = termOf(leafId).term;
      const focusesOf = () =>
        focused.mock.contexts.filter((t) => t === term).length;
      // The pool unhides a new slot two frames on, then would focus it.
      await frames();
      await frames();
      expect(focusesOf()).toBe(0);
      // A tap is a different thing: it focuses outright.
      hook.result.current.focus();
      expect(focusesOf()).toBe(1);
    } finally {
      focused.mockRestore();
    }
  });
});

// DL-661 item 3: the shells could not be read, so the old one may still run.
// Enter in the pane does what its cover's button does: reads them again,
// never a new shell beside one that may live.
describe("a desktop pane whose shells could not be read", () => {
  it("reads them again on Enter, and starts no shell", async () => {
    const { onShellsAgain } = await import("./reattach");
    const asked = vi.fn(async () => {});
    const off = onShellsAgain(asked);
    try {
      const leafId = nextLeaf;
      session.claimEndedShell(leafId, { kind: "unread", error: "refused" });
      await mount();
      termOf(leafId).type("\r");
      await waitFor(() => expect(asked).toHaveBeenCalledTimes(1));
      expect(ipc.commands()).not.toContain("pty_open");
    } finally {
      off();
    }
  });
});

/** `term`'s lines as written, a line the grid wrapped joined back to its start. */
function writtenLines(term: Terminal): string[] {
  const buffer = term.buffer.active;
  const out: string[] = [];
  for (let i = 0; i < buffer.length; i++) {
    const line = buffer.getLine(i);
    if (!line) continue;
    const text = line.translateToString(!buffer.getLine(i + 1)?.isWrapped);
    if (line.isWrapped && out.length > 0) out[out.length - 1] += text;
    else out.push(text);
  }
  return out;
}

// A program busy past the input timeout once cost the pane its shell: the
// desktop now drops only that typing, and the pane says so where it was typed.
describe("a pane whose program did not read its typing", () => {
  const notices = (leafId: number) =>
    writtenLines(termOf(leafId).term).filter((l) => l.includes("[hylla]"));

  it("says once that the typing was lost, and the shell takes typing again", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    // A word for a shell no pane holds says nothing anywhere.
    ipc.emit(session.PTY_INPUT_DROPPED_EVENT, {
      id: 99,
      undelivered: 3,
      waited_ms: 10000,
    });
    ipc.emit(session.PTY_INPUT_DROPPED_EVENT, {
      id: 41,
      undelivered: 12,
      waited_ms: 10000,
    });
    await waitFor(() => expect(notices(leafId)).toHaveLength(1));
    expect(notices(leafId)).toEqual([
      "[hylla] The program in this terminal did not read your typing for 10 s, so what you typed then was lost. Type it again when the program answers.",
    ]);
    expect(session.endedNotice(leafId)).toBe(null);

    termOf(leafId).type("ls\r");
    await waitFor(() => expect(typed().join("")).toContain("ls\r"));
  });

  // A phone's pane mirrors a desktop shell: the desktop's own pane says the
  // drop, and the page hears the word once however many panes it has.
  it("is said by the desktop's pane alone, on one subscription", async () => {
    // `src-tauri/src/modules/pty/session.rs`'s `INPUT_DROPPED_EVENT`.
    expect(session.PTY_INPUT_DROPPED_EVENT).toBe("hylla:pty-input-dropped");
    const local = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(local.leafId)).toBe(41));
    const other = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(other.leafId)).toBe(41));
    const remote = await mountRemote();
    await waitFor(() => expect(session.leafIdForPty(3)).toBe(remote.leafId));
    expect(ipc.listening(session.PTY_INPUT_DROPPED_EVENT)).toBe(1);

    ipc.emit(session.PTY_INPUT_DROPPED_EVENT, {
      id: 3,
      undelivered: 5,
      waited_ms: 10000,
    });
    ipc.emit(session.PTY_INPUT_DROPPED_EVENT, {
      id: 41,
      undelivered: 5,
      waited_ms: 10000,
    });
    await waitFor(() => expect(notices(local.leafId)).toHaveLength(1));
    await termOf(remote.leafId).flush();
    expect(notices(remote.leafId)).toEqual([]);
  });

  it("names the wait in whole seconds, never zero", () => {
    expect(
      [400, 1499, 1500, 10000].map(
        (ms) => /for (\d+) s,/.exec(session.inputDroppedWords(ms))?.[1],
      ),
    ).toEqual(["1", "1", "2", "10"]);
  });
});

// Proof 5 (K2): a paused service lost a shown pane's connection, unchecked.
// Its Try again found the shell running, but the pane closed the terminal it
// was about to take back: closing a pane's shell ends it.
describe("a pane whose shell a paused service lost", () => {
  // Whether the shell runs is unknown: the pane keeps the tab as "could not
  // be read", with Try again and the desktop's words, never as ended, and
  // never as a stopped service's.
  it("is kept unread with the desktop's words, control bytes gone", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    ipc.emit(session.PTY_LOST_EVENT, {
      id: 41,
      message: "no answer\x1b[2J\x07",
      unchecked: true,
    });
    await waitFor(() => expect(session.endedNotice(leafId)).not.toBe(null));
    expect([session.endedNotice(leafId), session.stoppedUnder(41)]).toEqual([
      { kind: "unread", error: "no answer [2J " },
      false,
    ]);
  });

  // The same loss told without the word unchecked is no kept tab at all:
  // the pane says the words and Enter starts a new shell.
  it("a loss not unchecked keeps no notice", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    ipc.emit(session.PTY_LOST_EVENT, { id: 41, message: "lost, still runs" });
    await waitFor(() =>
      expect(bufferText(termOf(leafId).term)).toContain("lost, still runs"),
    );
    expect(session.endedNotice(leafId)).toBe(null);
  });

  it("takes the same shell back on Try again, never closing it", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    ipc.emit(session.PTY_LOST_EVENT, {
      id: 41,
      message: "the terminal service did not answer",
      unchecked: true,
    });
    await waitFor(() =>
      expect(session.endedNotice(leafId)?.kind).toBe("unread"),
    );
    ipc.answer = (cmd, args) =>
      cmd === "pty_reattach"
        ? {
            cols: 80,
            rows: 24,
            replayed: "full",
            replayBytes: 0,
            exited: null,
            lost: null,
            sizes: [],
          }
        : local(cmd, args);
    // What Try again's read settles a pane whose shell runs to.
    session.fillKeptLeaf(leafId, 41);
    await waitFor(() => expect(ipc.commands()).toContain("pty_reattach"));
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    expect({
      closed: ipc.commands().includes("pty_close"),
      notice: session.endedNotice(leafId),
    }).toEqual({ closed: false, notice: null });
  });
});

// DL-661 on the phone: the terminal service restarted, and the desktop keeps
// its tab on the ended shell. The phone's tab on it is that same tab: it
// shows the ended state the desktop shows, attaches to nothing, and its
// "Start a new shell" starts one on the computer in that tab's place.
describe("a phone tab on a terminal the desktop keeps ended", () => {
  const kept = {
    id: 3,
    cols: 0,
    rows: 0,
    shell_pid: 0,
    kept: { name: "workspace", why: "stopped" as const },
  };

  afterEach(() => session.setKeptOnDesktop([]));

  it("opens on the ended state and attaches nothing", async () => {
    session.setKeptOnDesktop([kept]);
    const desktop = new DesktopMirror(ipc, local);
    const connection = await desktop.connection();
    const { leafId } = await mount({ connection, sessionId: 3 });
    await waitFor(() =>
      expect(session.endedNotice(leafId)).toEqual({
        kind: "ended",
        why: "stopped",
      }),
    );
    expect(ipc.commands()).not.toContain("remote_pty_attach");
  });

  it("an open tab learns its terminal is kept the moment the list says so", async () => {
    const { leafId } = await mountRemote();
    expect(session.endedNotice(leafId)).toBe(null);
    session.setKeptOnDesktop([kept]);
    expect(session.endedNotice(leafId)).toEqual({
      kind: "ended",
      why: "stopped",
    });
  });

  // A tapped push or bell notice opens its tab from this read: the tab must
  // learn from it that the desktop keeps the terminal ended.
  it("reading the computer's listing tells every open tab what it keeps", async () => {
    const { leafId } = await mountRemote();
    const answer = ipc.answer;
    ipc.answer = (cmd, args) =>
      cmd === "remote_sessions" ? [kept] : answer(cmd, args);
    const listed = await session.readDesktopListing();
    expect([listed, session.endedNotice(leafId)]).toEqual([
      [kept],
      { kind: "ended", why: "stopped" },
    ]);
  });

  it("Start a new shell starts one on the computer in the kept tab's place", async () => {
    session.setKeptOnDesktop([kept]);
    const desktop = new DesktopMirror(ipc, local);
    const connection = await desktop.connection();
    ipc.answer = (cmd, args) =>
      cmd === "pty_open" ? { id: 12, shellPid: 1200 } : local(cmd, args);
    const { leafId } = await mount({ connection, sessionId: 3 });
    await waitFor(() => expect(session.endedNotice(leafId)).not.toBe(null));
    const started: unknown[] = [];
    const off = session.subscribeStartedOnDesktop((leaf, opened) =>
      started.push([leaf, opened]),
    );
    try {
      await session.startKeptOnDesktop(leafId);
      expect([
        (ipc.argsOf("pty_open")[0] as { replaces?: number }).replaces,
        started,
      ]).toEqual([3, [[leafId, { id: 12, shellPid: 1200 }]]]);
    } finally {
      off();
    }
  });

  const unread = {
    ...kept,
    kept: { name: "workspace", why: "unread" as const },
  };

  // The desktop could not read whether this tab's old shell still runs, so a
  // new shell could take the place of one that is alive: Enter asks the
  // computer to read again, as the cover's Try again does, and starts nothing.
  it("Enter in a tab whose shell the desktop could not read asks it to read again, and starts nothing", async () => {
    session.setKeptOnDesktop([unread]);
    const desktop = new DesktopMirror(ipc, (cmd, args) =>
      cmd === "remote_sessions" ? [unread] : local(cmd, args),
    );
    const connection = await desktop.connection();
    const { leafId } = await mount({ connection, sessionId: 3 });
    await waitFor(() =>
      expect(session.endedNotice(leafId)?.kind).toBe("unread"),
    );
    termOf(leafId).type("\r");
    await waitFor(() =>
      expect(ipc.argsOf("remote_sessions")).toEqual([{ readAgain: true }]),
    );
    await session.respawnSession(leafId);
    await session.startKeptOnDesktop(leafId);
    expect(ipc.commands()).not.toContain("pty_open");
  });

  // The computer read again, as the phone's Try again asked, and still could
  // not: the phone says so in plain words, as the desktop does, never a
  // button that went back to "Try again" with no word. A listing that later
  // reads takes the words down, because they are no longer true.
  it("Try again that the computer still cannot read says so, until a listing reads", async () => {
    const { READ_AGAIN_FAILED_EVENT } = await import("./reattach");
    const { linkNotices, clearLinkNotices } = await import(
      "@/lib/remote/linkStatus"
    );
    clearLinkNotices();
    session.setKeptOnDesktop([unread]);
    const desktop = new DesktopMirror(ipc, (cmd, args) =>
      cmd === "remote_sessions" ? [unread] : local(cmd, args),
    );
    const connection = await desktop.connection();
    const { leafId } = await mount({ connection, sessionId: 3 });
    await waitFor(() =>
      expect(session.endedNotice(leafId)?.kind).toBe("unread"),
    );
    await session.readKeptAgain();
    expect(linkNotices()).toEqual([]);
    ipc.emit(READ_AGAIN_FAILED_EVENT, { error: "connection refused" });
    await waitFor(() =>
      expect(linkNotices()).toEqual([
        "Your computer still could not read which terminals are running. Each tab is kept as it was.",
      ]),
    );
    session.setKeptOnDesktop([{ id: 3, cols: 80, rows: 24, shell_pid: 77 }]);
    expect(linkNotices()).toEqual([]);
  });

  // The desktop read its shells again and found this one running: the tab
  // shows it again, through a view of its own, and says nothing ended.
  it("a kept tab whose terminal the computer lists running again shows it", async () => {
    session.setKeptOnDesktop([unread]);
    const desktop = new DesktopMirror(ipc, local);
    const connection = await desktop.connection();
    const { leafId } = await mount({ connection, sessionId: 3 });
    await waitFor(() => expect(session.endedNotice(leafId)).not.toBe(null));
    const started: unknown[] = [];
    const off = session.subscribeStartedOnDesktop((leaf, opened) =>
      started.push([leaf, opened]),
    );
    try {
      session.setKeptOnDesktop([{ id: 3, cols: 80, rows: 24, shell_pid: 77 }]);
      expect([session.endedNotice(leafId), started]).toEqual([
        null,
        [[leafId, { id: 3, shellPid: 77 }]],
      ]);
    } finally {
      off();
    }
  });

  // A tab opened on a kept terminal knows it has no shell: it waits for the
  // computer's list to say what that terminal is, never asking to attach to
  // a shell that is not there.
  it("a tab opened on a kept terminal waits for the list, and never attaches to nothing", async () => {
    const desktop = new DesktopMirror(ipc, local);
    const connection = await desktop.connection();
    const { leafId } = await mount({ connection, sessionId: 3, shellPid: 0 });
    await new Promise((r) => setTimeout(r, 50));
    expect(ipc.commands()).not.toContain("remote_pty_attach");
    session.setKeptOnDesktop([kept]);
    await waitFor(() =>
      expect(session.endedNotice(leafId)).toEqual({
        kind: "ended",
        why: "stopped",
      }),
    );
    expect(ipc.commands()).not.toContain("remote_pty_attach");
  });
});

// DL-661 while the desktop runs: its terminal service stopped under a shown
// tab. The tab is kept ended at once, saying why, and its new shell takes its
// place, as a tab kept at a launch does. A phone's tab on it refuses typing.
describe("a terminal service that stops under the running desktop", () => {
  const stopped = {
    message: "The terminal service stopped, so this shell has ended.",
    stopped: true,
  };

  it("keeps the desktop tab ended, and its new shell takes its place", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    ipc.emit("hylla:pty-lost", { id: 41, ...stopped });
    await waitFor(() =>
      expect(session.endedNotice(leafId)).toEqual({
        kind: "ended",
        why: "stopped",
      }),
    );
    await session.respawnSession(leafId);
    expect(
      (
        ipc.argsOf("pty_open")[ipc.argsOf("pty_open").length - 1] as
          | { replaces?: number }
          | undefined
      )?.replaces,
    ).toBe(41);
  });

  it("a connection lost while the shell runs is not kept as ended", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    ipc.emit("hylla:pty-lost", {
      id: 41,
      message: "This terminal lost its connection to its shell.",
      stopped: false,
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(session.endedNotice(leafId)).toBe(null);
  });

  it("a phone tab whose terminal the desktop now keeps ended takes no typing", async () => {
    const { leafId, hook, desktop } = await mountRemote();
    await waitFor(() => expect(session.leafIdForPty(3)).toBe(leafId));
    session.setKeptOnDesktop([
      {
        id: 3,
        cols: 0,
        rows: 0,
        shell_pid: 0,
        kept: { name: "workspace", why: "stopped" },
      },
    ]);
    try {
      hook.result.current.write("pwd\r");
      expect(session.writeToSession(leafId, "ls\r")).toBe(false);
      await new Promise((r) => setTimeout(r, 20));
      expect(desktop.typed()).toEqual([]);
    } finally {
      session.setKeptOnDesktop([]);
    }
  });
});

// A new shell asked for in the desktop's own kept tab says which tab it
// fills, so every phone showing that tab follows it there (DL-661).
describe("a desktop tab kept with its shell ended", () => {
  it("starts a new shell that names the terminal it takes the place of", async () => {
    const leafId = nextLeaf;
    session.claimEndedShell(leafId, { kind: "ended", why: "restart" }, 7);
    await mount();
    await session.respawnSession(leafId);
    expect(
      (ipc.argsOf("pty_open")[0] as { replaces?: number } | undefined)
        ?.replaces,
    ).toBe(7);
  });
});

// The developer's sign-out ruling: nothing of the old computer stays. The
// next pairing's tabs count their leaves from the same numbers, so a session
// kept past the end would open under one of them.
describe("a phone's mirrored terminal when its pairing ends", () => {
  it("keeps neither its unsent input nor its screen for a tab of the next pairing", async () => {
    const { mod, leafId, hook } = await mountRemote();
    mod.setLeafDraft(leafId, "TYPED-for-the-old-computer");
    // The pairing's screen closes as the sign-out lands; the session stays
    // until the pairing's end lets it go.
    hook.unmount();
    const before = mod.getLeafDraft(leafId);
    const { endPairing } = await import("@/lib/remote/linkStatus");
    endPairing();
    expect([before, mod.getLeafDraft(leafId), statsOf(mod, leafId)]).toEqual([
      "TYPED-for-the-old-computer",
      "",
      undefined,
    ]);
  });
});

describe("useTerminalSession remote leaf", () => {
  it("close() sends no kill: disposing a remote leaf detaches the socket only", async () => {
    const { mod, leafId, connection } = await mountRemote();
    await waitFor(() => expect(mod.leafIdForPty(3)).toBe(leafId));
    mod.disposeSession(leafId);
    await Promise.resolve();
    expect(connection.state).toBe("closed");
    expect(typed()).toEqual([]);
    expect(ipc.commands()).toEqual(["remote_pty_attach"]);
  });

  it("Replay-begin reset is queued behind output not yet parsed", async () => {
    const { leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    await term.flush();
    term.events.length = 0;
    desktop.send({ kind: "output", data: bytes("stale") });
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({ kind: "output", data: bytes("fresh") });
    desktop.send({ kind: "replay-end" });
    // Nothing is parsed yet, so a reset outside the queue would land first.
    expect(term.events).toEqual([]);
    await term.flush();
    expect(term.events).toEqual(["write:stale", "reset", "write:fresh"]);
  });

  // Seen on a simulator (proof 5, h3): "Connecting…" went the moment the
  // first bytes arrived, a frame before the grid drew them, so a blank pane
  // showed between the cover and the first screen.
  it("a mirrored leaf has a screen once its grid drew its first bytes, not once they arrived", async () => {
    const { leafHasScreen } = await import("./leafScreen");
    const { leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    await term.flush();
    const before = leafHasScreen(leafId);
    const renders: number[] = [];
    const sub = term.term.onRender(() => renders.push(renders.length));
    desktop.send({ kind: "output", data: bytes("$ ") });
    const atArrival = leafHasScreen(leafId);
    await term.flush();
    const atParse = leafHasScreen(leafId);
    await waitFor(() => expect(leafHasScreen(leafId)).toBe(true));
    sub.dispose();
    expect([before, atArrival, atParse, renders.length > 0]).toEqual([
      false,
      false,
      false,
      true,
    ]);
  });

  it("a mirrored replay is a screen once drawn, not while it is still held for its sizes", async () => {
    const { leafHasScreen } = await import("./leafScreen");
    const { leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    await term.flush();
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({
      kind: "replay-sizes",
      sizes: [{ at: 0, cols: 80, rows: 24 }],
    });
    desktop.send({ kind: "output", data: bytes("P> old screen\r\n") });
    const held = leafHasScreen(leafId);
    desktop.send({ kind: "replay-end" });
    const ended = leafHasScreen(leafId);
    await waitFor(() => expect(leafHasScreen(leafId)).toBe(true));
    expect([held, ended, bufferText(term.term)]).toEqual([
      false,
      false,
      expect.stringContaining("P> old screen"),
    ]);
  });

  // zsh wraps a long line at the margin by writing a space, then `\r\x1b[K`;
  // read at the desktop's later, wider size the erase wipes the line's first
  // row, so a phone reconnecting after a width change lost it.
  it("a phone's replay parses each part at the size it was drawn at", async () => {
    const { leafId, desktop } = await mountRemote();
    const narrow = `P> ${"abcdefghijklmnopqrstuvwxyz0"} \r\x1b[Krest-of-line\r\n`;
    const wide = "P> echo wide\r\nwide\r\n";
    desktop.send({ kind: "size", cols: 100, rows: 30 });
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({
      kind: "replay-sizes",
      sizes: [
        { at: 0, cols: 30, rows: 24 },
        { at: narrow.length, cols: 100, rows: 30 },
      ],
    });
    // Split mid-part, as a large replay crosses the link in frames.
    desktop.send({ kind: "output", data: bytes(narrow.slice(0, 20)) });
    desktop.send({ kind: "output", data: bytes(narrow.slice(20) + wide) });
    desktop.send({ kind: "replay-end" });
    const term = termOf(leafId);
    await term.flush();
    expect(bufferText(term.term).split("\n")).toEqual([
      "P> abcdefghijklmnopqrstuvwxyz0",
      "rest-of-line",
      "P> echo wide",
      "wide",
    ]);
    expect([term.cols, term.rows]).toEqual([100, 30]);
  });

  it("malformed resize metadata cannot shift replay byte offsets", async () => {
    const { leafId, desktop } = await mountRemote();
    const narrow = `P> ${"abcdefghijklmnopqrstuvwxyz0"} \r\x1b[Krest-of-line\r\n`;
    const wide = "P> echo wide\r\nwide\r\n";
    desktop.send({ kind: "size", cols: 100, rows: 30 });
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.sendRaw({ replay: "sizes", sizes: [[0, 30, 24]] });
    desktop.sendRaw({ replay: "sizes", sizes: [[0, 30, null]] });
    desktop.sendRaw({ replay: "sizes", sizes: [[narrow.length, 100, 30]] });
    desktop.send({ kind: "output", data: bytes(narrow + wide) });
    desktop.send({ kind: "replay-end" });
    const term = termOf(leafId);
    await term.flush();
    expect(bufferText(term.term).split("\n").slice(0, 4)).toEqual([
      "P> abcdefghijklmnopqrstuvwxyz0",
      "rest-of-line",
      "P> echo wide",
      "wide",
    ]);
    expect(bufferText(term.term)).toContain("Resize history entry 0");
    desktop.send({ kind: "output", data: bytes("LIVE-AFTER-WARNING\r\n") });
    await term.flush();
    const text = bufferText(term.term);
    expect(text).toContain("LIVE-AFTER-WARNING");
    expect(text.indexOf("LIVE-AFTER-WARNING")).toBeGreaterThan(
      text.indexOf("Resize history entry 0"),
    );
    expect([term.cols, term.rows]).toEqual([100, 30]);
  });

  // A loaded machine makes xterm stop parsing between parts and finish later.
  // The grid's own lock to the desktop's size must not run in that gap, or the
  // narrow part is read at the wide size and its first row is erased.
  it("a replay parsed in slices still reads each part at its own size", async () => {
    const { leafId, desktop } = await mountRemote();
    const narrow = `P> ${"abcdefghijklmnopqrstuvwxyz0"} \r\x1b[Krest-of-line\r\n`;
    desktop.send({ kind: "size", cols: 100, rows: 30 });
    const term = termOf(leafId);
    await term.flush();
    // Every look at the clock is past xterm's time slice: it yields after each
    // write, as it does when the machine is busy.
    let clock = performance.now();
    const slow = vi.spyOn(performance, "now").mockImplementation(() => {
      clock += 1000;
      return clock;
    });
    try {
      desktop.send({ kind: "replay-begin", truncated: false });
      desktop.send({
        kind: "replay-sizes",
        sizes: [
          { at: 0, cols: 30, rows: 24 },
          { at: narrow.length, cols: 100, rows: 30 },
        ],
      });
      desktop.send({ kind: "output", data: bytes(`${narrow}wide\r\n`) });
      desktop.send({ kind: "replay-end" });
      await term.flush();
    } finally {
      slow.mockRestore();
    }
    expect(bufferText(term.term).split("\n")).toEqual([
      "P> abcdefghijklmnopqrstuvwxyz0",
      "rest-of-line",
      "wide",
    ]);
    expect([term.cols, term.rows]).toEqual([100, 30]);
  });

  it("a phone's replay parked out of sight keeps the sizes it was drawn at", async () => {
    const { leafId, desktop, hook } = await mountRemote(false);
    const narrow = `P> ${"abcdefghijklmnopqrstuvwxyz0"} \r\x1b[Krest-of-line\r\n`;
    desktop.send({ kind: "size", cols: 100, rows: 30 });
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({
      kind: "replay-sizes",
      sizes: [
        { at: 0, cols: 30, rows: 24 },
        { at: narrow.length, cols: 100, rows: 30 },
      ],
    });
    desktop.send({ kind: "output", data: bytes(`${narrow}wide\r\n`) });
    desktop.send({ kind: "replay-end" });
    hook.rerender({ shown: true });
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    expect(bufferText(term.term).split("\n")).toEqual([
      "P> abcdefghijklmnopqrstuvwxyz0",
      "rest-of-line",
      "wide",
    ]);
    expect([term.cols, term.rows]).toEqual([100, 30]);
  });

  it("Replay-begin with no grid drops the dormant ring before the replay", async () => {
    const { mod, leafId, desktop } = await mountRemote(false);
    expect(pool.getLiveSlotForLeaf(leafId)).toBeNull();
    desktop.send({ kind: "output", data: bytes("stale") });
    desktop.send({ kind: "replay-begin", truncated: true });
    desktop.send({ kind: "output", data: bytes("fresh") });
    expect(statsOf(mod, leafId)?.ringBytes).toBe(5);
  });

  /**
   * DL-524: the computer sends up to its declared 2 MiB. A tab out of sight
   * parks the replay until it binds, and must not cut it to a smaller size of
   * its own.
   */
  it("a 2 MiB replay to a tab out of sight comes back whole when it binds", async () => {
    const { mod, leafId, desktop, hook } = await mountRemote(false);
    const line = `${"replayed line ".padEnd(62, ".")}\r\n`;
    const chunk = line.repeat(1024);
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({ kind: "output", data: bytes("first-line\r\n") });
    for (let i = 0; i < 32; i++) {
      desktop.send({ kind: "output", data: bytes(chunk) });
    }
    desktop.send({ kind: "output", data: bytes("last-line\r\n") });
    desktop.send({ kind: "replay-end" });
    const sent = 12 + 32 * chunk.length + 11;
    expect(sent).toBeGreaterThan(2 * 1024 * 1024);
    expect(statsOf(mod, leafId)?.ringBytes).toBe(sent);

    hook.rerender({ shown: true });
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    const drawn = term.events.join("");
    expect(drawn).toContain("first-line");
    expect(drawn).toContain("last-line");
    expect(drawn).not.toContain("dropped");
  }, 60_000);

  /**
   * A cut replay is all the phone has of what scrolled away on the computer.
   * The pane says so beside the grid (`historyTop.ts`); written into the grid
   * it sat at the program's cursor and the program's next redraw wrote over it.
   */
  it("a cut replay marks the leaf cut and writes nothing into the grid", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    await term.flush();
    term.events.length = 0;
    let heard = 0;
    const off = mod.subscribeReplayCut(leafId, () => {
      heard += 1;
    });
    desktop.send({ kind: "replay-begin", truncated: true });
    desktop.send({ kind: "output", data: bytes("replayed") });
    desktop.send({ kind: "replay-end" });
    await term.flush();
    expect(mod.leafReplayCut(leafId)).toBe(true);
    expect(heard).toBe(1);
    expect(term.events).toEqual(["reset", "write:replayed"]);

    // A later whole replay has the computer's every line again.
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({ kind: "replay-end" });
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
    const { leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    await term.flush();
    const answered: string[] = [];
    const off = term.term.onData((d) => answered.push(d));
    desktop.send({ kind: "replay-begin", truncated: true });
    desktop.send({ kind: "output", data: bytes("\x1b[?1004h\x1b[c") });
    desktop.send({ kind: "replay-end" });
    await term.flush();
    // Control: xterm did answer the replay's query while it parsed.
    expect(answered.join("")).toContain("\x1b[?1;2c");
    off.dispose();
    term.type("k");
    // A second replay, cut short by a dropped link, then a whole one: one
    // end releases the mute however many began.
    desktop.send({ kind: "replay-begin", truncated: true });
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({ kind: "replay-end" });
    await term.flush();
    term.type("j");
    await waitFor(() => expect(desktop.typed()).toEqual(["k", "j"]));
  });

  // A drop pastes through the pool, which asks this before pasting: typing
  // muted for a replay must never be shown as delivered.
  it("says it refuses typing while a replay parses, and takes it after", async () => {
    const { leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    await term.flush();
    expect(pool.pasteIntoLeaf(leafId, "a")).toEqual({ reached: true });
    desktop.send({ kind: "replay-begin", truncated: false });
    desktop.send({ kind: "output", data: bytes("hello") });
    desktop.send({ kind: "replay-end" });
    const muted = pool.pasteIntoLeaf(leafId, "b");
    expect(muted.reached).toBe(false);
    expect(muted.reached === false && muted.reason).toMatch(
      /redrawing its screen/,
    );
    await term.flush();
    expect(pool.pasteIntoLeaf(leafId, "c")).toEqual({ reached: true });
    await waitFor(() => expect(desktop.typed()).toEqual(["a", "c"]));
  });

  it("incoming Size sets the phone's cols/rows and grid, sending nothing", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    await term.flush();
    expect([term.cols, term.rows]).toEqual([120, 40]);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 120, rows: 40 });
    expect(typed()).toEqual([]);
    expect(ipc.commands()).toEqual(["remote_pty_attach"]);
  });

  it("a container that changes size leaves a remote grid and the desktop's cols/rows alone", async () => {
    const { mod, leafId, desktop, box, connection } = await mountRemote();
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    await termOf(leafId).flush();
    // The phone keyboard opening: the pane shrinks and a fit would give 20x5.
    fitMeasures({ cols: 20, rows: 5 });
    box.box.height = 200;
    resized(box.current);
    await fitSettled(leafId);
    expect([termOf(leafId).cols, termOf(leafId).rows]).toEqual([120, 40]);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 120, rows: 40 });
    expect(typed()).toEqual([]);
    expect(connection.state).toBe("attached");
    expect(ipc.commands()).toEqual(["remote_pty_attach"]);
  });

  it("binds as not owning its size, so the pool never fits the grid to the phone", async () => {
    const { leafId } = await mountRemote();
    expect(pool.getSlotForLeaf(leafId)?.ownsSize).toBe(false);
  });

  it("a grid resized under a remote leaf snaps back to the desktop size", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    const term = termOf(leafId);
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    await term.flush();
    // What FitAddon.fit() does when the phone keyboard opens.
    term.term.resize(40, 12);
    await microtasks();
    expect([term.cols, term.rows]).toEqual([120, 40]);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 120, rows: 40 });
    expect(typed()).toEqual([]);
    expect(ipc.commands()).toEqual(["remote_pty_attach"]);
  });

  it("releasing a remote leaf's slot never adopts the phone's grid size", async () => {
    const { mod, leafId, hook } = await mountRemote();
    // Fitted to the phone before the desktop has sent any Size.
    termOf(leafId).term.resize(40, 12);
    hook.unmount();
    expect(shownLeaf(leafId)).toBe(false);
    expect(statsOf(mod, leafId)).toMatchObject({ cols: 0, rows: 0 });
  });

  it("a failed attach reports the detach and offers no local-shell retry", async () => {
    const mod = session;
    const desktop = new DesktopMirror(ipc, local);
    const connection = await desktop.connection();
    // A connection that cannot attach: this phone already let it go.
    connection.close();
    const leafId = nextLeaf++;
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
        remote: { connection, sessionId: 3 },
      }),
    );
    await waitFor(() => expect(statsOf(mod, leafId)?.shellExited).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    const shown = term.events.join("");
    expect(shown).toContain("[hylla] could not attach to desktop session");
    expect(shown).not.toContain("press Enter to retry");
    term.type("\r");
    await microtasks();
    expect(desktop.attaches()).toEqual([]);
    expect(ipc.commands()).toEqual([]);
  });

  it("checks the desktop mirror's running process and sends input to that session", async () => {
    const { mod, leafId, hook, desktop } = await mountRemote();
    await waitFor(() => expect(mod.leafIdForPty(3)).toBe(leafId));
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(true);
    hook.result.current.write("pwd\r");
    await waitFor(() => expect(desktop.typed()).toEqual(["pwd\r"]));
    expect(ipc.commands()).toEqual([
      "remote_pty_attach",
      "pty_has_foreground_process",
      "pty_write",
    ]);
    expect(
      calls.find((call) => call.cmd === "pty_has_foreground_process")?.args,
    ).toEqual({ id: 3 });
  });

  it("a refused send is shown in the pane, never an unhandled rejection", async () => {
    const { mod, leafId, hook } = await mountRemote();
    await waitFor(() => expect(mod.leafIdForPty(3)).toBe(leafId));
    ipc.answer = (cmd) => {
      if (cmd === "pty_write") throw "socket send failed";
      return null;
    };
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
    const term = termOf(leafId);
    await term.flush();
    expect(term.events.join("")).toContain(
      "[hylla] typing refused: socket send failed",
    );
  });

  it("the detach banner carries the whole reason, uncut", async () => {
    const mod = session;
    const long = `${"x".repeat(400)}END`;
    const desktop = new DesktopMirror(ipc, local);
    desktop.attachReply = () => {
      throw long;
    };
    const connection = await desktop.connection();
    const leafId = nextLeaf++;
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
        remote: { connection, sessionId: 3 },
      }),
    );
    await waitFor(() => expect(statsOf(mod, leafId)?.shellExited).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    const shown = term.events.join("");
    expect(shown).toContain("[hylla] detached from desktop session");
    expect(shown).toContain(`${long}\x1b[0m`);
  });

  it("binding a remote leaf snaps a grid fitted to the phone to the desktop size", async () => {
    const { leafId, desktop, hook } = await mountRemote(false);
    desktop.send({ kind: "size", cols: 120, rows: 40 });
    await anotherTabKeptAGrid(40, 12);
    hook.rerender({ shown: true });
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    expect(term.events).toContain("resize:40x12");
    expect(term.events[term.events.length - 1]).not.toBe("resize:40x12");
    expect([term.cols, term.rows]).toEqual([120, 40]);
    expect(desktop.attaches()).toEqual([3]);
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

    expect(calls.filter((c) => c.cmd === "pty_resize")).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 51, rows: 43 } },
      { cmd: "pty_resize", args: { id: 3, cols: 40, rows: 30 } },
    ]);
  });

  it("says this phone's screen again on a replay: a fresh attach forgot it", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    mod.reportRemoteScreen(leafId, 51, 43);
    await microtasks();
    calls.length = 0;

    desktop.send({ kind: "replay-begin", truncated: false });
    await microtasks();

    expect(calls).toEqual([
      { cmd: "pty_resize", args: { id: 3, cols: 51, rows: 43 } },
    ]);
  });

  /** A refused screen leaves this phone taking control at the desktop's size. */
  it("shows a refused screen in the pane rather than swallowing it", async () => {
    const { mod, leafId } = await mountRemote();
    ipc.answer = (cmd) => {
      if (cmd === "pty_resize") throw new Error("no session");
      return null;
    };

    mod.reportRemoteScreen(leafId, 51, 43);
    await microtasks();
    await microtasks();

    const term = termOf(leafId);
    await term.flush();
    expect(term.events.join("")).toContain(
      "[hylla] this device's size was refused: Error: no session",
    );
  });

  /** The desktop's answer to `pty_resize`: `fail` while the link is down. */
  function linkThatComesBack(fail: (cmd: string) => unknown) {
    const link = { up: false, sized: [] as unknown[] };
    ipc.answer = (cmd, args) => {
      if (cmd !== "pty_resize") return null;
      if (!link.up) throw fail(cmd);
      link.sized.push(args);
      return null;
    };
    return link;
  }

  /**
   * A link that is away is the link dot's to say. Grid text about it stays in
   * the scrollback after the link is back, reading as a fault; and the screen
   * the phone measured meanwhile still has to reach the desktop, once.
   */
  it("holds a screen measured with the link away and says it once on the next attach", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const link = linkThatComesBack((cmd) => new RemoteNotConnected(cmd));

    mod.reportRemoteScreen(leafId, 51, 43);
    mod.reportRemoteScreen(leafId, 40, 30);
    await microtasks();
    await microtasks();
    const term = termOf(leafId);
    await term.flush();
    expect(term.events.join("")).not.toContain("[hylla]");
    // Control: both were tried while the link was down.
    expect(calls.filter((c) => c.cmd === "pty_resize")).toHaveLength(2);
    expect(link.sized).toEqual([]);

    link.up = true;
    desktop.send({ kind: "replay-begin", truncated: false });
    await microtasks();

    expect(link.sized).toEqual([{ id: 3, cols: 40, rows: 30 }]);
  });

  /**
   * A resize already in flight when the link closes is rejected by the rpc
   * client as `disconnected`, not by the shim: the same drop, in the other shape.
   */
  it("keeps a resize the closing link rejected in flight out of the grid", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const link = linkThatComesBack(
      () =>
        new RemoteError("disconnected", "link to the desktop closed (1006)"),
    );

    mod.reportRemoteScreen(leafId, 44, 33);
    await microtasks();
    await microtasks();
    const term = termOf(leafId);
    await term.flush();
    expect(term.events.join("")).not.toContain("[hylla]");

    link.up = true;
    desktop.send({ kind: "replay-begin", truncated: false });
    await microtasks();
    expect(link.sized).toEqual([{ id: 3, cols: 44, rows: 33 }]);
  });

  /**
   * A desktop that breaks the protocol ends the link, and the rpc client rejects
   * every call in flight with that reason. It is the link's fault, said on the
   * link dot, never this terminal's: grid text would blame the pane for it.
   */
  it("keeps a resize a protocol failure ended out of the grid, and says it on the next attach", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const link = linkThatComesBack(
      () =>
        new RemoteError(
          "protocol",
          "desktop sent OK_JSON for id 9, which has no call in flight",
        ),
    );

    mod.reportRemoteScreen(leafId, 46, 31);
    await microtasks();
    await microtasks();
    const term = termOf(leafId);
    await term.flush();
    expect(term.events.join("")).not.toContain("[hylla]");
    expect(term.events.join("")).not.toContain("no call in flight");

    link.up = true;
    desktop.send({ kind: "replay-begin", truncated: false });
    await microtasks();
    expect(link.sized).toEqual([{ id: 3, cols: 46, rows: 31 }]);
  });

  it("a remote leaf never respawns", async () => {
    const { mod, leafId, desktop } = await mountRemote();
    // The desktop session ends: its stream closes over a live link.
    desktop.end();
    await mod.respawnSession(leafId);
    const term = termOf(leafId);
    term.type("\r");
    await microtasks();
    expect(desktop.attaches()).toEqual([3]);
    expect(ipc.commands()).toEqual(["remote_pty_attach"]);
    await term.flush();
    expect(term.events.some((e) => e.includes("session-ended"))).toBe(true);
  });
});

describe("useTerminalSession desktop leaf", () => {
  /** A desktop leaf's grid IS its terminal, so it has no screen to report. */
  it("reports no screen: nothing mirrors it", async () => {
    const { mod, leafId } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    calls.length = 0;

    mod.reportRemoteScreen(leafId, 51, 43);
    await microtasks();

    expect(ipc.commands()).toEqual([]);
  });

  it("owns its size, so the pool still fits it to its container", async () => {
    const { leafId } = await mount();
    expect(pool.getSlotForLeaf(leafId)?.ownsSize).toBe(true);
  });

  /** The pane laid out at a new size, as the pool's observer hears it. */
  async function paneResizedTo(
    leafId: number,
    box: ReturnType<typeof container>,
    cols: number,
    rows: number,
  ) {
    fitMeasures({ cols, rows });
    box.box.width += 1;
    resized(box.current);
    await fitSettled(leafId);
  }

  it("asks before closing when the desktop cannot check the shell's children", async () => {
    const { mod, leafId } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    ipc.reset((cmd) => {
      if (cmd === "pty_has_foreground_process") {
        throw new Error("process status unavailable");
      }
      return local(cmd, {});
    });
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(true);
    expect(ipc.commands()).toEqual(["pty_has_foreground_process"]);
  });

  it("keeps a terminal on check failure until its close is confirmed", async () => {
    const { leafId } = await mount();
    await waitFor(() => expect(session.leafIdForPty(41)).toBe(leafId));
    stillItsTest();
    const disposeTab = vi.fn();
    const tabs = [leafId, leafId + 1].map((id) => ({
      id,
      kind: "terminal" as const,
      spaceId: "close-guard",
      title: "shell",
      paneTree: { kind: "leaf" as const, id },
      activeLeafId: id,
    }));
    const guard = renderHook(() => useTabCloseGuards({ tabs, disposeTab }));
    ipc.reset((cmd) => {
      if (cmd === "pty_has_foreground_process") throw new Error("check failed");
      return local(cmd, {});
    });
    await act(() => guard.result.current.handleClose(leafId));
    expect(guard.result.current.pendingTerminalCloseTab).toBe(leafId);
    expect(disposeTab).not.toHaveBeenCalled();
    act(() => guard.result.current.cancelTerminalClose());
    expect(guard.result.current.pendingTerminalCloseTab).toBeNull();
    expect(disposeTab).not.toHaveBeenCalled();
    await act(() => guard.result.current.handleClose(leafId));
    await act(() => guard.result.current.confirmTerminalClose());
    expect(disposeTab).toHaveBeenCalledExactlyOnceWith(leafId);
    expect(guard.result.current.pendingTerminalCloseTab).toBeNull();
  });

  it("allows closing when the desktop confirms that the shell has no children", async () => {
    const { mod, leafId } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    ipc.reset((cmd) =>
      cmd === "pty_has_foreground_process" ? false : local(cmd, {}),
    );
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(false);
  });

  it("still calls the existing pty commands", async () => {
    const { mod, leafId, box } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    expect(calls[0].cmd).toBe("pty_open");
    // The terminal's own replay ring, so a reload needs no phone link.
    expect((calls[0].args as { replayRingBytes: number }).replayRingBytes).toBe(
      65_536,
    );
    expect(await mod.leafHasForegroundProcess(leafId)).toBe(true);
    calls.length = 0;
    await paneResizedTo(leafId, box, 90, 20);
    mod.disposeSession(leafId);
    // Every command but one: the block overlay reads the home folder once at
    // load, and that read can land at any moment.
    const sent = () =>
      calls.filter((c) => c.cmd !== "plugin:path|resolve_directory");
    await waitFor(() =>
      expect(sent().map((c) => c.cmd)).toEqual(["pty_resize", "pty_close"]),
    );
    expect(sent()[0].args).toEqual({ id: 41, cols: 90, rows: 20 });
  });

  /**
   * One PTY, one size (DL-361). The desktop's own resize is REFUSED while a
   * phone has the terminal, so a window that keeps fitting to its container
   * draws every line wrapped at a column the shell is not using.
   */
  it("follows the owner's size while a phone has it, and fits again when it comes back", async () => {
    const { mod, leafId, box } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    await waitFor(() => expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0));
    const term = termOf(leafId);
    const sized = () => calls.filter((c) => c.cmd === "pty_resize").length;

    sayOwner(ownerWord(3, "iPhone", { cols: 43, rows: 28 }));
    await waitFor(() =>
      expect(pool.getSlotForLeaf(leafId)?.ownsSize).toBe(false),
    );
    await term.flush();
    const followed: [number, number] = [term.cols, term.rows];
    const before = sized();
    // The window keeps fitting to its pane, which would give 120x40.
    await paneResizedTo(leafId, box, 120, 40);
    const theirs = sized() - before;

    sayOwner(ownerWord(0, "this Mac", { cols: 43, rows: 28 }));
    await waitFor(() =>
      expect(pool.getSlotForLeaf(leafId)?.ownsSize).toBe(true),
    );
    await waitFor(() => expect(sized() - before - theirs).toBe(1));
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
    await waitFor(() => expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0));
    const own = [statsOf(mod, leafId)?.cols, statsOf(mod, leafId)?.rows];
    sayOwner(ownerWord(3, "iPhone", { cols: 43, rows: 28 }));
    await waitFor(() =>
      expect(pool.getSlotForLeaf(leafId)?.ownsSize).toBe(false),
    );
    const resizes = calls.filter((c) => c.cmd === "pty_resize").length;

    hook.unmount();
    // The fit a rebind would land on if this grid declared itself its own.
    fitMeasures({ cols: 100, rows: 30 });
    renderHook(() =>
      mod.useTerminalSession({ leafId, container: container(), visible: true }),
    );
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();

    expect([
      pool.getSlotForLeaf(leafId)?.ownsSize,
      [term.cols, term.rows],
      calls.filter((c) => c.cmd === "pty_resize").length - resizes,
      // The release must not feed the phone's grid back as this leaf's own.
      [statsOf(mod, leafId)?.cols, statsOf(mod, leafId)?.rows],
    ]).toEqual([false, [43, 28], 0, own]);
  });

  it("stops watching who owns the terminal when the leaf goes", async () => {
    const before = ipc.listening(OWNER_EVENT);
    const { mod, leafId } = await mount();
    await waitFor(() => expect(ipc.listening(OWNER_EVENT)).toBe(before + 1));

    mod.disposeSession(leafId);

    await waitFor(() => expect(ipc.listening(OWNER_EVENT)).toBe(before));
  });

  it("a leaf restored after a reload takes over its live shell and starts none", async () => {
    ipc.answer = (cmd) => {
      if (cmd === "pty_reattach") {
        return { cols: 80, rows: 24, replayed: "truncated", replayBytes: 0 };
      }
      return null;
    };
    const leafId = nextLeaf;
    session.claimRestoredPty(leafId, 57);
    const { mod } = await mount();
    await waitFor(() => expect(mod.leafIdForPty(57)).toBe(leafId));
    const term = termOf(leafId);
    await term.flush();

    expect(ipc.commands()).not.toContain("pty_open");
    expect(
      (ipc.argsOf("pty_reattach")[0] as { id: number } | undefined)?.id,
    ).toBe(57);
    expect(term.events.join("")).toContain("Older output was trimmed");
  });

  type Sent = { onmessage: (m: ArrayBuffer) => void };
  const send = (channel: unknown, text: string) =>
    (channel as Sent).onmessage(bytes(text).buffer as ArrayBuffer);

  /** A reattach whose `pty_reattach` runs `during` with the page's data channel. */
  async function reattachWith(
    reply: Record<string, unknown>,
    during: (onData: unknown, leafId: number) => void,
    visible = true,
  ) {
    const leafId = nextLeaf;
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_reattach") {
        during((args as { onData: unknown }).onData, leafId);
        return reply;
      }
      return local(cmd, args);
    };
    session.claimRestoredPty(leafId, 57);
    const m = await mount(undefined, visible);
    await waitFor(() => expect(m.mod.leafIdForPty(57)).toBe(leafId));
    return m;
  }

  it("replayed output types nothing into the live shell", async () => {
    const replay = "prompt$ \x1b[c\x1b[6n";
    const { leafId } = await reattachWith(
      { cols: 80, rows: 24, replayed: "full", replayBytes: replay.length },
      (onData) => send(onData, replay),
    );
    const term = termOf(leafId);
    await term.flush();
    // Control: xterm answered the replayed DA1 and DSR while it parsed.
    const answered = terminalSent(term.term).join("");
    expect(answered).toContain("\x1b[?1;2c");
    expect(answered).toContain("\x1b[1;9R");
    term.type("ls\r");
    await waitFor(() => expect(typed()).toEqual(["ls\r"]));
  });

  it("a replay is parsed at the size it was recorded at, then the grid returns", async () => {
    const { leafId } = await reattachWith(
      { cols: 100, rows: 30, replayed: "full", replayBytes: 6 },
      (onData) => send(onData, "REPLAY"),
    );
    const term = termOf(leafId);
    await term.flush();
    expect(
      term.events.filter(
        (e) => e.startsWith("resize:") || e === "write:REPLAY",
      ),
    ).toEqual(["resize:100x30", "write:REPLAY", "resize:80x24"]);
  });

  // zsh wraps a long line at the margin by writing a space, then `\r\x1b[K`.
  // Read wider than it was drawn, the space does not wrap and the erase wipes
  // the line's first row: the command a phone typed vanished on the desktop.
  it("each part of a replay is parsed at the size it was drawn at", async () => {
    const narrow = `P> ${"abcdefghijklmnopqrstuvwxyz0"} \r\x1b[Krest-of-line\r\ntick-1\r\n`;
    const wide = "P> echo wide\r\nwide\r\n";
    const replay = narrow + wide;
    const { leafId } = await reattachWith(
      {
        cols: 100,
        rows: 30,
        replayed: "full",
        replayBytes: replay.length,
        sizes: [
          { at: 0, cols: 30, rows: 24 },
          { at: narrow.length, cols: 100, rows: 30 },
        ],
      },
      (onData) => send(onData, replay),
    );
    const term = termOf(leafId);
    await term.flush();
    // Two rows, as the narrow terminal showed them: the erase at the start of
    // the second row ends the wrap, so xterm does not join them on widening.
    expect(bufferText(term.term).split("\n")).toEqual([
      "P> abcdefghijklmnopqrstuvwxyz0",
      "rest-of-line",
      "tick-1",
      "P> echo wide",
      "wide",
    ]);
    expect([term.cols, term.rows]).toEqual([80, 24]);
  });

  // A relaunch restores tabs out of sight too: their replay waits in the ring.
  it("a replay parked while its tab is out of sight keeps the sizes it was drawn at", async () => {
    const narrow = `P> ${"abcdefghijklmnopqrstuvwxyz0"} \r\x1b[Krest-of-line\r\n`;
    const replay = `${narrow}wide\r\n`;
    const { leafId, hook } = await reattachWith(
      {
        cols: 100,
        rows: 30,
        replayed: "full",
        replayBytes: replay.length,
        sizes: [
          { at: 0, cols: 30, rows: 24 },
          { at: narrow.length, cols: 100, rows: 30 },
        ],
      },
      (onData) => send(onData, replay),
      false,
    );
    expect(pool.getLiveSlotForLeaf(leafId)).toBeNull();
    hook.rerender({ shown: true });
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    expect(bufferText(term.term).split("\n")).toEqual([
      "P> abcdefghijklmnopqrstuvwxyz0",
      "rest-of-line",
      "wide",
    ]);
    expect([term.cols, term.rows]).toEqual([80, 24]);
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
    await waitFor(async () => {
      await term.flush();
      expect(term.events.join("|")).toContain("LIVE");
    });
    const shown = term.events.join("|");
    expect(shown.indexOf("REPLAY")).toBeLessThan(shown.indexOf("trimmed"));
    expect(shown.indexOf("trimmed")).toBeLessThan(shown.indexOf("LIVE"));
  });

  it("a replay parked while the leaf had no grid stays muted until it parses", async () => {
    const replay = "parked-prompt$ \x1b[6n";
    // A tab out of sight: the replay waits in the ring.
    const { leafId, hook } = await reattachWith(
      { cols: 80, rows: 24, replayed: "full", replayBytes: replay.length },
      (onData) => send(onData, replay),
      false,
    );
    expect(pool.getLiveSlotForLeaf(leafId)).toBeNull();
    hook.rerender({ shown: true });
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    // Control: xterm answered the replayed DSR as the parked replay parsed.
    expect(terminalSent(term.term).join("")).toContain("\x1b[1;16R");
    expect(term.events.join("")).toContain("parked-prompt$");
    term.type("ls\r");
    await waitFor(() => expect(typed()).toEqual(["ls\r"]));
  });

  it("a respawn after a parked replay types into the new shell", async () => {
    const { mod, leafId, hook } = await reattachWith(
      { cols: 80, rows: 24, replayed: "full", replayBytes: 5 },
      (onData) => send(onData, "old$ "),
      false,
    );
    expect(pool.getLiveSlotForLeaf(leafId)).toBeNull();

    await mod.respawnSession(leafId);
    await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
    hook.rerender({ shown: true });
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    termOf(leafId).type("ls\r");
    await waitFor(() => expect(typed()).toEqual(["ls\r"]));
  });

  it.each([
    ["plain", false],
    ["blocks", true],
  ])("a replay neither copies to the clipboard nor moves the directory (%s)", async (_mode, blocks) => {
    // A program's copy goes the terminal's Copy way: on the desktop, the
    // native clipboard plugin.
    const copied: string[] = [];
    const dirs: string[] = [];
    const clip = (t: string) => `\x1b]52;c;${btoa(t)}\x07`;
    const cwd = (d: string) => `\x1b]7;file://host${d}\x07`;
    const replay = `${clip("old-copy")}${cwd("/old/dir")}old$ `;
    const leafId = nextLeaf++;
    let onData: unknown = null;
    ipc.answer = (cmd, args) => {
      if (cmd === "plugin:clipboard-manager|write_text") {
        copied.push(String((args as { text?: unknown }).text));
        return null;
      }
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
    };
    session.claimRestoredPty(leafId, 57);
    const mod = session;
    renderHook(() =>
      mod.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
        blocks,
        onCwd: (d: string) => dirs.push(d),
      }),
    );
    await waitFor(() => expect(mod.leafIdForPty(57)).toBe(leafId));
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await term.flush();
    await microtasks();
    expect([copied, dirs]).toEqual([[], []]);
    // A file dropped on it goes to the folder the shell reports now, never one
    // a replay re-parsed.
    expect(mod.leafCwd(leafId)).toBeNull();

    // Live output after the replay still reaches both.
    send(onData, `${clip("new-copy")}${cwd("/new/dir")}new$ `);
    await term.flush();
    await microtasks();
    // The plugin is loaded on its first write.
    await waitFor(() =>
      expect([copied, dirs]).toEqual([["new-copy"], ["/new/dir"]]),
    );
    expect(mod.leafCwd(leafId)).toBe("/new/dir");
  });

  it("a restored shell that is gone falls back to a new one", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_reattach")
        throw new Error("pty_reattach: no session 57");
      // The computer's list says the shell is not there.
      if (cmd === "pty_shells_read")
        return { live: [], closed: [], ended: "restart" };
      return local(cmd, args);
    };
    try {
      const leafId = nextLeaf;
      session.claimRestoredPty(leafId, 57);
      const { mod } = await mount();
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      expect(ipc.commands().slice(0, 3)).toEqual([
        "pty_reattach",
        "pty_shells_read",
        "pty_open",
      ]);
      expect(warn).toHaveBeenCalledWith(
        "[hylla] reattach failed, its shell is gone:",
        expect.any(Error),
      );
    } finally {
      warn.mockRestore();
    }
  });

  // A reattach can fail while the shell runs on: a second shell then would
  // stand beside the first, and its restart command could start a second
  // agent. The pane keeps the shell it named, says so, and Try again takes it.
  it("a restored shell still running when its reattach fails starts none, and Try again takes it back", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    let attaches = 0;
    const back = {
      cols: 80,
      rows: 24,
      replayed: "full",
      replayBytes: 0,
      exited: null,
      lost: null,
      sizes: [],
    };
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_reattach") {
        attaches += 1;
        // A command's error crosses IPC as its string.
        if (attaches === 1) throw "pty_reattach: pty 57 size unreadable";
        return back;
      }
      if (cmd === "pty_shells_read")
        return { live: [57], closed: [], ended: "restart" };
      return local(cmd, args);
    };
    try {
      const leafId = nextLeaf;
      session.claimRestoredPty(leafId, 57);
      session.claimRestoreLaunch(leafId, "claude --continue");
      await mount();
      await waitFor(() =>
        expect(session.endedNotice(leafId)).toEqual({
          kind: "unread",
          error: "pty_reattach: pty 57 size unreadable",
          running: true,
        }),
      );
      await microtasks();
      expect(ipc.commands()).not.toContain("pty_open");
      expect(typed()).toEqual([]);

      // What Try again's read settles a pane whose shell runs to.
      session.fillKeptLeaf(leafId, 57);
      await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(57));
      expect(session.endedNotice(leafId)).toBe(null);
      termOf(leafId).type("ls\r");
      await waitFor(() => expect(typed()).toEqual(["ls\r"]));
      expect({
        attaches,
        opened: ipc.commands().includes("pty_open"),
        closed: ipc.commands().includes("pty_close"),
      }).toEqual({ attaches: 2, opened: false, closed: false });
      expect(warn).toHaveBeenCalledWith(
        "[hylla] reattach failed, the shell it names kept:",
        "pty_reattach: pty 57 size unreadable",
      );
    } finally {
      warn.mockRestore();
    }
  });

  // A shell a person closed never comes back (DL-660 item 2): its pane goes,
  // with no new shell and no restart command run in one.
  it("a restored shell a person closed, whose reattach fails, closes its pane and starts none", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_reattach")
        throw new Error("pty_reattach: no session 57");
      if (cmd === "pty_shells_read")
        return { live: [], closed: [57], ended: "restart" };
      return local(cmd, args);
    };
    // What the desktop's App closes such a pane through (DL-660 item 2).
    const { useCloseUnlistedTerminals } = await import(
      "@/app/hooks/useTerminalNames"
    );
    const gone: number[] = [];
    const app = renderHook(() =>
      useCloseUnlistedTerminals(true, { current: [] }, (leaf) =>
        gone.push(leaf),
      ),
    );
    const off = () => app.unmount();
    try {
      const leafId = nextLeaf;
      session.claimRestoredPty(leafId, 57);
      session.claimRestoreLaunch(leafId, "claude --continue");
      await mount();
      await waitFor(() => expect(gone).toEqual([leafId]));
      await microtasks();
      expect(ipc.commands()).not.toContain("pty_open");
      expect(typed()).toEqual([]);
      expect(statsOf(session, leafId)?.shellExited).toBe(true);
      expect(warn).toHaveBeenCalledWith(
        "[hylla] reattach failed, its shell was closed:",
        expect.any(Error),
      );
      // A new shell asked for in the pane before it goes never runs the
      // closed shell's restart command.
      await session.respawnSession(leafId);
      await microtasks();
      expect(typed()).not.toContain("claude --continue\r");
    } finally {
      off();
      warn.mockRestore();
    }
  });

  // A spawn can fail for a moment (the service busy); one more try, never two
  // shells, and a pane closed in between asks for none.
  it("a shell that fails to open once is tried again once", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    let opens = 0;
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_open" && ++opens === 1) throw "pty_open: busy";
      return local(cmd, args);
    };
    try {
      const { mod, leafId } = await mount();
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      expect(opens).toBe(2);
      expect(error).toHaveBeenCalledWith(
        "[hylla] openPty failed, retrying once:",
        "pty_open: busy",
      );
    } finally {
      error.mockRestore();
    }
  });

  it("a pane closed while its shell's open waits to be tried again asks for none", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    let opens = 0;
    let failed: () => void = () => {};
    const first = new Promise<void>((r) => {
      failed = r;
    });
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_open" && ++opens === 1) {
        failed();
        throw "pty_open: busy";
      }
      return local(cmd, args);
    };
    try {
      const leafId = nextLeaf;
      const hook = mount();
      await first;
      session.disposeSession(leafId);
      await new Promise((r) => setTimeout(r, 400));
      expect(opens).toBe(1);
      await hook.catch(() => {});
    } finally {
      error.mockRestore();
    }
  });

  // A list that cannot say whether the shell runs is no licence for a second
  // one: the pane keeps the shell it named, in the desktop's words.
  it("a restored shell whose reattach fails and whose list cannot be read starts none", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_reattach") throw "pty_reattach: no answer\x07\x1b[2J";
      if (cmd === "pty_shells_read")
        throw "pty_shells_read: the service did not answer";
      return local(cmd, args);
    };
    try {
      const leafId = nextLeaf;
      session.claimRestoredPty(leafId, 57);
      await mount();
      await waitFor(() =>
        expect(session.endedNotice(leafId)).toEqual({
          kind: "unread",
          error: "pty_reattach: no answer  [2J",
        }),
      );
      await microtasks();
      expect(ipc.commands()).not.toContain("pty_open");
    } finally {
      warn.mockRestore();
    }
  });

  it("a restored shell that ended while no window held it keeps its screen, says so, and starts none", async () => {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    ipc.answer = (cmd, args) => {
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
      return local(cmd, args);
    };
    session.claimRestoredPty(leafId, 57);
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
        onExit: (code: number) => exits.push(code),
      }),
    );
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await waitFor(async () => {
      await term.flush();
      expect(term.events.join("")).toContain("has ended");
    });
    const shown = term.events.join("|");
    expect(shown.indexOf("LASTOUT")).toBeLessThan(shown.indexOf("has ended"));
    expect(shown).toContain("exit code 9");
    // Closing the pane is what an exit does; this shell's screen must stay.
    expect(exits).toEqual([]);
    expect(ipc.commands()).not.toContain("pty_open");
    // Kept until the user is done with it: a quit now must find it again.
    expect(ipc.commands()).not.toContain("pty_close");
    expect(session.ptyIdForLeaf(leafId)).toBe(57);

    // Enter asks for a new shell, as after any shell that could not start,
    // and only then lets the ended one go.
    term.type("\r");
    await waitFor(() => expect(session.leafIdForPty(41)).toBe(leafId));
    expect(
      ipc.argsOf("pty_close").map((a) => (a as { id: number }).id),
    ).toEqual([57]);
  });

  it("a restored shell whose terminal service stopped says so in plain words and is kept", async () => {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    ipc.answer = (cmd, args) => {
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
    };
    session.claimRestoredPty(leafId, 58);
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
        onExit: (code: number) => exits.push(code),
      }),
    );
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    await waitFor(async () => {
      await term.flush();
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
    expect(ipc.commands()).not.toContain("pty_close");
  });

  it("a shown shell lost to a stopped service keeps its pane, says so, and Enter starts a new one", async () => {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    let opened = 0;
    ipc.answer = (cmd) => {
      if (cmd === "pty_open") {
        opened += 1;
        return opened === 1 ? 61 : 62;
      }
      return null;
    };
    renderHook(() =>
      session.useTerminalSession({
        leafId,
        container: container(),
        visible: true,
        onExit: (code: number) => exits.push(code),
      }),
    );
    await waitFor(() => expect(session.leafIdForPty(61)).toBe(leafId));
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    // The desktop's word, as `session.rs` emits it.
    ipc.emit(session.PTY_LOST_EVENT, {
      id: 61,
      message: "The terminal service stopped, so this shell has ended.\x1b[2J",
    });
    await term.flush();
    const shown = term.events.join("");
    expect(shown).toContain("The terminal service stopped");
    expect(shown).not.toContain("\x1b[2J");
    expect(exits).toEqual([]);
    expect(session.ptyIdForLeaf(leafId)).toBe(61);

    term.type("\r");
    await waitFor(() => expect(session.leafIdForPty(62)).toBe(leafId));
    expect(
      ipc.argsOf("pty_close").map((a) => (a as { id: number }).id),
    ).toEqual([61]);
  });

  /** Mounts a desktop leaf whose `pty_open` hands back its exit channel. */
  async function mountWithExit(visible: boolean) {
    const leafId = nextLeaf++;
    const exits: number[] = [];
    let exitChannel: unknown = null;
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_open") {
        exitChannel = (args as { onExit: unknown }).onExit;
        return 41;
      }
      return null;
    };
    const hook = renderHook(
      ({ shown }: { shown: boolean }) =>
        session.useTerminalSession({
          leafId,
          container: container(),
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

  // DL-685 item 2: a shell the person ends with `exit` counts as closed, in a
  // tab out of sight as in the one being looked at: it never stays, ended.
  it("a shell that ends in a tab out of sight closes its pane and its session", async () => {
    const { leafId, exits, exit } = await mountWithExit(false);
    exit(3);
    await waitFor(() => expect(exits).toEqual([3]));
    await waitFor(() =>
      expect(
        ipc.argsOf("pty_close").map((a) => (a as { id: number }).id),
      ).toEqual([41]),
    );
    expect(session.ptyIdForLeaf(leafId)).toBeNull();
  });

  it("a shell that ends in the tab being looked at closes its pane and its session", async () => {
    const { leafId, exits, exit } = await mountWithExit(true);
    await waitFor(() => expect(shownLeaf(leafId)).toBe(true));
    const term = termOf(leafId);
    exit(0);
    await waitFor(() => expect(exits).toEqual([0]));
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: "pty_close", args: { id: 41 } }),
    );
    await term.flush();
    expect(term.events.join("")).not.toContain("has ended");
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
    ipc.answer = (cmd) => {
      if (cmd === "pty_open") throw new Error("no such shell");
      return null;
    };
    try {
      const { leafId } = await mount();
      const term = termOf(leafId);
      await waitFor(async () => {
        await term.flush();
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
      ipc.answer = local;
      await mod.respawnSession(leafId);
      await waitFor(() => expect(mod.leafIdForPty(41)).toBe(leafId));
      await microtasks();
      expect(typed()).toEqual([]);
    });

    it("runs in the new shell when the reloaded one is gone", async () => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      ipc.answer = (cmd, args) => {
        if (cmd === "pty_reattach")
          throw new Error("pty_reattach: no session 57");
        if (cmd === "pty_shells_read")
          return { live: [], closed: [], ended: "restart" };
        return local(cmd, args);
      };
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
      await waitFor(async () => {
        await term.flush();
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
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_write") throw refuse(args as Uint8Array);
      return local(cmd, args);
    };
    const m = await mount();
    await waitFor(() => expect(m.mod.leafIdForPty(41)).toBe(m.leafId));
    return m;
  }

  const shownIn = async (leafId: number) => {
    await new Promise((r) => setTimeout(r, 0));
    const term = termOf(leafId);
    await term.flush();
    return term.events.join("");
  };

  it("a terminal the desktop no longer has is said in the pane and handed to whoever closes it", async () => {
    const { mod, leafId } = await mountRefusing(() => GONE);
    const gone: number[] = [];
    const off = mod.subscribePtyGone((leaf) => gone.push(leaf));
    try {
      termOf(leafId).type("touch file\r");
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
        "pty_write: terminal 41 is not attached on this link; a phone reaches a terminal by attaching it",
    );
    hook.result.current.write("a");
    hook.result.current.write("b");
    const shown = await shownIn(leafId);
    expect(shown.split("is not attached on this link").length).toBe(2);
    expect(shown).toContain("[hylla] Typing did not reach this shell:");
  });

  /**
   * DL-686 item 1: a desktop keystroke inside a phone's opener hold is refused
   * with the words a refused click gets. They stand on the terminal, which the
   * cover over it says; never as a line in the pane, which would outlive the
   * hold in the scrollback, red, under a terminal the person since took.
   */
  it("a keystroke inside another device's opener hold is said on the cover, never in the pane", async () => {
    const HELD =
      'session_held: pty 41 was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=900';
    const { leafId } = await mountRefusing(() => HELD);
    const { onTypingRefused } = await import("./terminalOwner");
    const covered: [number, string][] = [];
    const off = onTypingRefused((pty, refusal) => {
      covered.push([pty, refusal]);
      return true;
    });
    try {
      termOf(leafId).type("l");
      await waitFor(() => expect(covered).toEqual([[41, HELD]]));
      expect(await shownIn(leafId)).not.toContain("[hylla]");
    } finally {
      off();
    }
    // With no cover up yet: the words stand on the terminal for the cover
    // that comes, and the pane stays the shell's own.
    const { heldRefusal, clearHeldRefusal } = await import("./heldRefusal");
    clearHeldRefusal(41);
    termOf(leafId).type("s");
    await waitFor(() =>
      expect(heldRefusal(41)).toBe(
        "iPhone just opened this terminal. Try again.",
      ),
    );
    const shown = await shownIn(leafId);
    expect(shown).not.toContain("[hylla]");
    expect(shown).not.toContain("session_held");
    clearHeldRefusal(41);
  });

  /**
   * DL-686 item 1: a keystroke refused before the cover is up (the owner word
   * still on its way) stands on the terminal, so the cover that comes up a
   * moment later says it. Said only in the pane, the cover would blur it out
   * and the key would read as dropped with no words.
   */
  it("a keystroke refused before the cover is up stands on the terminal for the cover", async () => {
    const HELD =
      'session_held: pty 41 was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=900';
    const { leafId } = await mountRefusing(() => HELD);
    const { heldRefusal } = await import("./heldRefusal");
    termOf(leafId).type("l");
    await waitFor(() =>
      expect(heldRefusal(41)).toBe(
        "iPhone just opened this terminal. Try again.",
      ),
    );
  });

  /**
   * An opener's hold is shorter than a person reads: a keystroke refused in
   * it stands past `retry_after_ms`, until the next act or the cover going,
   * never on the hold's clock.
   */
  it("a keystroke refused in an opener's hold stands past the hold", async () => {
    const HELD =
      'session_held: pty 41 was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=40';
    const { leafId } = await mountRefusing(() => HELD);
    const { heldRefusal, clearHeldRefusal } = await import("./heldRefusal");
    termOf(leafId).type("l");
    await waitFor(() => expect(heldRefusal(41)).not.toBeNull());
    // Five times the hold.
    await new Promise((r) => setTimeout(r, 200));
    const afterHold = heldRefusal(41);
    clearHeldRefusal(41);

    expect(afterHold).toBe("iPhone just opened this terminal. Try again.");
  });

  /**
   * A mirrored terminal whose attach has ended refuses the keystroke in plain
   * words. Read out behind a generic heading and an error's type name, they
   * are words a reader has to decode before they can act.
   */
  it("typing into an ended mirror is said in its own words, with no error name in front", async () => {
    const { NOT_SENT, TypingNotSent } = await import("./remote-bridge");
    const { leafId } = await mountRefusing(() => new TypingNotSent());
    termOf(leafId).type("ls\r");
    const shown = await shownIn(leafId);
    expect(shown).toContain(`[hylla] ${NOT_SENT}`);
    expect(shown).not.toContain("ConnectionError");
    expect(shown).not.toContain("Typing did not reach this shell");
  });

  it("a link that is away says Not sent once, not per keystroke", async () => {
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const { leafId } = await mountRefusing(
      () => new RemoteNotConnected("pty_write"),
    );
    const term = termOf(leafId);
    term.type("l");
    term.type("s");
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
    termOf(leafId).type("ls\r");
    const shown = await shownIn(leafId);
    // Control: the write was sent.
    expect(typed()).toEqual(["ls\r"]);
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
    termOf(leafId).type("ls\r");
    const shown = await shownIn(leafId);
    expect(shown.split("not sent").length).toBe(2);
  });
});

// The phone never owns a terminal (DL-645 item 1): a pane on the phone that
// would start a shell starts one on the computer instead, and its tab becomes
// that terminal's mirror. When nothing starts, the pane says why in plain
// words and what to do.
describe("useTerminalSession starting a terminal from the phone", () => {
  beforeEach(() => {
    vi.stubEnv("MODE", "mobile");
  });

  /** A phone pane whose `pty_open` answers `answer()`. */
  async function mountStarting(answer: () => unknown) {
    ipc.answer = (cmd, args) => {
      if (cmd === "pty_open") return answer();
      return local(cmd, args);
    };
    return mount();
  }

  const shownIn = async (leafId: number) => {
    const term = termOf(leafId);
    await term.flush();
    return term.events.join("");
  };

  it("does not start leaves from suspended tests after their timeout", async () => {
    let resume!: () => void;
    const paused = new Promise<void>((resolve) => {
      resume = resolve;
    });
    const expired = new AbortController();
    const oldStarts = asTestSignal(expired.signal, () =>
      Promise.allSettled([
        paused.then(() => mount()),
        paused.then(() => mount()),
      ]),
    );
    expired.abort();
    const started: number[] = [];
    const off = session.subscribeStartedOnDesktop((leaf) => started.push(leaf));
    try {
      const { leafId } = await mountStarting(() => ({ id: 41, shellPid: 941 }));
      resume();
      const ended = await oldStarts;
      await waitFor(() => expect(started).toContain(leafId));
      expect({
        old: ended.map((result) => result.status),
        started,
        opens: ipc.argsOf("pty_open").length,
      }).toEqual({
        old: ["rejected", "rejected"],
        started: [leafId],
        opens: 1,
      });
    } finally {
      resume();
      off();
    }
  });

  it("starts it on the computer, and hands its tab the terminal to mirror", async () => {
    const started: [number, unknown][] = [];
    const off = session.subscribeStartedOnDesktop((leaf, opened) =>
      started.push([leaf, opened]),
    );
    try {
      const { leafId } = await mountStarting(() => ({ id: 41, shellPid: 941 }));
      await waitFor(() =>
        expect(started).toEqual([[leafId, { id: 41, shellPid: 941 }]]),
      );
      const asked = ipc.argsOf("pty_open") as Record<string, unknown>[];
      expect({
        opens: asked.length,
        channels: asked.some((a) => "onData" in a || "onExit" in a),
        own: calls
          .map((c) => c.cmd)
          .filter((c) =>
            ["pty_write", "pty_resize", "pty_reattach"].includes(c),
          ),
      }).toEqual({ opens: 1, channels: false, own: [] });
    } finally {
      off();
    }
  });

  // Words in the grid sit under the not-live cover, blurred, and outlive the
  // link in the scrollback: the refusal is said where the link is, the leaf
  // that started nothing is handed back to be dropped, and the words go when
  // the link is back.
  it("out of reach, says so where the link is, drops the leaf, and clears once the link is back", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const { UNREACHABLE_WORDS } = await import("./startOnDesktop");
    const { linkNotices, setLinkStatus, clearLinkNotices } = await import(
      "@/lib/remote/linkStatus"
    );
    clearLinkNotices();
    setLinkStatus("connecting");
    const dropped: number[] = [];
    const off = session.subscribeNothingStarted((leaf) => dropped.push(leaf));
    try {
      const { leafId } = await mountStarting(() => {
        throw new RemoteNotConnected("pty_open");
      });
      await waitFor(() => expect(dropped).toEqual([leafId]));
      expect(linkNotices()).toEqual([UNREACHABLE_WORDS]);
      const shown = await shownIn(leafId);
      expect(shown).not.toContain("can't reach");
      expect(shown).not.toMatch(/RemoteNotConnected|pty_open|failed to start/);
      expect(ipc.argsOf("pty_open")).toHaveLength(1);
      // One way to try again, and it is the one the reader has: New.
      expect(UNREACHABLE_WORDS.match(/again/g)).toHaveLength(1);
      expect(UNREACHABLE_WORDS).not.toMatch(/Enter/);
      setLinkStatus("live");
      expect(linkNotices()).toEqual([]);
    } finally {
      off();
      clearLinkNotices();
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // The same reasons as out of reach: the grid's wrap splits words and the
  // not-live cover blurs it, and the leaf holds no terminal. Unlike out of
  // reach, these stay true once the link is back, so only the reader takes
  // them down.
  it.each([
    {
      state: "not allowed",
      words: "notAllowedWords" as const,
      refuse: async () => {
        throw '"pty_open" is not declared in Settings > Pairing > What the phone may start';
      },
    },
    {
      state: "link dropped while starting",
      words: "DROPPED_WORDS" as const,
      refuse: async () => {
        const { RemoteError } = await import("@/lib/remote/rpcClient");
        throw new RemoteError(
          "disconnected",
          "the link dropped: `pty_open` was sent",
          undefined,
          false,
        );
      },
    },
  ])("$state: says so where the link is, in one line, and drops the leaf", async ({
    words,
    refuse,
  }) => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const kept = (await import("./startOnDesktop"))[words];
    const said = typeof kept === "function" ? kept() : kept;
    const { linkNotices, setLinkStatus, clearLinkNotices } = await import(
      "@/lib/remote/linkStatus"
    );
    clearLinkNotices();
    setLinkStatus("connecting");
    const dropped: number[] = [];
    const off = session.subscribeNothingStarted((leaf) => dropped.push(leaf));
    try {
      const { leafId } = await mountStarting(refuse);
      await waitFor(() => expect(dropped).toEqual([leafId]));
      expect(linkNotices()).toEqual([said]);
      const shown = await shownIn(leafId);
      expect(shown).not.toContain("[hylla]");
      expect(shown).not.toMatch(/"pty_open"|Press Enter/);
      expect(ipc.argsOf("pty_open")).toHaveLength(1);
      setLinkStatus("live");
      expect(linkNotices()).toEqual([said]);
    } finally {
      off();
      clearLinkNotices();
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // One wording per state: a later start's reason replaces the earlier one,
  // and a reach that came back takes down only its own line.
  it("a later refusal replaces the earlier line, and the link coming back leaves it", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const { notAllowedWords } = await import("./startOnDesktop");
    const notAllowed = notAllowedWords();
    const { linkNotices, setLinkStatus, clearLinkNotices } = await import(
      "@/lib/remote/linkStatus"
    );
    clearLinkNotices();
    setLinkStatus("connecting");
    const dropped: number[] = [];
    const off = session.subscribeNothingStarted((leaf) => dropped.push(leaf));
    try {
      const first = await mountStarting(() => {
        throw new RemoteNotConnected("pty_open");
      });
      await waitFor(() => expect(dropped).toEqual([first.leafId]));
      const second = await mountStarting(() => {
        throw '"pty_open" is not declared in Settings > Pairing > What the phone may start';
      });
      await waitFor(() =>
        expect(dropped).toEqual([first.leafId, second.leafId]),
      );
      expect(linkNotices()).toEqual([notAllowed]);
      setLinkStatus("live");
      expect(linkNotices()).toEqual([notAllowed]);
    } finally {
      off();
      clearLinkNotices();
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // F9: a start failure still said in the grid takes its colour from the
  // theme's terminal palette, so a theme that changes red changes it; a fixed
  // 24-bit colour would ignore the theme and could fail its contrast.
  it("colours its refusal from the theme's palette, never a fixed colour", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { leafId } = await mountStarting(() => {
      throw new Error("the computer answered something else");
    });
    await waitFor(async () =>
      expect(await shownIn(leafId)).toContain("failed to start shell"),
    );
    const buffer = termOf(leafId).term.buffer.active;
    let colour: { palette: boolean; rgb: boolean; index: number } | null = null;
    for (let y = 0; y < buffer.length && colour === null; y++) {
      const line = buffer.getLine(y);
      const at = line?.translateToString().indexOf("[hylla]") ?? -1;
      const cell = at >= 0 ? line?.getCell(at) : undefined;
      if (cell)
        colour = {
          palette: cell.isFgPalette(),
          rgb: cell.isFgRGB(),
          index: cell.getFgColor(),
        };
    }
    expect(colour).toEqual({ palette: true, rgb: false, index: 1 });
    vi.restoreAllMocks();
  });
});
