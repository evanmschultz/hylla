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
    onData() {
      return { dispose() {} };
    }
    clear() {}
    reset() {}
    resize() {}
    write() {}
    focus() {}
    refresh() {}
    paste(text: string) {
      this.pasted.push(text);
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

// A Mac whose drop catcher runs: Tauri's IPC, drag-drop listener and event
// bus are the boundary this test stands in for.
const tauri = vi.hoisted(() => ({
  kept: null as ((e: { payload: unknown }) => void) | null,
}));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => cmd === "file_drop_capture",
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: () => Promise.resolve(() => {}),
  }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen(_event: string, cb: (e: { payload: unknown }) => void) {
      tauri.kept = cb;
      return Promise.resolve(() => {});
    },
  }),
}));

const { acquireSlot, configureRendererPool } = await import("./rendererPool");
const { clipboardFailure, dismissClipboardFailure } = await import(
  "./terminalClipboard"
);
const { useTerminalFileDrop } = await import("./useTerminalFileDrop");

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
    unobserve() {}
  };
  configureRendererPool({
    resolveLeaf: () => ({
      writeToPty() {},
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
  tauri.kept = null;
});
afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

let nextLeaf = 500;
function terminalOnScreen() {
  const leafId = nextLeaf++;
  const slot = acquireSlot({
    leafId,
    container: document.createElement("div"),
    snapshot: null,
    altScreen: false,
    drainRing: () => {},
    shellExited: false,
    searchQuery: null,
    cols: 80,
    rows: 24,
    ownsSize: true,
    registerOsc: () => [],
    onSearchReady: () => {},
  });
  document.body.innerHTML = `<div data-pane-leaf="${leafId}" id="pane"></div>`;
  const pane = document.getElementById("pane") as HTMLElement;
  document.elementFromPoint = () => pane;
  return slot.term as unknown as { pasted: string[] };
}

async function dropKept(paths: string[], problems: string[] = []) {
  renderHook(() => useTerminalFileDrop());
  await new Promise((r) => setTimeout(r, 0));
  expect(tauri.kept).not.toBeNull();
  tauri.kept?.({ payload: { position: { x: 5, y: 5 }, paths, problems } });
}

describe("a drop the app caught, on a terminal", () => {
  it("types the saved screenshot's path", async () => {
    const term = terminalOnScreen();
    await dropKept(["/data/drops/1-ab/Screenshot 1.png"]);
    expect(term.pasted).toEqual(["/data/drops/1-ab/Screenshot\\ 1.png "]);
    expect(clipboardFailure()).toBeNull();
  });

  it("says why an item could not be kept, and types nothing", async () => {
    const term = terminalOnScreen();
    await dropKept([], ["Hylla cannot receive files sent by this app yet."]);
    expect(term.pasted).toEqual([]);
    expect(clipboardFailure()?.reason).toMatch(/cannot receive files/);
  });

  it("types what was kept and still says what was not", async () => {
    const term = terminalOnScreen();
    await dropKept(
      ["/a.png"],
      ["The dropped file was deleted before Hylla could save it: b.png."],
    );
    expect(term.pasted).toEqual(["/a.png "]);
    expect(clipboardFailure()?.reason).toMatch(/b\.png/);
  });

  it("says the drop carried no file when nothing in it could be kept", async () => {
    terminalOnScreen();
    await dropKept([]);
    expect(clipboardFailure()?.reason).toMatch(/no file path/);
  });
});
