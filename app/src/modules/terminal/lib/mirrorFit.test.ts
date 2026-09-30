// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { act, cleanup, renderHook } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

const pool = vi.hoisted(() => {
  const resized = new Set<() => void>();
  const moved = new Set<() => void>();
  const term = {
    cols: 80,
    rows: 24,
    options: { fontSize: 14 } as { fontSize: number },
    buffer: { active: { cursorX: 0, cursorY: 0 } },
    onCursorMove: (fn: () => void) => {
      moved.add(fn);
      return { dispose: () => moved.delete(fn) };
    },
    onResize: (fn: () => void) => {
      resized.add(fn);
      return { dispose: () => resized.delete(fn) };
    },
    _core: {
      _renderService: {
        dimensions: { css: { cell: { width: 8.4, height: 17.5 } } },
      },
    },
  };
  return { term, resized, moved };
});

vi.mock("./rendererPool", () => ({
  getLiveSlotForLeaf: () => ({ term: pool.term }),
}));

const said = vi.hoisted(() => ({ screens: [] as [number, number, number][] }));

vi.mock("./useTerminalSession", () => ({
  reportRemoteScreen: (leafId: number, cols: number, rows: number) => {
    said.screens.push([leafId, cols, rows]);
  },
}));

const prefs = vi.hoisted(() => {
  // The terminal's own font, so each case below moves one setting of it.
  const base = {
    fontSize: 14,
    codeFontFamily: "",
    terminalFontOverride: true,
    terminalFontSize: 13,
    phoneTerminalFontSize: 13,
    terminalFontFamily: "",
    terminalFontWeight: "normal",
    terminalLetterSpacing: 0,
  };
  const listeners = new Set<
    (now: Record<string, unknown>, before: Record<string, unknown>) => void
  >();
  return { base, now: { ...base } as Record<string, unknown>, listeners };
});

/** A settings write, as the store makes one: subscribers hear it at once. */
function setPrefs(patch: Record<string, unknown>): void {
  const before = prefs.now;
  prefs.now = { ...before, ...patch };
  for (const fn of [...prefs.listeners]) fn(prefs.now, before);
}

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: {
    getState: () => prefs.now,
    subscribe: (
      fn: (
        now: Record<string, unknown>,
        before: Record<string, unknown>,
      ) => void,
    ) => {
      prefs.listeners.add(fn);
      return () => prefs.listeners.delete(fn);
    },
  },
}));

// jsdom ships none; the hook only needs it to exist.
class NoopResizeObserver {
  observe(): void {}
  disconnect(): void {}
  unobserve(): void {}
}
vi.stubGlobal("ResizeObserver", NoopResizeObserver);

// The first import transforms the settings graph; paid once here rather than
// inside whichever test happens to run first.
beforeAll(async () => {
  await import("./mirrorFit");
}, 60_000);

afterEach(() => {
  pool.term.options.fontSize = 14;
  pool.term.cols = 80;
  pool.term.rows = 24;
  pool.term.buffer.active.cursorY = 0;
  pool.term._core._renderService.dimensions.css.cell = {
    width: 8.4,
    height: 17.5,
  };
  said.screens.length = 0;
  prefs.now = { ...prefs.base };
});

const frame = () =>
  act(async () => {
    await new Promise((r) => requestAnimationFrame(() => r(null)));
  });

/** Past the wait a view's size must hold before it is said. */
const settled = () =>
  act(async () => {
    const { SCREEN_SETTLE_MS } = await import("./mirrorFit");
    await new Promise((r) => setTimeout(r, SCREEN_SETTLE_MS + 20));
    await new Promise((r) => requestAnimationFrame(() => r(null)));
  });

/** Every screen said for `leaf`, once each, in the order first said. */
const distinct = (leaf: number) => [
  ...new Set(
    said.screens.filter(([l]) => l === leaf).map(([, c, r]) => `${c}x${r}`),
  ),
];

const two = (gap: number) => [
  { clientX: 0, clientY: 0 },
  { clientX: gap, clientY: 0 },
];

/** jsdom lays nothing out, so the view reports its box itself. */
function view(width: number, height: number): HTMLDivElement {
  const el = document.createElement("div");
  Object.defineProperty(el, "clientWidth", { value: width });
  Object.defineProperty(el, "clientHeight", { value: height });
  document.body.append(el);
  return el;
}

async function mount() {
  const { useMirrorFit } = await import("./mirrorFit");
  const el = view(390, 700);
  const ref = { current: el };
  renderHook(() => useMirrorFit(1, true, ref));
  await act(async () => {
    await new Promise((r) => requestAnimationFrame(() => r(null)));
  });
  return el;
}

describe("useMirrorFit screen", () => {
  /**
   * The desktop resizes to this the moment the phone takes control, so it is
   * the phone's own screen at the reader's font — never the desktop's grid the
   * view happens to be drawing, which here is 80x24. Asserted against the
   * session call itself: a hook that measures a screen and tells nobody leaves
   * the phone taking control at the other device's size.
   */
  it("tells the session the grid this screen holds at the reader's font", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const ref = { current: view(400, 700) };
    renderHook(() => useMirrorFit(7, true, ref));
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });

    expect(said.screens[said.screens.length - 1]).toEqual([7, 51, 43]);
  });

  /**
   * Taking control resizes the terminal to this screen, the grid redraws at a
   * new font, and the renderer's cell rounds differently at that font. A screen
   * measured again from that cell differs by a column, and while this phone has
   * control every such echo resizes the PTY again: a storm, not one resize.
   */
  it("says one screen through the grid moving and the cell re-measuring", async () => {
    await mount();
    expect(distinct(1)).toHaveLength(1);
    const [cols, rows] = distinct(1)[0].split("x").map(Number);

    for (const cell of [
      { width: 8.0, height: 16.9 },
      { width: 8.7, height: 18.1 },
    ]) {
      pool.term.cols = cols;
      pool.term.rows = rows;
      pool.term._core._renderService.dimensions.css.cell = cell;
      for (const fn of [...pool.resized]) fn();
      await frame();
    }

    expect(distinct(1)).toHaveLength(1);
  });

  it("says the screen again when the view itself changes size", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const box = { width: 390, height: 700 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    renderHook(() => useMirrorFit(2, true, { current: el }));
    await frame();

    box.width = 844;
    box.height = 350;
    for (const fn of [...pool.resized]) fn();
    await frame();
    await settled();

    expect(distinct(2)).toHaveLength(2);
  });

  /**
   * A view that moves through several sizes on its way to one — a rotation, a
   * layout settling after control changes hands — would resize the PTY at
   * every step while this phone has control: the terminal visibly jumps. Only
   * the size it settles at is said.
   */
  it("says one screen for a view that moves through sizes to settle", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const box = { width: 390, height: 700 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    renderHook(() => useMirrorFit(8, true, { current: el }));
    await frame();

    for (const [width, height] of [
      [600, 500],
      [720, 420],
      [844, 350],
    ]) {
      box.width = width;
      box.height = height;
      for (const fn of [...pool.resized]) fn();
      await frame();
    }
    await settled();

    expect(said.screens.filter(([l]) => l === 8)).toHaveLength(2);
  });

  /**
   * The keyboard slides in over several frames, and until it has risen far
   * enough to read as a keyboard each frame looked like a new resting height:
   * a resize per frame, and the rows the phone asked for shrank with it. The
   * keyboard takes height only, so it changes nothing the desktop is told.
   */
  it("a keyboard sliding in tells the desktop nothing new", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const box = { width: 390, height: 700 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    renderHook(() => useMirrorFit(9, true, { current: el }));
    await frame();
    const root = document.documentElement;

    try {
      for (const [height, keyboard] of [
        [660, "closed"],
        [610, "closed"],
        [520, "open"],
        [400, "open"],
      ] as const) {
        box.height = height;
        root.dataset.keyboard = keyboard;
        for (const fn of [...pool.resized]) fn();
        await frame();
      }
      await settled();
    } finally {
      delete root.dataset.keyboard;
    }

    expect(said.screens.filter(([l]) => l === 9)).toHaveLength(1);
  });

  /**
   * A new font family or letter spacing changes how many columns this screen
   * holds at the same size and box. The desktop takes the screen said last the
   * moment this phone takes control, so a screen measured at the old face
   * leaves the take-over at a width this phone cannot show.
   */
  it("says the screen again when the reader's font face or spacing changes", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    renderHook(() => useMirrorFit(3, true, { current: view(390, 700) }));
    await frame();
    expect(distinct(3)).toHaveLength(1);

    for (const [pref, value, width] of [
      ["terminalFontFamily", "Wide Mono", 11.2],
      ["terminalLetterSpacing", 2, 13.5],
    ] as const) {
      prefs.now = { ...prefs.now, [pref]: value };
      const at = pool.term.options.fontSize;
      pool.term._core._renderService.dimensions.css.cell = {
        width: (width / 14) * at,
        height: (17.5 / 14) * at,
      };
      for (const fn of [...pool.resized]) fn();
      await frame();
    }

    expect(distinct(3)).toHaveLength(3);
  });

  /**
   * A mirrored grid is never refit, so a new face or spacing resizes nothing and
   * fires none of the grid's own events: the setting is the only signal there
   * is. Each change is said once, on the next frame.
   */
  it("re-measures on the setting itself, with no grid event to prompt it", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    renderHook(() => useMirrorFit(4, true, { current: view(390, 700) }));
    await frame();
    expect(distinct(4)).toHaveLength(1);

    for (const [pref, value, width] of [
      ["terminalFontFamily", "Wide Mono", 11.2],
      ["terminalLetterSpacing", 2, 13.5],
    ] as const) {
      const at = pool.term.options.fontSize;
      pool.term._core._renderService.dimensions.css.cell = {
        width: (width / 14) * at,
        height: (17.5 / 14) * at,
      };
      setPrefs({ [pref]: value });
      await frame();
    }

    expect(distinct(4)).toHaveLength(3);
    expect(said.screens.filter(([l]) => l === 4)).toHaveLength(3);
  });

  /**
   * With the override off, the General size and code font are the reader's
   * font: a General change must reach the phone's screen too, or the desktop
   * keeps a grid measured at the old size.
   */
  it("re-measures when the General font moves and the override is off", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    setPrefs({ terminalFontOverride: false });
    renderHook(() => useMirrorFit(6, true, { current: view(390, 700) }));
    await frame();
    expect(distinct(6)).toHaveLength(1);

    for (const [pref, value, width] of [
      ["fontSize", 18, 8.4],
      ["codeFontFamily", "Wide Mono", 11.2],
    ] as const) {
      const at = pool.term.options.fontSize;
      pool.term._core._renderService.dimensions.css.cell = {
        width: (width / 14) * at,
        height: (17.5 / 14) * at,
      };
      setPrefs({ [pref]: value });
      await frame();
    }
    expect(said.screens.filter(([l]) => l === 6)).toHaveLength(3);

    // The terminal's own settings count for nothing while it is off.
    setPrefs({ terminalFontFamily: "Other Mono", terminalFontSize: 22 });
    await frame();
    expect(said.screens.filter(([l]) => l === 6)).toHaveLength(3);
  });

  it("does not re-measure for a setting that leaves the cell alone", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    renderHook(() => useMirrorFit(5, true, { current: view(390, 700) }));
    await frame();
    pool.term._core._renderService.dimensions.css.cell = {
      width: 8.0,
      height: 16.9,
    };

    setPrefs({ terminalScrollback: 5000 });
    await frame();

    expect(distinct(5)).toHaveLength(1);
  });
});

describe("useMirrorFit pinch", () => {
  it("magnifies while the fingers are down and fits again on release", async () => {
    const el = await mount();
    const fitted = pool.term.options.fontSize;
    expect(fitted).toBeGreaterThan(0);

    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(200) });
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(pool.term.options.fontSize).toBeGreaterThan(fitted);

    fireEvent.touchEnd(el, { touches: [] });
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(pool.term.options.fontSize).toBe(fitted);
  });

  // The mirror re-measures its font from the scale, so pinching IN shows more
  // rows. That is why its floor is below 1 while the magnifier's is not.
  it("pinches out to show more of the desktop's grid", async () => {
    const el = await mount();
    const fitted = pool.term.options.fontSize;

    fireEvent.touchStart(el, { touches: two(200) });
    fireEvent.touchMove(el, { touches: two(100) });
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
    });
    expect(pool.term.options.fontSize).toBeLessThan(fitted);
  });
});

describe("useMirrorFit opens on the latest output", () => {
  const dims = pool.term._core._renderService.dimensions;
  beforeEach(() => {
    // Earlier specs leave their hooks mounted on the same terminal.
    cleanup();
    // A renderer's cell scales with the font it draws at.
    const font = () => pool.term.options.fontSize;
    dims.css = {
      get cell() {
        return { width: 0.6 * font(), height: 1.25 * font() };
      },
    };
  });
  afterEach(() => {
    cleanup();
    dims.css = { cell: { width: 8.4, height: 17.5 } };
  });

  /**
   * A view that scrolls as a browser's does: scrollTop is clamped to what the
   * content reaches now, and the content grows only once the grid has drawn.
   */
  function scroller(width: number, height: number) {
    const box = { reach: 0, top: 0 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { value: width });
    Object.defineProperty(el, "clientHeight", { value: height });
    Object.defineProperty(el, "scrollTop", {
      get: () => box.top,
      set: (v: number) => {
        box.top = Math.max(0, Math.min(box.reach, v));
      },
    });
    document.body.append(el);
    return { el, box };
  }

  const cursorMoves = async () => {
    for (const fn of [...pool.moved]) fn();
    await frame();
  };

  /** Where the pin puts the cursor row, at the font the hook chose. */
  async function pinFor(cursorRow: number, viewHeight: number) {
    const { pinScrollTop } = await import("@/mobile/gridFit");
    const row = 1.25 * pool.term.options.fontSize;
    return pinScrollTop(cursorRow, row, pool.term.rows * row, viewHeight);
  }

  // The desktop's grid arrives as one replay: the cursor goes from the top
  // row to the prompt many rows down between two frames.
  it("follows a replay that moves the cursor many rows at once", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.rows = 60;
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(11, true, { current: el }));
    await frame();
    expect(el.scrollTop).toBe(0);

    pool.term.buffer.active.cursorY = 55;
    await cursorMoves();

    const pin = await pinFor(55, 700);
    expect(pin).toBeGreaterThan(0);
    expect(el.scrollTop).toBe(pin);
  });

  // The first pin lands before the grid has grown, so the browser holds the
  // view at the top. That is the view not reaching, not the reader leaving.
  it("still reaches the prompt once the grid has grown under a clamped pin", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.rows = 60;
    pool.term.buffer.active.cursorY = 55;
    const { el, box } = scroller(390, 700);
    renderHook(() => useMirrorFit(12, true, { current: el }));
    await frame();
    expect(el.scrollTop).toBe(0);

    box.reach = 10_000;
    await cursorMoves();

    expect(el.scrollTop).toBe(await pinFor(55, 700));
  });

  it("does not drag back a reader who scrolled up", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.rows = 60;
    pool.term.buffer.active.cursorY = 55;
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(13, true, { current: el }));
    await frame();
    const pin = await pinFor(55, 700);
    expect(el.scrollTop).toBe(pin);

    el.scrollTop = 0;
    pool.term.buffer.active.cursorY = 56;
    await cursorMoves();

    expect(el.scrollTop).toBe(0);
  });
});
