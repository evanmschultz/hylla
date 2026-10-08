// @vitest-environment jsdom

import { beforeAll, describe, expect, it, vi } from "vitest";

/** Everything written to any terminal, in order. */
const written: string[] = [];
const kicks: number[] = [];

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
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
    write(data: string | Uint8Array) {
      written.push(
        typeof data === "string" ? data : new TextDecoder().decode(data),
      );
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

const { acquireSlot, configureRendererPool } = await import("./rendererPool");

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
    unobserve() {}
  };
  configureRendererPool({
    resolveLeaf: (leafId) => ({
      writeToPty() {},
      inputRefusal: () => null,
      resizePty() {},
      kickPty: () => {
        kicks.push(leafId);
      },
    }),
    evictLeaf() {},
    isLeafFocused: () => false,
    isLeafBlocks: () => false,
    isLeafBusy: () => false,
    isLeafVisible: () => true,
    storeSnapshot() {},
  });
});

/**
 * A leaf coming back on screen after its slot was taken: the screen it had
 * then, and what arrived for it since.
 */
function comeBack(leafId: number, ownsSize: boolean) {
  written.length = 0;
  kicks.length = 0;
  acquireSlot({
    leafId,
    container: document.createElement("div"),
    snapshot: "SCREEN-AT-9AM",
    altScreen: true,
    drainRing: (write) => write(new TextEncoder().encode("OUTPUT-SINCE-9AM")),
    shellExited: false,
    searchQuery: null,
    cols: 80,
    rows: 24,
    ownsSize,
    registerOsc: () => [],
    onSearchReady: () => {},
  });
}

describe("a full-screen program's leaf coming back on screen", () => {
  it("a mirrored leaf draws everything that arrived while it had no slot", () => {
    // It cannot make the program redraw: the computer owns the terminal's
    // size. Dropping what arrived leaves the screen from when the slot was
    // taken, hours old, under a terminal that still takes typing.
    comeBack(41, false);
    expect(written.join("|")).toContain("SCREEN-AT-9AM|OUTPUT-SINCE-9AM");
    expect(kicks).toEqual([]);
  });

  it("a leaf that owns its size drops it and makes the program redraw", () => {
    comeBack(42, true);
    expect(written.join("|")).not.toContain("OUTPUT-SINCE-9AM");
    expect(kicks).toEqual([42]);
  });
});
