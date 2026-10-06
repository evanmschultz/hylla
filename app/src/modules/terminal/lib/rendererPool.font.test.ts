// @vitest-environment jsdom

import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

/** Every fit any terminal made, by the slot's terminal. */
const fits: unknown[] = [];

// xterm and its addons are the boundary: the pool's own code and the real
// settings store run as shipped.
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    element = null;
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
    loadAddon(addon: { activate?: (t: unknown) => void }) {
      addon.activate?.(this);
    }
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
    hasSelection() {
      return false;
    }
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    term: unknown = null;
    activate(t: unknown) {
      this.term = t;
    }
    fit() {
      fits.push(this.term);
    }
  },
}));
vi.mock("@xterm/addon-search", () => ({
  SearchAddon: class {
    findNext() {}
  },
}));
vi.mock("@xterm/addon-serialize", () => ({
  SerializeAddon: class {
    serialize() {
      return "";
    }
  },
}));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-webgl", () => ({ WebglAddon: class {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: async () => {} }));
vi.mock("@/styles/terminalTheme", () => ({ buildTerminalTheme: () => ({}) }));

const { usePreferencesStore } = await import("@/modules/settings/preferences");
const { resolveFontFamily } = await import("@/lib/fonts");
const pool = await import("./rendererPool");

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
    unobserve() {}
  };
  globalThis.requestAnimationFrame = () => 0;
  globalThis.cancelAnimationFrame = () => {};
  pool.configureRendererPool({
    resolveLeaf: () => ({
      writeToPty() {},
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

function acquire(leafId: number) {
  return pool.acquireSlot({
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
}

/** The developer's saved state: the upgrade left the terminal's own font on. */
const SEEDED = {
  fontSize: 12,
  codeFontFamily: "",
  codeFontWeight: "normal",
  terminalFontOverride: true,
  terminalFontSize: 12,
  terminalFontFamily: "IosevkaTerm Nerd Font Mono",
  terminalFontWeight: "normal",
  terminalLetterSpacing: 0,
};

beforeEach(() => {
  usePreferencesStore.setState(SEEDED);
  fits.length = 0;
});

describe("with the terminal switch off, every terminal follows the General font", () => {
  it("open and pooled terminals take General size, face and weight in one change, with no pane mounted", () => {
    const shown = acquire(1);
    const pooled = acquire(2);
    pool.releaseSlot(2);
    expect(shown.term.options.fontSize).toBe(12);
    fits.length = 0;

    // What the settings window's writes become in this window's store.
    usePreferencesStore.setState({
      terminalFontOverride: false,
      fontSize: 18,
      codeFontFamily: "Hack Nerd Font",
      codeFontWeight: "300",
    });

    for (const slot of [shown, pooled]) {
      expect(slot.term.options).toMatchObject({
        fontSize: 18,
        fontFamily: resolveFontFamily("Hack Nerd Font"),
        fontWeight: "300",
        letterSpacing: 0,
      });
    }
    // The shown grid refits once for the whole change, not once per option.
    expect(fits.filter((t) => t === shown.term)).toHaveLength(1);
  });

  it("each slot's cell is measured from the page's own advance", () => {
    const slot = acquire(3);
    const strategy = (
      slot.term as unknown as {
        _core: {
          _charSizeService: { _measureStrategy: { dom?: boolean } };
        };
      }
    )._core._charSizeService._measureStrategy;
    expect(strategy.dom).toBe(true);
  });
});
