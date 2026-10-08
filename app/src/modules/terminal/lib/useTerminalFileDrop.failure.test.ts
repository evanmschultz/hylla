// @vitest-environment jsdom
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

const { acquireSlot, configureRendererPool } = await import("./rendererPool");
const { clipboardFailure, dismissClipboardFailure, reportDropFailure } =
  await import("./terminalClipboard");

// The session's side of the bridge: what reached the shell, and why typing
// would not right now (null when it would).
const shell = { written: [] as string[], refusal: null as string | null };
const { useTerminalFileDrop } = await import("./useTerminalFileDrop");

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
});
afterEach(() => {
  cleanup();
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

/** A pane for `leafId` filling the window, so every drop point lands on it. */
function paneOnScreen(leafId: number) {
  document.body.innerHTML = `<div data-pane-leaf="${leafId}" id="pane"></div>`;
  const pane = document.getElementById("pane") as HTMLElement;
  document.elementFromPoint = () => pane;
}

async function listening() {
  renderHook(() => useTerminalFileDrop());
  await new Promise((r) => setTimeout(r, 0));
}

function drop(paths: string[]) {
  drag.handler?.({
    payload: { type: "drop", paths, position: { x: 10, y: 10 } },
  });
}

describe("a file dropped on a terminal", () => {
  it("types the escaped path into the terminal under it", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    drop(["/tmp/it's mine.png"]);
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
    drop(["/tmp/a.png"]);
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
    drop(["/tmp/a.png"]);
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
    drop(["/tmp/a.png"]);
    expect(shell.written).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toMatch(
      /^The terminal is not taking input right now: /,
    );
  });

  it("types a screenshot thumbnail's staged file by its own path", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    const staged =
      "/var/folders/79/x/T/TemporaryItems/NSIRD_screencaptureui_1obfAZ/Screenshot 2026-10-05 at 19.21.34.png";
    drop([staged]);
    expect(term.pasted).toEqual([
      "/var/folders/79/x/T/TemporaryItems/NSIRD_screencaptureui_1obfAZ/Screenshot\\ 2026-10-05\\ at\\ 19.21.34.png ",
    ]);
    expect(clipboardFailure()).toBeNull();
  });

  it("shows why when the drop carried no file path", async () => {
    const leaf = nextLeaf++;
    const term = bind(leaf);
    paneOnScreen(leaf);
    await listening();
    drop([]);
    expect(term.pasted).toEqual([]);
    expect(clipboardFailure()).toMatchObject({ action: "drop" });
    expect(clipboardFailure()?.reason).toMatch(/no file path/);
  });

  it("shows why when the pane under the drop has no running terminal", async () => {
    paneOnScreen(nextLeaf++);
    await listening();
    drop(["/tmp/a.png"]);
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
    drop(["/tmp/a.png"]);
    expect(clipboardFailure()).toBeNull();
  });
});
