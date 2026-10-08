// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

// xterm draws into a canvas jsdom has none of; the fake keeps what was pasted.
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
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: DropPayload }) => void) {
      drag.handler = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
// The app's side across IPC: it kept nothing of these drops, so Tauri's paths
// are typed; the session's event subscriptions are module wiring.
function answerIpc() {
  mockIPC((cmd) => {
    if (cmd.startsWith("plugin:event|")) return null;
    if (cmd === "file_drop_kept") return null;
    throw new Error(`unexpected ${cmd}`);
  });
}
// Before the imports below: the session module subscribes as it loads.
answerIpc();

const { acquireSlot, configureRendererPool } = await import("./rendererPool");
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
      inputRefusal: () => null,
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

afterEach(() => {
  cleanup();
  clearMocks();
  answerIpc();
  drag.handler = null;
  document.body.innerHTML = "";
  document.documentElement.style.removeProperty("--app-zoom");
  vi.unstubAllGlobals();
});

let nextLeaf = 100;
function bind(leafId: number) {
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
  // The pool holds five slots and hands an earlier test's terminal back.
  const term = slot.term as unknown as { pasted: string[] };
  term.pasted = [];
  return term;
}

/** Two terminals side by side, split at CSS x=`split`. */
function twoPanes(split: number) {
  const left = nextLeaf++;
  const right = nextLeaf++;
  const terms = new Map([
    [left, bind(left)],
    [right, bind(right)],
  ]);
  document.body.innerHTML = `<div data-pane-leaf="${left}" id="left"></div><div data-pane-leaf="${right}" id="right"></div>`;
  const leftEl = document.getElementById("left") as HTMLElement;
  const rightEl = document.getElementById("right") as HTMLElement;
  const hits: [number, number][] = [];
  document.elementFromPoint = (x: number, y: number) => {
    hits.push([x, y]);
    return x < split ? leftEl : rightEl;
  };
  /** The leaves whose terminal was typed into since the last ask. */
  const typedInto = () =>
    [...terms].flatMap(([leaf, term]) => {
      const got = term.pasted.length ? [leaf] : [];
      term.pasted = [];
      return got;
    });
  return { left, right, hits, typedInto };
}

async function listening() {
  renderHook(() => useTerminalFileDrop());
  await new Promise((r) => setTimeout(r, 0));
  expect(drag.handler).not.toBeNull();
}

async function dropAt(x: number, y: number) {
  drag.handler?.({
    payload: { type: "drop", paths: ["/tmp/a.txt"], position: { x, y } },
  });
  await new Promise((r) => setTimeout(r, 0));
}

// On macOS wry reports the drag point in window points, which the webview's
// page zoom never changes. The page lays out in CSS px, which ARE scaled by
// it. At 150% a window point is 1.5 CSS px, so hit-testing the raw point picks
// whatever sits 1.5x further from the corner: a different pane, or no pane.
describe("a native file drop under page zoom", () => {
  it("pastes into the pane under the cursor at 150% zoom", async () => {
    // A 800x600pt window at 150% is 533x400 CSS px, at a Retina dpr of 3.
    vi.stubGlobal("innerWidth", 533);
    vi.stubGlobal("innerHeight", 400);
    vi.stubGlobal("devicePixelRatio", 3);
    document.documentElement.style.setProperty("--app-zoom", "1.5");
    const panes = twoPanes(200);
    await listening();
    // The cursor is over the LEFT pane at CSS (150, 100): window point (225, 150).
    await dropAt(225, 150);
    expect(panes.hits[panes.hits.length - 1]).toEqual([150, 100]);
    expect(panes.typedInto()).toEqual([panes.left]);
  });

  // Each zoom puts the two panes' split at a different window point. A drop
  // just left of the split must land left, and just right of it right.
  it.each([
    [0.5, 1],
    [1, 2],
    [2, 4],
  ])("finds the right pane at %sx zoom (dpr %s)", async (zoom, dpr) => {
    vi.stubGlobal("innerWidth", Math.round(800 / zoom));
    vi.stubGlobal("innerHeight", Math.round(600 / zoom));
    vi.stubGlobal("devicePixelRatio", dpr);
    document.documentElement.style.setProperty("--app-zoom", String(zoom));
    const split = 200;
    const panes = twoPanes(split);
    await listening();
    await dropAt((split - 10) * zoom, 50 * zoom);
    expect(panes.typedInto()).toEqual([panes.left]);
    await dropAt((split + 10) * zoom, 50 * zoom);
    expect(panes.typedInto()).toEqual([panes.right]);
  });
});
