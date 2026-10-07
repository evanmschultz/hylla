// @vitest-environment jsdom

import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

type KeyHandler = (e: KeyboardEvent) => boolean;

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    buffer = { active: { type: "normal", length: 0 } };
    keyHandler: KeyHandler | null = null;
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
    attachCustomKeyEventHandler(h: KeyHandler) {
      this.keyHandler = h;
    }
    onData() {
      return { dispose() {} };
    }
    clear() {}
    reset() {}
    resize(c: number, r: number) {
      this.cols = c;
      this.rows = r;
    }
    write() {}
    inputs: string[] = [];
    input(d: string) {
      this.inputs.push(d);
    }
    focus() {}
    refresh() {}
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
vi.mock("@xterm/addon-search", () => ({
  SearchAddon: class {
    findNext() {}
  },
}));
vi.mock("@xterm/addon-serialize", () => ({ SerializeAddon: class {} }));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-webgl", () => ({ WebglAddon: class {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: async () => {} }));
vi.mock("@/lib/fonts", () => ({ resolveFontFamily: (f: string) => f }));
vi.mock("@/styles/terminalTheme", () => ({ buildTerminalTheme: () => ({}) }));
vi.mock("@/modules/settings/preferences", () => {
  const prefs = {
    fontSize: 14,
    codeFontFamily: "",
    codeFontWeight: "normal",
    terminalFontOverride: false,
    terminalFontFamily: "",
    terminalFontWeight: "normal",
    terminalLetterSpacing: 0,
    zoomLevel: 1,
    terminalScrollback: 1000,
    backgroundKind: "none",
    backgroundImageId: null,
  };
  return {
    usePreferencesStore: { getState: () => prefs, subscribe: () => () => {} },
  };
});

const written: string[] = [];

const { acquireSlot, configureRendererPool } = await import("./rendererPool");

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
    unobserve() {}
  };
  configureRendererPool({
    resolveLeaf: () => ({
      writeToPty: (d: string) => written.push(d),
      inputRefusal: () => null,
      resizePty() {},
      kickPty() {},
    }),
    evictLeaf() {},
    isLeafFocused: () => false,
    isLeafBlocks: () => false,
    isLeafBusy: () => false,
    isLeafVisible: () => true,
    storeSnapshot() {},
  });
});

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
  const term = slot.term as unknown as {
    buffer: { active: { type: string } };
    keyHandler: KeyHandler;
    inputs: string[];
  };
  return term;
}

const optRight = () =>
  new KeyboardEvent("keydown", {
    altKey: true,
    key: "ArrowRight",
    code: "ArrowRight",
  });

// The rewrite is only real if the pool feeds it the slot's live buffer.
describe("the pool's key handler reads the slot's screen", () => {
  it("rewrites for a shell prompt", () => {
    written.length = 0;
    const term = bind(1);
    expect(term.keyHandler(optRight())).toBe(false);
    expect(written).toEqual(["\x1bf"]);
  });

  it("hands native keys to a TUI on the alternate screen", () => {
    written.length = 0;
    const term = bind(2);
    term.buffer.active.type = "alternate";
    expect(term.keyHandler(optRight())).toBe(true);
    expect(written).toEqual([]);
  });
});

const space = () =>
  new KeyboardEvent("keydown", { key: " ", code: "Space", cancelable: true });

// Wiring only; phoneTyping.test.ts drives a real xterm through the taps.
describe("the pool's key handler and the phone's typing", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("the phone build types a space from its keydown and cancels it", () => {
    vi.stubEnv("MODE", "mobile");
    const term = bind(3);
    const e = space();
    expect(term.keyHandler(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    expect(term.inputs).toEqual([" "]);
  });

  it("the desktop leaves the space to xterm, as before", () => {
    vi.stubEnv("MODE", "production");
    const term = bind(4);
    const e = space();
    expect(term.keyHandler(e)).toBe(true);
    expect(e.defaultPrevented).toBe(false);
    expect(term.inputs).toEqual([]);
  });
});
