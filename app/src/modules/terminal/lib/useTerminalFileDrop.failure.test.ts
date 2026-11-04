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

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// The app's answer to `file_drop_kept` across IPC: null where it kept nothing,
// as on a drop of files that stay.
const app = { kept: null as { paths: string[]; problems: string[] } | null };
const keeps = (cmd: string) => {
  if (cmd !== "file_drop_kept") throw new Error(`unexpected ${cmd}`);
  return app.kept;
};
// Before the imports below: the session module subscribes as it loads.
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
const answer = shells.answering(keeps);
ipc.reset(answer);

installTerminalHost();
const session = await import("./useTerminalSession");
const { clipboardFailure, dismissClipboardFailure, reportDropFailure } =
  await import("./terminalClipboard");
const { REMOTE_DROP, useTerminalFileDrop } = await import(
  "./useTerminalFileDrop"
);

beforeEach(() => {
  dismissClipboardFailure();
  app.kept = null;
  shells.openRefusal = null;
  shells.reattachReply = null;
  ipc.reset(answer);
  ipc.refuseListen = () => null;
});
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  document.body.innerHTML = "";
});

let nextLeaf = 100;

/**
 * A pane filling the window, so every drop point lands on it; `remote` marks
 * it as `PaneTreeView` marks a shell on another computer.
 */
function paneOnScreen(leafId: number, remote = false): HTMLDivElement {
  const pane = document.createElement("div");
  pane.dataset.paneLeaf = String(leafId);
  if (remote) pane.dataset.paneRemote = "";
  document.body.appendChild(pane);
  document.elementFromPoint = () => pane;
  return pane;
}

/** A terminal tab in a pane on screen; `opts` as `mountSession` takes them. */
async function terminalOnScreen(
  opts: Parameters<typeof mountSession>[1] = {},
  leafId = nextLeaf++,
) {
  const pane = paneOnScreen(leafId, opts.remote !== undefined);
  return mountSession(leafId, { ...opts, container: pane });
}

async function listening() {
  renderHook(() => useTerminalFileDrop());
  await new Promise((r) => setTimeout(r, 0));
}

/** The desktop's drag-drop event for a drop of `paths`, as wry reports it. */
function dropNow(paths: string[]) {
  ipc.emit("tauri://drag-drop", { paths, position: { x: 10, y: 10 } });
}

async function drop(paths: string[]) {
  dropNow(paths);
  await new Promise((r) => setTimeout(r, 0));
}

/** What a drop said, once it has said anything. */
const refusal = () => clipboardFailure()?.reason;

describe("a file dropped on a terminal", () => {
  it("types the escaped path into the terminal under it", async () => {
    const tab = await terminalOnScreen();
    await listening();
    await drop(["/tmp/it's mine.png"]);
    expect(shells.typed(tab.pty)).toEqual(["/tmp/it\\'s\\ mine.png "]);
    expect(clipboardFailure()).toBeNull();
  });

  it("clears an earlier drop alert once a drop lands", async () => {
    const tab = await terminalOnScreen();
    await listening();
    reportDropFailure("an earlier drop failed");
    await drop(["/tmp/a.png"]);
    expect(shells.typed(tab.pty)).toEqual(["/tmp/a.png "]);
    expect(clipboardFailure()).toBeNull();
  });

  // A reload hands the tab its live shell back with a replay of its screen.
  // The replay repeats the shell's queries and xterm answers them as typed,
  // so the session drops typing until it is parsed: a paste reaches nobody.
  it("shows why when the terminal is redrawing a replay", async () => {
    const leafId = nextLeaf++;
    const replay = "prompt$ ";
    shells.reattachReply = {
      cols: 80,
      rows: 24,
      replayed: "full",
      replayBytes: replay.length,
      exited: null,
      lost: null,
    };
    session.claimRestoredPty(leafId, 57);
    const tab = await terminalOnScreen({}, leafId);
    expect(tab.pty).toBe(57);
    await listening();
    shells.output(57, replay);
    dropNow(["/tmp/a.png"]);
    await vi.waitFor(() =>
      expect(refusal()).toBe(
        "The terminal is not taking input right now: it is redrawing its screen; try again in a moment.",
      ),
    );
    expect(shells.typed(57)).toEqual([]);
    // Control: once the replay is drawn, the same drop lands.
    await parsed(tab.term);
    await drop(["/tmp/a.png"]);
    expect(shells.typed(57)).toEqual(["/tmp/a.png "]);
    expect(clipboardFailure()).toBeNull();
  });

  // The shell exited while its tab was on screen. xterm also discards a paste
  // once stdin is disabled, which an ended shell's grid is.
  it("shows why when the terminal's shell has ended", async () => {
    const tab = await terminalOnScreen();
    const pty = tab.pty;
    await listening();
    shells.exit(pty, 0);
    await drop(["/tmp/a.png"]);
    expect(refusal()).toBe(
      "The terminal is not taking input right now: its shell has ended.",
    );
    expect(tab.term.options.disableStdin).toBe(true);
    expect(shells.typed(pty)).toEqual([]);
  });

  it("shows why when the terminal's shell did not start", async () => {
    shells.openRefusal = "no such directory: /gone";
    const leafId = nextLeaf++;
    await terminalOnScreen({ shell: false }, leafId);
    // It tries once more before it says so.
    await vi.waitFor(
      () =>
        expect(
          session.terminalDebugStats().sessions.find((s) => s.leafId === leafId)
            ?.shellExited,
        ).toBe(true),
      { timeout: 2000 },
    );
    await listening();
    await drop(["/tmp/a.png"]);
    expect(refusal()).toBe(
      "The terminal is not taking input right now: its shell is not running; press Enter in it for a new shell.",
    );
    expect(ipc.commands().filter((c) => c === "pty_write")).toEqual([]);
  });

  // Under a cover the grid takes no typing, so the words point at the
  // cover's own button, and say what the cover says.
  it.each([
    [
      { kind: "unread", error: "size unreadable", running: true },
      "Hylla could not connect to its shell, which is still running; use Try again on it",
    ],
    [
      { kind: "unread", error: "refused" },
      "Hylla could not read whether its shell runs; use Try again on it",
    ],
    [
      { kind: "ended", why: "stopped" },
      "its shell is not running; use Start a new shell on it",
    ],
  ] as const)("says the cover's way on when the terminal is covered (%o)", async (notice, words) => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, notice);
    await terminalOnScreen({ shell: false }, leafId);
    await listening();
    await drop(["/tmp/a.png"]);
    expect(refusal()).toBe(
      `The terminal is not taking input right now: ${words}.`,
    );
    expect(ipc.commands().filter((c) => c === "pty_write")).toEqual([]);
  });

  // A blocks-mode terminal at its prompt takes typing in its own input bar.
  it("shows why when a blocks terminal is at its prompt", async () => {
    const tab = await terminalOnScreen({ blocks: true });
    await listening();
    await drop(["/tmp/a.png"]);
    expect(refusal()).toBe(
      "The terminal is not taking input right now: at a prompt it takes typing in the input bar below.",
    );
    expect(shells.typed(tab.pty)).toEqual([]);
  });

  // macOS removes a screenshot thumbnail's staged file once the drag ends, so
  // its path would reach Claude Code unreadable: the app's kept copy is typed.
  it("types the app's kept copy of a screenshot thumbnail, not the staged file", async () => {
    const tab = await terminalOnScreen();
    await listening();
    app.kept = {
      paths: ["/data/drops/1-ab/Screenshot 2026-10-05 at 19.21.34.png"],
      problems: [],
    };
    await drop([
      "/var/folders/79/x/T/TemporaryItems/NSIRD_screencaptureui_1obfAZ/Screenshot 2026-10-05 at 19.21.34.png",
    ]);
    // The shell's folder decides which project the copy goes in; this pane's
    // shell has reported none, so the app keeps the copy in its own folder.
    // The real app's tier (`real_app_terminal_drop`) drops on a shell that
    // has, and reads the copy from that project's `.hylla/drops/`.
    expect(ipc.argsOf("file_drop_kept")).toEqual([{ cwd: null }]);
    expect(shells.typed(tab.pty)).toEqual([
      "/data/drops/1-ab/Screenshot\\ 2026-10-05\\ at\\ 19.21.34.png ",
    ]);
    expect(clipboardFailure()).toBeNull();
  });

  it("types what was kept and still says what was not", async () => {
    const tab = await terminalOnScreen();
    await listening();
    app.kept = {
      paths: ["/p/a.png"],
      problems: [
        "The dropped file was deleted before Hylla could save it: b.png.",
      ],
    };
    await drop(["/p/a.png", "/var/folders/x/b.png"]);
    expect(shells.typed(tab.pty)).toEqual(["/p/a.png "]);
    expect(refusal()).toMatch(/b\.png/);
  });

  it("says why when nothing in the drop could be kept, and types nothing", async () => {
    const tab = await terminalOnScreen();
    await listening();
    app.kept = {
      paths: [],
      problems: ["The app the file was dragged from could not send it: no."],
    };
    await drop([]);
    expect(shells.typed(tab.pty)).toEqual([]);
    expect(refusal()).toMatch(/could not send it/);
  });

  it("shows why when the drop carried no file path", async () => {
    const tab = await terminalOnScreen();
    await listening();
    await drop([]);
    expect(shells.typed(tab.pty)).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(refusal()).toMatch(/no file path/);
  });

  it("shows why when the pane under the drop has no running terminal", async () => {
    paneOnScreen(nextLeaf++);
    await listening();
    await drop(["/tmp/a.png"]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(refusal()).toBe(
      "The terminal is not taking input right now: it is not open.",
    );
  });

  it("shows why when Hylla cannot listen for drops", async () => {
    ipc.refuseListen = (event) =>
      event.startsWith("tauri://drag") ? "drag-drop permission denied" : null;
    await listening();
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(refusal()).toMatch(/drag-drop permission denied/);
  });

  it("leaves a drop outside every terminal to whatever is there", async () => {
    document.elementFromPoint = () => document.body;
    await listening();
    // Control: the drop reached the hook.
    expect(ipc.listening("tauri://drag-drop")).toBe(1);
    await drop(["/tmp/a.png"]);
    expect(clipboardFailure()).toBeNull();
  });

  // A phone's terminal, or any shell on another computer: a path on this
  // device names nothing there, so typing one would hand its agent nothing.
  it("types nothing on a terminal whose shell is on another computer, and says so", async () => {
    const desktop = new DesktopMirror(ipc, answer);
    const connection = await desktop.connection();
    await terminalOnScreen({ remote: { connection, sessionId: 3 } });
    await vi.waitFor(() => expect(connection.streaming).toBe(true));
    await listening();
    app.kept = { paths: ["/data/drops/1-ab/s.png"], problems: [] };
    await drop(["/var/folders/x/T/TemporaryItems/s.png"]);
    expect(desktop.typed()).toEqual([]);
    expect(ipc.argsOf("file_drop_kept")).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(refusal()).toBe(REMOTE_DROP);
  });
});
