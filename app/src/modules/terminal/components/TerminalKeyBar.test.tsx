// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetModifiers } from "../lib/keyBar";

type FakeTerm = {
  cols: number;
  rows: number;
  options: Record<string, unknown>;
  modes: { applicationCursorKeysMode: boolean; bracketedPasteMode: boolean };
  write: (d: string | Uint8Array, cb?: () => void) => void;
  resize: (c: number, r: number) => void;
  onResize: () => { dispose: () => void };
  reset: () => void;
  clear: () => void;
  blur: () => void;
  textarea?: HTMLTextAreaElement;
};

const pool = vi.hoisted(() => {
  const state: {
    bound: Map<number, { term: FakeTerm }>;
    // Off: a released slot is gone. On: it is kept for its leaf, and taking it
    // back focuses its input inside the acquire, as the real pool's fast path
    // does; `focusedWith` records the input's inputmode at that focus.
    retain: boolean;
    retained: Map<number, { term: FakeTerm }>;
    focusedWith: [string | null, HTMLTextAreaElement | undefined][];
    adapter: {
      resolveLeaf(id: number): { writeToPty(d: string): void } | null;
    } | null;
  } = {
    bound: new Map(),
    retain: false,
    retained: new Map(),
    focusedWith: [],
    adapter: null,
  };
  const makeTerm = (): FakeTerm => ({
    cols: 80,
    rows: 24,
    options: {},
    modes: { applicationCursorKeysMode: false, bracketedPasteMode: false },
    write: (_d, cb) => cb?.(),
    resize: () => {},
    onResize: () => ({ dispose: () => {} }),
    reset: () => {},
    clear: () => {},
    blur: () => {},
  });
  return { state, makeTerm };
});

vi.mock("../lib/rendererPool", () => {
  const noop = () => {};
  return {
    acquireSlot: (p: { leafId: number }) => {
      const kept = pool.state.retained.get(p.leafId);
      if (kept) {
        pool.state.retained.delete(p.leafId);
        pool.state.bound.set(p.leafId, kept);
        const field = kept.term.textarea;
        pool.state.focusedWith.push([
          field?.getAttribute("inputmode") ?? null,
          field,
        ]);
        return kept;
      }
      const slot = { term: pool.makeTerm() };
      pool.state.bound.set(p.leafId, slot);
      return slot;
    },
    configureRendererPool: (a: typeof pool.state.adapter) => {
      pool.state.adapter = a;
    },
    getLiveSlotForLeaf: (id: number) =>
      pool.state.bound.get(id) ?? pool.state.retained.get(id) ?? null,
    getSlotForLeaf: (id: number) => pool.state.bound.get(id) ?? null,
    releaseSlot: (id: number) => {
      const slot = pool.state.bound.get(id);
      pool.state.bound.delete(id);
      if (slot && pool.state.retain) pool.state.retained.set(id, slot);
      return null;
    },
    disposeLeafSlot: (id: number) => {
      pool.state.bound.delete(id);
      pool.state.retained.delete(id);
    },
    discardRetainedSlot: noop,
    isLeafAltScreen: () => false,
    parkLeafSlot: noop,
    refreshLeafSlot: noop,
    setLeafOwnsSize: noop,
    setSlotFocused: noop,
    focusSlot: noop,
    focusSlotOnShow: noop,
    poolSize: () => 0,
    poolSlotStats: () => [],
    applyBackgroundActive: noop,
    applyCursorBlink: noop,
    applyFontFamily: noop,
    applyFontSize: noop,
    applyFontWeight: noop,
    applyLetterSpacing: noop,
    applyTheme: noop,
    applyScrollback: noop,
    applyWebglPreference: noop,
  };
});

vi.mock("@/lib/fonts", () => ({
  ensureMonoFontsLoaded: async () => {},
  hasNerdFont: async () => true,
}));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: () => null }));
vi.mock("@/modules/settings/preferences", () => {
  const prefs: Record<string, unknown> = {
    terminalShell: "",
    terminalFontSize: 14,
  };
  const usePreferencesStore = Object.assign(
    (sel: (p: Record<string, unknown>) => unknown) => sel(prefs),
    {
      getState: () => prefs,
      setState: (p: Record<string, unknown>) => Object.assign(prefs, p),
    },
  );
  return { usePreferencesStore };
});
const saved = vi.hoisted(() => ({
  setTerminalFontSize: vi.fn(async () => {}),
  setPhoneTerminalFontSize: vi.fn(async () => {}),
}));
vi.mock("@/modules/settings/store", () => ({
  setTerminalFontSize: saved.setTerminalFontSize,
  setPhoneTerminalFontSize: saved.setPhoneTerminalFontSize,
  terminalBaseFontSize: (p: { terminalFontSize: number }) => p.terminalFontSize,
  terminalFontFamilyOf: () => "",
  terminalFontWeightOf: () => "normal",
  terminalLetterSpacingOf: () => 0,
  TERMINAL_FONT_SIZE_MIN: 8,
  TERMINAL_FONT_SIZE_MAX: 32,
}));

let writes: string[] = [];
const decoder = new TextDecoder();

beforeEach(() => {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
  // jsdom implements none of it; the key row observes its own width.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  writes = [];
  saved.setTerminalFontSize.mockClear();
  saved.setPhoneTerminalFontSize.mockClear();
  mockIPC((cmd, args) => {
    if (cmd.startsWith("plugin:event|")) return null;
    if (cmd === "pty_write") writes.push(decoder.decode(args as Uint8Array));
    if (cmd === "pty_open") return 41;
    return null;
  });
});

afterEach(async () => {
  vi.useRealTimers();
  cleanup();
  resetModifiers();
  const mod = await import("../lib/useTerminalSession");
  for (const s of mod.terminalDebugStats().sessions)
    mod.disposeSession(s.leafId);
  clearMocks();
  pool.state.bound.clear();
  pool.state.retained.clear();
  pool.state.focusedWith = [];
});

let nextLeaf = 5000;

/** A live local session, its pty attached, so writes reach `pty_write`. */
async function liveLeaf(): Promise<number> {
  const mod = await import("../lib/useTerminalSession");
  const leafId = nextLeaf++;
  const container = { current: document.createElement("div") };
  renderHook(() =>
    mod.useTerminalSession({ leafId, container, visible: true }),
  );
  await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
  await waitFor(() =>
    expect(
      mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId)?.pty,
    ).toBe(true),
  );
  writes = [];
  return leafId;
}

const typed = (leafId: number, data: string) =>
  pool.state.adapter?.resolveLeaf(leafId)?.writeToPty(data);

function tabsFor(leafId: number): Tab[] {
  return [
    {
      id: 1,
      kind: "terminal",
      title: "zsh",
      paneTree: { kind: "leaf", id: leafId },
      activeLeafId: leafId,
    },
    { id: 2, kind: "editor", title: "a.ts", path: "/a.ts" },
  ] as unknown as Tab[];
}

async function barFor(leafId: number) {
  const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
  return render(
    <ActiveTerminalKeyBar tabs={tabsFor(leafId)} activeId={1} compact />,
  );
}

// First in the file, so it pays the cold import of the session module.
describe("key bar with the soft keyboard up", { timeout: 60_000 }, () => {
  const realViewport = window.visualViewport;
  const realInner = window.innerHeight;
  function keyboardUp(pinnedFrame: boolean) {
    Object.defineProperty(window, "innerHeight", {
      configurable: true,
      value: 874,
    });
    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      value: {
        height: 500,
        offsetTop: 0,
        addEventListener: () => {},
        removeEventListener: () => {},
      },
    });
    if (pinnedFrame) document.documentElement.dataset.keyboard = "open";
  }
  afterEach(() => {
    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      value: realViewport,
    });
    Object.defineProperty(window, "innerHeight", {
      configurable: true,
      value: realInner,
    });
    delete document.documentElement.dataset.keyboard;
  });
  const barRow = () =>
    screen.getByRole("toolbar", { name: "Terminal keys" }).parentElement;

  // The phone frame already ends at the keyboard; floating the row there
  // leaves its in-flow spacer as a blank strip above the row.
  it("stays in flow when the frame is pinned to the visual viewport", async () => {
    keyboardUp(true);
    const leafId = await liveLeaf();
    await barFor(leafId);
    expect(barRow()?.className).not.toMatch(/\bfixed\b/);
    expect(barRow()?.parentElement?.className).not.toMatch(/h-\[52px\]/);
  });

  it("floats onto the keyboard when nothing pins the frame", async () => {
    keyboardUp(false);
    const leafId = await liveLeaf();
    await barFor(leafId);
    expect(barRow()?.className).toMatch(/\bfixed\b/);
  });

  /** The terminal's own input, which xterm focuses on any tap. */
  function inputOf(leafId: number): HTMLTextAreaElement {
    const field = document.createElement("textarea");
    document.body.append(field);
    const slot = pool.state.bound.get(leafId);
    if (!slot) throw new Error("leaf has no slot");
    slot.term.textarea = field;
    return field;
  }

  /**
   * xterm focuses its input on every tap, and a focused field raises the iOS
   * keyboard, so blurring alone lasts until the reader next touches the grid
   * to read or scroll. The input keeps taking focus — the key row and a
   * hardware keyboard still type — but asks for no soft keyboard.
   */
  it("hides the keyboard so a tap on the grid does not bring it back", async () => {
    keyboardUp(true);
    const leafId = await liveLeaf();
    const field = inputOf(leafId);
    field.focus();
    await barFor(leafId);

    const hide = screen.getByRole("button", { name: "Hide keyboard" });
    expect(hide.closest('[role="toolbar"]')).not.toBeNull();
    fireEvent.click(hide);

    expect(document.activeElement).not.toBe(field);
    expect(field.getAttribute("inputmode")).toBe("none");
  });

  /**
   * A leaf's renderer binds only after its fonts load, which is after the key
   * row for it has mounted: a new tab, or a desktop session the phone attaches.
   * The keyboard the reader put away must stay away on that leaf's input too,
   * or the first tap to scroll it raises the keyboard again.
   */
  it("keeps the keyboard down on a leaf whose renderer binds after its row", async () => {
    const soft = await import("../lib/softKeyboard");
    keyboardUp(true);
    const first = await liveLeaf();
    inputOf(first);
    const firstBar = await barFor(first);
    fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));
    firstBar.unmount();
    expect(soft.softKeyboardHidden()).toBe(true);

    const make = pool.makeTerm;
    const late = document.createElement("textarea");
    document.body.append(late);
    pool.makeTerm = () => ({ ...make(), textarea: late });
    try {
      const leafId = nextLeaf;
      await barFor(leafId);
      expect(await liveLeaf()).toBe(leafId);
      await act(async () => {});

      expect(late.getAttribute("inputmode")).toBe("none");
    } finally {
      pool.makeTerm = make;
      soft.showSoftKeyboard(null, () => {});
    }
  });

  /**
   * The reader's choice is one choice. A second leaf already on screen beside
   * the active one — a split — must carry it before the first tap on it: the
   * row's own effect reaches that leaf only after the tap has made it active,
   * which is after its input took focus and raised the keyboard.
   */
  it("keeps the keyboard down on a split's other leaf already on screen", async () => {
    const soft = await import("../lib/softKeyboard");
    keyboardUp(true);
    const active = await liveLeaf();
    const beside = await liveLeaf();
    inputOf(active);
    const besideField = inputOf(beside);
    try {
      await barFor(active);
      fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));
      expect(soft.softKeyboardHidden()).toBe(true);

      expect(besideField.getAttribute("inputmode")).toBe("none");

      // And back: a tap on that leaf must raise the keyboard once it is let back.
      soft.showSoftKeyboard(null, () => {});
      expect(besideField.hasAttribute("inputmode")).toBe(false);
    } finally {
      soft.showSoftKeyboard(null, () => {});
    }
  });

  /**
   * A leaf off screen keeps its slot retained, and rebinding that slot focuses
   * its input inside the acquire, before anything after it can run. A keyboard
   * put away while the leaf was off screen must already be on that input then.
   */
  it("keeps the keyboard down on a retained slot focused as it rebinds", async () => {
    const soft = await import("../lib/softKeyboard");
    const mod = await import("../lib/useTerminalSession");
    pool.state.retain = true;
    try {
      const leafId = nextLeaf++;
      const container = { current: document.createElement("div") };
      const view = renderHook(
        ({ visible }) => mod.useTerminalSession({ leafId, container, visible }),
        { initialProps: { visible: true } },
      );
      await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));
      const field = inputOf(leafId);

      view.rerender({ visible: false });
      await waitFor(() => expect(pool.state.retained.has(leafId)).toBe(true));
      soft.hideSoftKeyboard(null);
      pool.state.focusedWith = [];

      view.rerender({ visible: true });
      await waitFor(() => expect(pool.state.bound.has(leafId)).toBe(true));

      expect(pool.state.focusedWith).toEqual([["none", field]]);
    } finally {
      pool.state.retain = false;
      soft.showSoftKeyboard(null, () => {});
    }
  });

  it("offers the keyboard back once it is down, and lets taps raise it again", async () => {
    keyboardUp(true);
    const leafId = await liveLeaf();
    const field = inputOf(leafId);
    const first = await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));
    first.unmount();
    field.removeAttribute("inputmode");

    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      value: {
        height: 874,
        offsetTop: 0,
        addEventListener: () => {},
        removeEventListener: () => {},
      },
    });
    await barFor(leafId);
    // A remounted row finds the choice already on the field.
    expect(field.getAttribute("inputmode")).toBe("none");
    expect(screen.queryByRole("button", { name: "Hide keyboard" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show keyboard" }));

    expect(field.hasAttribute("inputmode")).toBe(false);
  });
});

describe("pinch zoom on the terminal surface", () => {
  const two = (gap: number) => [
    { clientX: 0, clientY: 0 },
    { clientX: gap, clientY: 0 },
  ];

  // The stack puts the surface and the key bar in one column; the pinch scales
  // the surface, so the column is what has to clip it.
  async function surfaceFor(leafId: number) {
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const column = document.createElement("div");
    const el = document.createElement("div");
    column.append(el);
    document.body.append(column);
    const surface = { current: el };
    render(
      <ActiveTerminalKeyBar
        tabs={tabsFor(leafId)}
        activeId={1}
        compact
        surface={surface}
      />,
    );
    return el;
  }

  it("magnifies pixels while pinching and lets go on release", async () => {
    const el = await surfaceFor(await liveLeaf());
    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(200) });
    expect(el.style.transform).toBe("scale(2)");
    fireEvent.touchEnd(el, { touches: [] });
    expect(el.style.transform).toBe("");
  });

  it("never writes a saved terminal font size, this build's or the other's", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const el = await surfaceFor(await liveLeaf());
    const before = usePreferencesStore.getState().terminalFontSize;
    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(260) });
    fireEvent.touchEnd(el, { touches: [] });
    expect(saved.setTerminalFontSize).not.toHaveBeenCalled();
    expect(saved.setPhoneTerminalFontSize).not.toHaveBeenCalled();
    expect(usePreferencesStore.getState().terminalFontSize).toBe(before);
  });

  // scale(4) on an unclipped surface paints the terminal over the key bar.
  it("clips the column it grows inside, and only while pinching", async () => {
    const el = await surfaceFor(await liveLeaf());
    const column = el.parentElement as HTMLElement;
    expect(column.style.overflow).toBe("");
    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(400) });
    expect(el.style.transform).toBe("scale(4)");
    expect(column.style.overflow).toBe("hidden");
    fireEvent.touchEnd(el, { touches: [] });
    expect(column.style.overflow).toBe("");
  });

  it("leaves a mirrored pane to fit itself", async () => {
    const el = await surfaceFor(await liveLeaf());
    const mirror = document.createElement("div");
    mirror.dataset.mirrorScroll = "";
    el.append(mirror);
    fireEvent.touchStart(mirror, { touches: two(100) });
    fireEvent.touchMove(mirror, { touches: two(200) });
    expect(el.style.transform).toBe("");
  });
});

describe("overflowEdges", () => {
  // The fade is the only sign the row continues; claiming an edge that is
  // already at its end is the same defect pointed the other way.
  it("claims an edge only where keys are actually past it", async () => {
    const { overflowEdges } = await import("./TerminalKeyBar");
    expect(overflowEdges(0, 900, 390)).toBe("end");
    expect(overflowEdges(510, 900, 390)).toBe("start");
    expect(overflowEdges(200, 900, 390)).toBe("both");
    expect(overflowEdges(0, 390, 390)).toBe("none");
  });

  it("calls a sub-pixel remainder an end, not more keys", async () => {
    const { overflowEdges } = await import("./TerminalKeyBar");
    expect(overflowEdges(0, 390.4, 390)).toBe("none");
    expect(overflowEdges(0.4, 900, 390)).toBe("end");
  });

  // JetBrains Mono arrives at `font-display: swap`, after the first paint. It
  // rewidths every key while the row's own box stands still, so a watcher on
  // the row alone reads the pre-swap width forever.
  it("re-reads when a KEY rewidths and the row's own box does not", async () => {
    const { useOverflowEdges } = await import("./TerminalKeyBar");
    const targets: Element[] = [];
    let fire = () => {};
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          fire = cb;
        }
        observe(t: Element) {
          targets.push(t);
        }
        unobserve() {}
        disconnect() {}
      },
    );

    const row = document.createElement("div");
    // More than one, because the swap rewidths EVERY key at once and a row
    // with a single child cannot tell "every key" from "the first key".
    const keys = ["ctrl", "alt", "esc", "tab"].map((name) => {
      const key = document.createElement("button");
      key.textContent = name;
      row.appendChild(key);
      return key;
    });
    document.body.appendChild(row);
    // The row is parent-sized: its client box is fixed for the whole test.
    Object.defineProperty(row, "clientWidth", { value: 390 });
    let content = 390;
    Object.defineProperty(row, "scrollWidth", { get: () => content });

    const ref = { current: row };
    const { result } = renderHook(() => useOverflowEdges(ref));
    expect(result.current).toBe("none");
    // EVERY key is watched, not only the row and not only the first — the last
    // key is the one whose width decides where the end of the row sits.
    for (const key of keys) expect(targets).toContain(key);
    expect(targets).toContain(row);

    content = 900;
    act(() => fire());
    expect(result.current).toBe("end");
    row.remove();
  });
});

describe("TerminalKeyBar", () => {
  it("shown for an active terminal tab in compact only; Ctrl then c sends \\x03 via pty_write", async () => {
    const leafId = await liveLeaf();
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const tabs = tabsFor(leafId);
    const view = render(
      <ActiveTerminalKeyBar tabs={tabs} activeId={1} compact={false} />,
    );
    expect(screen.queryByRole("toolbar")).toBeNull();
    view.rerender(<ActiveTerminalKeyBar tabs={tabs} activeId={2} compact />);
    expect(screen.queryByRole("toolbar")).toBeNull();
    view.rerender(<ActiveTerminalKeyBar tabs={tabs} activeId={1} compact />);
    expect(screen.getByRole("toolbar", { name: "Terminal keys" })).toBeTruthy();

    const ctrl = screen.getByRole("button", { name: "Ctrl" });
    fireEvent.click(ctrl);
    expect(ctrl.getAttribute("aria-pressed")).toBe("true");
    expect(ctrl.dataset.state).toBe("once");
    // The soft keyboard's letter arrives through xterm's onData, not the bar.
    act(() => typed(leafId, "c"));
    expect(writes).toEqual(["\x03"]);
    expect(ctrl.getAttribute("aria-pressed")).toBe("false");
    act(() => typed(leafId, "c"));
    expect(writes).toEqual(["\x03", "c"]);
  });

  it("long-press locks Ctrl across keys until tapped off", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    vi.useFakeTimers();
    const ctrl = screen.getByRole("button", { name: "Ctrl" });
    fireEvent.pointerDown(ctrl);
    act(() => {
      vi.advanceTimersByTime(500);
    });
    fireEvent.pointerUp(ctrl);
    fireEvent.click(ctrl);
    expect(ctrl.dataset.state).toBe("locked");
    expect(ctrl.getAttribute("aria-pressed")).toBe("true");
    act(() => typed(leafId, "c"));
    act(() => typed(leafId, "d"));
    fireEvent.click(screen.getByRole("button", { name: "Up" }));
    expect(writes).toEqual(["\x03", "\x04", "\x1b[1;5A"]);
    expect(ctrl.dataset.state).toBe("locked");
    fireEvent.click(ctrl);
    expect(ctrl.dataset.state).toBe("off");
    act(() => typed(leafId, "e"));
    expect(writes[writes.length - 1]).toBe("e");
  });

  it("compose_send_pastes_then_presses_return", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const term = pool.state.bound.get(leafId)?.term as FakeTerm;
    term.modes.bracketedPasteMode = true;
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    fireEvent.change(box, { target: { value: "fix the bug\nthen test" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(writes).toEqual(["\x1b[200~fix the bug\rthen test\x1b[201~\r"]);
    expect(screen.queryByRole("textbox", { name: "Compose" })).toBeNull();
  });

  it("compose_insert_pastes_without_return", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    fireEvent.change(box, { target: { value: "git status" } });
    fireEvent.click(screen.getByRole("button", { name: "Insert" }));
    expect(writes).toEqual(["git status"]);
    expect(screen.queryByRole("textbox", { name: "Compose" })).toBeNull();
  });

  it("compose_field_types_commands_verbatim", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    expect(box.getAttribute("autocorrect")).toBe("off");
    expect(box.getAttribute("autocapitalize")).toBe("off");
    expect(box.getAttribute("spellcheck")).toBe("false");
  });

  it("arrow repeats while held: first at 0.5 s, then every 0.1 s", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    vi.useFakeTimers();
    const up = screen.getByRole("button", { name: "Up" });
    fireEvent.pointerDown(up);
    expect(writes).toEqual(["\x1b[A"]);
    act(() => {
      vi.advanceTimersByTime(499);
    });
    expect(writes).toHaveLength(1);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(writes).toHaveLength(2);
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(writes).toHaveLength(4);
    fireEvent.pointerUp(up);
    // The click that ends the press must not add a key the hold already sent.
    fireEvent.click(up);
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(writes).toHaveLength(4);
  });
});

describe("key bar is decided by the build, never the window width", () => {
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  });

  async function atPhoneWidth() {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query.includes("max-width"),
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }));
    const leafId = await liveLeaf();
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const { useCompactLayout } = await import("@/app/WorkspaceLayout");
    function Surface() {
      const compact = useCompactLayout();
      return (
        <ActiveTerminalKeyBar
          tabs={tabsFor(leafId)}
          activeId={1}
          compact={compact}
        />
      );
    }
    render(<Surface />);
  }

  it("desktop build at 400px renders no key bar", async () => {
    await atPhoneWidth();
    expect(screen.queryByRole("toolbar", { name: "Terminal keys" })).toBeNull();
  });

  it("mobile build at 400px renders the key bar", async () => {
    vi.stubEnv("MODE", "mobile");
    await atPhoneWidth();
    expect(screen.getByRole("toolbar", { name: "Terminal keys" })).toBeTruthy();
  });
});
