// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, renderHook } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    buffer = { active: { type: "normal", length: 0 } };
    pasted: string[] = [];
    dataListener: ((d: string) => void) | null = null;
    _core = {
      _charSizeService: {
        _measureStrategy: { measure: () => ({ width: 7, height: 16 }) },
        measure() {},
      },
    };
    constructor(options: Record<string, unknown>) {
      this.options = { ...options };
    }
    open() {}
    loadAddon() {}
    attachCustomKeyEventHandler() {}
    onData(cb: (d: string) => void) {
      this.dataListener = cb;
      return { dispose() {} };
    }
    clear() {}
    reset() {}
    resize() {}
    write() {}
    focus() {}
    refresh() {}
    // As xterm does: with stdin disabled a paste is discarded, otherwise it
    // fires onData before returning.
    paste(text: string) {
      if (this.options.disableStdin) return;
      this.pasted.push(text);
      this.dataListener?.(text);
    }
    hasSelection() {
      return false;
    }
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {}
  },
}));
vi.mock("@xterm/addon-search", () => ({ SearchAddon: class {} }));
vi.mock("@xterm/addon-serialize", () => ({ SerializeAddon: class {} }));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-webgl", () => ({ WebglAddon: class {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: async () => {} }));

type DropPayload = {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
};

// Tauri's drag-drop listener, across IPC: the boundary this test stands in for.
const drag = vi.hoisted(() => ({
  handler: null as ((e: { payload: DropPayload }) => void) | null,
  listenError: null as unknown,
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: DropPayload }) => void) {
      if (drag.listenError !== null) return Promise.reject(drag.listenError);
      drag.handler = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
// The app's answer to `file_drop_kept` across IPC: null where it kept nothing,
// as on a drop of files that stay.
const app = {
  kept: null as { paths: string[]; problems: string[] } | null,
  asked: [] as unknown[],
};
function answerIpc() {
  mockIPC((cmd, args) => {
    // The terminal session's event subscriptions are module wiring.
    if (cmd.startsWith("plugin:event|")) return null;
    if (cmd !== "file_drop_kept") throw new Error(`unexpected ${cmd}`);
    app.asked.push(args);
    return app.kept;
  });
}
// Before the imports below: the session module subscribes as it loads.
answerIpc();

const { acquireSlot, configureRendererPool } = await import("./rendererPool");
const { clipboardFailure, dismissClipboardFailure, reportDropFailure } =
  await import("./terminalClipboard");

// The session's side of the bridge: what reached the shell, and why typing
// would not right now (null when it would).
const shell = { written: [] as string[], refusal: null as string | null };
const { REMOTE_DROP, useTerminalFileDrop } = await import(
  "./useTerminalFileDrop"
);

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
    unobserve() {}
  };
  configureRendererPool({
    resolveLeaf: () => ({
      writeToPty(d: string) {
        if (shell.refusal === null) shell.written.push(d);
      },
      inputRefusal: () => shell.refusal,
      resizePty() {},
      kickPty() {},
    }),
    evictLeaf() {},
    isLeafFocused: () => false,
    isLeafBlocks: () => false,
    isLeafVisible: () => true,
    isLeafBusy: () => false,
    storeSnapshot() {},
  });
});

beforeEach(() => {
  dismissClipboardFailure();
  drag.handler = null;
  drag.listenError = null;
  shell.written = [];
  shell.refusal = null;
  app.kept = null;
  app.asked = [];
  answerIpc();
});
afterEach(() => {
  cleanup();
  clearMocks();
  document.body.innerHTML = "";
});

let nextLeaf = 100;
function bind(leafId: number, shellExited = false) {
  const slot = acquireSlot({
    leafId,
    container: document.createElement("div"),
    snapshot: null,
    altScreen: false,
    drainRing: () => {},
    shellExited,
    searchQuery: null,
    cols: 80,
    rows: 24,
    ownsSize: true,
    registerOsc: () => [],
    onSearchReady: () => {},
  });
  // The pool holds five slots and hands an earlier test's terminal back.
  const term = slot.term as unknown as { pasted: string[] };
  term.pasted = [];
  return term;
}

/** A pane for `leafId` filling the window, so every drop point lands on it;
 * `remote` marks it as `PaneTreeView` marks a shell on another computer. */
function paneOnScreen(leafId: number, remote = false) {
  const mark = remote ? " data-pane-remote" : "";
  document.body.innerHTML = `<div data-pane-leaf="${leafId}"${mark} id="pane"></div>`;
  const pane = document.getElementById("pane") as HTMLElement;
  document.elementFromPoint = () => pane;
}

async function listening() {
  renderHook(() => useTerminalFileDrop());
  await new Promise((r) => setTimeout(r, 0));
}

async function drop(paths: string[]) {
  drag.handler?.({
    payload: { type: "drop", paths, position: { x: 10, y: 10 } },
  });
  await new Promise((r) => setTimeout(r, 0));
}

describe("a file dropped on a terminal", () => {
  it("types the escaped path into the terminal under it", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    await drop(["/tmp/it's mine.png"]);
    expect(term.pasted).toEqual(["/tmp/it\\'s\\ mine.png "]);
    expect(shell.written).toEqual(["/tmp/it\\'s\\ mine.png "]);
    expect(clipboardFailure()).toBeNull();
  });

  it("clears an earlier drop alert once a drop lands", async () => {
    const leaf = nextLeaf++;
    bind(leaf);
    paneOnScreen(leaf);
    await listening();
    reportDropFailure("an earlier drop failed");
    await drop(["/tmp/a.png"]);
    expect(shell.written).toEqual(["/tmp/a.png "]);
    expect(clipboardFailure()).toBeNull();
  });

  // The shell is mid-replay (a phone mirror or a reattach): its bridge drops
  // whatever is typed, so the paste reaches nobody.
  it("shows why when the terminal drops typing right now", async () => {
    const leaf = nextLeaf++;
    bind(leaf);
    paneOnScreen(leaf);
    await listening();
    shell.refusal = "it is redrawing its screen; try again in a moment";
    await drop(["/tmp/a.png"]);
    expect(shell.written).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toBe(
      "The terminal is not taking input right now: it is redrawing its screen; try again in a moment.",
    );
  });

  // xterm discards a paste while stdin is disabled: an ended shell, or a
  // blocks-mode prompt that takes typing in its own input bar.
  it("shows why when the terminal has stdin disabled", async () => {
    const leaf = nextLeaf++;
    bind(leaf, true);
    paneOnScreen(leaf);
    await listening();
    await drop(["/tmp/a.png"]);
    expect(shell.written).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toMatch(
      /^The terminal is not taking input right now: /,
    );
  });

  // macOS removes a screenshot thumbnail's staged file once the drag ends, so
  // its path would reach Claude Code unreadable: the app's kept copy is typed.
  it("types the app's kept copy of a screenshot thumbnail, not the staged file", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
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
    expect(app.asked).toEqual([{ cwd: null }]);
    expect(term.pasted).toEqual([
      "/data/drops/1-ab/Screenshot\\ 2026-10-05\\ at\\ 19.21.34.png ",
    ]);
    expect(clipboardFailure()).toBeNull();
  });

  it("types what was kept and still says what was not", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    app.kept = {
      paths: ["/p/a.png"],
      problems: [
        "The dropped file was deleted before Hylla could save it: b.png.",
      ],
    };
    await drop(["/p/a.png", "/var/folders/x/b.png"]);
    expect(term.pasted).toEqual(["/p/a.png "]);
    expect(clipboardFailure()?.reason).toMatch(/b\.png/);
  });

  it("says why when nothing in the drop could be kept, and types nothing", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    app.kept = {
      paths: [],
      problems: ["The app the file was dragged from could not send it: no."],
    };
    await drop([]);
    expect(term.pasted).toEqual([]);
    expect(clipboardFailure()?.reason).toMatch(/could not send it/);
  });

  it("shows why when the drop carried no file path", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    await drop([]);
    expect(term.pasted).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toMatch(/no file path/);
  });

  it("shows why when the pane under the drop has no running terminal", async () => {
    paneOnScreen(nextLeaf++);
    await listening();
    await drop(["/tmp/a.png"]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toMatch(/not open/);
  });

  it("shows why when Hylla cannot listen for drops", async () => {
    drag.listenError = "drag-drop permission denied";
    await listening();
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toMatch(/drag-drop permission denied/);
  });

  it("leaves a drop outside every terminal to whatever is there", async () => {
    document.elementFromPoint = () => document.body;
    await listening();
    await drop(["/tmp/a.png"]);
    expect(clipboardFailure()).toBeNull();
  });

  // A phone's terminal, or any shell on another computer: a path on this
  // device names nothing there, so typing one would hand its agent nothing.
  it("types nothing on a terminal whose shell is on another computer, and says so", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf, true);
    await listening();
    app.kept = { paths: ["/data/drops/1-ab/s.png"], problems: [] };
    await drop(["/var/folders/x/T/TemporaryItems/s.png"]);
    expect(term.pasted).toEqual([]);
    expect(app.asked).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toBe(REMOTE_DROP);
  });
});
