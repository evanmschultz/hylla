// @vitest-environment jsdom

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

type KeyHandler = (e: KeyboardEvent) => boolean;

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    buffer = { active: { type: "normal", length: 0 } };
    keyHandler: KeyHandler | null = null;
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
    attachCustomKeyEventHandler(h: KeyHandler) {
      this.keyHandler = h;
    }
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
// Tauri's clipboard plugin, across IPC: the boundary this test stands in for.
const native = vi.hoisted(() => ({
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => native);

const { acquireSlot, configureRendererPool } = await import("./rendererPool");
const { NO_TEXT_ON_CLIPBOARD, clipboardFailure, dismissClipboardFailure } =
  await import("./terminalClipboard");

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
    isLeafBusy: () => false,
    isLeafVisible: () => true,
    storeSnapshot() {},
  });
});

beforeEach(() => {
  native.readText.mockReset();
  dismissClipboardFailure();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke: () => {} });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

let nextLeaf = 1;
function bind() {
  const slot = acquireSlot({
    leafId: nextLeaf++,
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
  return slot.term as unknown as { keyHandler: KeyHandler; pasted: string[] };
}

const cmdV = () =>
  new KeyboardEvent("keydown", {
    metaKey: true,
    key: "v",
    code: "KeyV",
    cancelable: true,
  });

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("Cmd+V in the Mac desktop app", () => {
  it("pastes what the native clipboard holds", async () => {
    native.readText.mockResolvedValue("HYLLA-MARKER");
    const term = bind();
    const e = cmdV();
    expect(term.keyHandler(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    await settle();
    expect(term.pasted).toEqual(["HYLLA-MARKER"]);
  });

  it("sends an empty paste for an image, so Claude Code fetches it", async () => {
    native.readText.mockRejectedValue(NO_TEXT_ON_CLIPBOARD);
    const term = bind();
    term.keyHandler(cmdV());
    await settle();
    expect(term.pasted).toEqual([""]);
    expect(clipboardFailure()).toBeNull();
  });

  it("pastes nothing when the read fails, and shows why", async () => {
    native.readText.mockRejectedValue("clipboard busy");
    const term = bind();
    term.keyHandler(cmdV());
    await settle();
    expect(term.pasted).toEqual([]);
    expect(clipboardFailure()?.reason).toBe("clipboard busy");
  });

  it("the phone build leaves Cmd+V to WebKit's own paste", async () => {
    vi.stubEnv("MODE", "mobile");
    const term = bind();
    const e = cmdV();
    expect(term.keyHandler(e)).toBe(true);
    expect(e.defaultPrevented).toBe(false);
    expect(native.readText).not.toHaveBeenCalled();
  });
});
