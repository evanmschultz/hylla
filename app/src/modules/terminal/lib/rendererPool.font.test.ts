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

/** The one installed family the host knows, by weight; every other is absent. */
const INSTALLED = "IosevkaTerm Nerd Font Mono";
const FACE_BYTES: Record<number, ArrayBuffer> = {
  400: new ArrayBuffer(4),
  700: new ArrayBuffer(8),
};
const asked: { family: string; weight: number }[] = [];
// The desktop host is the boundary: its lookup has its own tests against Core
// Text and real font files (src-tauri/src/modules/fonts.rs).
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (
    cmd: string,
    args: { family: string; weight: number; name: string },
  ) => {
    if (cmd === "installed_font_family") {
      if (args.name === INSTALLED) {
        return { family: INSTALLED, system: false, bold: true };
      }
      throw { kind: "not_installed", family: args.name };
    }
    if (cmd !== "installed_font_face") throw new Error(`unexpected ${cmd}`);
    asked.push({ family: args.family, weight: args.weight });
    const bytes = FACE_BYTES[args.weight];
    if (args.family === INSTALLED && bytes) return bytes;
    throw { kind: "not_installed", family: args.family };
  },
}));

/** Every face the page registered, in order. */
const added: { family: string; source: unknown; weight: string }[] = [];
class FakeFontFace {
  constructor(
    readonly family: string,
    readonly source: unknown,
    readonly descriptors: { weight?: string } = {},
  ) {}
  get weight() {
    return this.descriptors.weight ?? "normal";
  }
  load() {
    return Promise.resolve(this);
  }
}
vi.mock("@/styles/terminalTheme", () => ({ buildTerminalTheme: () => ({}) }));

const { usePreferencesStore } = await import("@/modules/settings/preferences");
const { resolveFontFamily } = await import("@/lib/fonts");
const pool = await import("./rendererPool");
const { terminalFontRefusal } = await import("./terminalFace");

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
    unobserve() {}
  };
  globalThis.FontFace = FakeFontFace as unknown as typeof FontFace;
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: {
      add: (f: FakeFontFace) => {
        added.push({ family: f.family, source: f.source, weight: f.weight });
      },
      load: async () => [],
      ready: Promise.resolve(),
    },
  });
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

describe("an installed face reaches the terminal as a web font", () => {
  // WKWebView draws xterm's WebGL glyph atlas, a canvas outside the page, with
  // web and system fonts only: a face the user installed has to become one.
  it("registers the face's regular and bold bytes and draws every terminal with them", async () => {
    const slot = acquire(10);
    await pool.ensureTerminalFace();

    // Once per weight since the pool started, however often it was asked.
    expect(asked.filter((a) => a.family === INSTALLED)).toEqual([
      { family: INSTALLED, weight: 400 },
      { family: INSTALLED, weight: 700 },
    ]);
    const alias = added[0]?.family;
    expect(alias).toBeTruthy();
    expect(alias).not.toBe(INSTALLED);
    expect(added).toEqual([
      { family: alias, source: FACE_BYTES[400], weight: "400" },
      { family: alias, source: FACE_BYTES[700], weight: "700" },
    ]);
    // The registered face first, then the stack as declared.
    expect(slot.term.options.fontFamily).toBe(
      `"${alias}", ${resolveFontFamily(INSTALLED)}`,
    );
    // A terminal made after the load starts on it.
    expect(acquire(11).term.options.fontFamily).toBe(
      slot.term.options.fontFamily,
    );
  });

  it("a family the host does not have keeps the declared stack", async () => {
    added.length = 0;
    usePreferencesStore.setState({ terminalFontFamily: "No Such Font Xyz" });
    const slot = acquire(12);
    await pool.ensureTerminalFace();
    expect(added).toEqual([]);
    expect(slot.term.options.fontFamily).toBe(
      resolveFontFamily("No Such Font Xyz"),
    );
    // Said for the terminal to show, not only kept to itself.
    expect(terminalFontRefusal()).toEqual({
      font: "No Such Font Xyz",
      reason: 'no installed font is named "No Such Font Xyz"',
    });
  });
});
