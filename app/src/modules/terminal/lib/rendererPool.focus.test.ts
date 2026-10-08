// @vitest-environment jsdom

import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const focused: number[] = [];

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    id = 0;
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    buffer = { active: { type: "normal", length: 0 } };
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
    focus() {
      focused.push(this.id);
    }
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

const {
  acquireSlot,
  configureRendererPool,
  focusSlot,
  focusSlotOnShow,
  releaseSlot,
} = await import("./rendererPool");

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
    // Every leaf here is the one its tab shows, so the pool would focus it.
    isLeafFocused: () => true,
    isLeafBlocks: () => false,
    isLeafBusy: () => false,
    isLeafVisible: () => true,
    storeSnapshot() {},
  });
});

afterEach(() => {
  vi.unstubAllEnvs();
  focused.length = 0;
});

/** Binds a leaf to a slot, as a terminal tab coming on screen does. */
function show(leafId: number) {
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
  (slot.term as unknown as { id: number }).id = leafId;
}

/** The pool unhides a new slot two frames on, then focuses it. */
const twoFrames = () =>
  new Promise<void>((r) =>
    requestAnimationFrame(() => requestAnimationFrame(() => r())),
  );

describe("a terminal coming on screen", () => {
  it("on the desktop, takes focus so typing starts at once", async () => {
    vi.stubEnv("MODE", "production");
    show(11);
    focusSlotOnShow(11);
    await twoFrames();
    await twoFrames();
    expect(focused).toContain(11);
  });

  it("on the phone, waits for a tap: focus would raise the keyboard", async () => {
    vi.stubEnv("MODE", "mobile");
    show(12);
    focusSlotOnShow(12);
    await twoFrames();
    await twoFrames();
    expect(focused).toEqual([]);
  });

  it("on the phone, coming back to a terminal waits for a tap too", async () => {
    vi.stubEnv("MODE", "mobile");
    show(14);
    await twoFrames();
    releaseSlot(14);
    // The slot kept this leaf's screen, so it comes back the quick way.
    show(14);
    await twoFrames();
    expect(focused).toEqual([]);
    vi.stubEnv("MODE", "production");
    releaseSlot(14);
    show(14);
    expect(focused).toEqual([14]);
  });

  it("on the phone, a tap into it still focuses it", () => {
    vi.stubEnv("MODE", "mobile");
    show(13);
    focusSlot(13);
    expect(focused).toEqual([13]);
  });
});
