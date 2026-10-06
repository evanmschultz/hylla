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
    // Rows back through the history; 0 is the newest.
    scrolledBack: 0,
    scrollToBottom() {
      this.scrolledBack = 0;
    },
    buffer: {
      active: { cursorX: 0, cursorY: 0 },
      onBufferChange: () => ({ dispose: () => {} }),
    },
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
  pool.term.scrolledBack = 0;
  // The whole object: a case may have put a cell that follows the font here.
  pool.term._core._renderService.dimensions.css = {
    cell: { width: 8.4, height: 17.5 },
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
    // Drawn at the reader's font from the start: a screen counted at another
    // font is counted once more at this one, which is not the echo.
    // A hook left mounted on the same terminal would set its font too.
    cleanup();
    pool.term.options.fontSize = 13;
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
   * A view whose box the test moves, as a turn or a keyboard moves it.
   */
  function movable(width: number, height: number) {
    // A renderer's cell scales with the font it draws at, so a row stays
    // 16.25 px of screen at the reader's 13 px whatever the grid is drawn at.
    const dims = pool.term._core._renderService.dimensions;
    dims.css = {
      get cell() {
        const font = pool.term.options.fontSize;
        return { width: 0.6 * font, height: 1.25 * font };
      },
    };
    const box = { width, height };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    const move = async (to: Partial<typeof box>) => {
      Object.assign(box, to);
      for (const fn of [...pool.resized]) fn();
      await frame();
      await settled();
    };
    return { el, move };
  }

  /** The window as iOS reports it: the keyboard shortens only the visual part. */
  function screenOf(width: number, height: number, keyboard: number) {
    const was = {
      w: Object.getOwnPropertyDescriptor(window, "innerWidth"),
      h: Object.getOwnPropertyDescriptor(window, "innerHeight"),
      vv: Object.getOwnPropertyDescriptor(window, "visualViewport"),
    };
    const set = (key: string, value: unknown) =>
      Object.defineProperty(window, key, { configurable: true, value });
    set("innerWidth", width);
    set("innerHeight", height);
    set("visualViewport", { height: height - keyboard, offsetTop: 0 });
    return () => {
      for (const [key, d] of [
        ["innerWidth", was.w],
        ["innerHeight", was.h],
        ["visualViewport", was.vv],
      ] as const) {
        if (d) Object.defineProperty(window, key, d);
        else delete (window as unknown as Record<string, unknown>)[key];
      }
    };
  }

  const lastRows = (leaf: number) =>
    said.screens.filter(([l]) => l === leaf).pop()?.[2];

  /**
   * Turned with the keyboard up, the phone has no resting height for the new
   * way round yet. The old one is the other orientation's, and the strip the
   * keyboard leaves is not the screen: measured on a phone, that strip was
   * said as five rows, and a prompt box does not fit in five. The screen is
   * the strip and what the keyboard covers.
   */
  it("a rotation with the keyboard up says the screen, not the strip the keyboard leaves", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { el, move } = movable(390, 700);
    renderHook(() => useMirrorFit(10, true, { current: el }));
    await frame();
    const root = document.documentElement;
    // Sideways: 390 px tall, 240 of them under the keyboard.
    const restore = screenOf(844, 390, 240);

    try {
      root.dataset.keyboard = "open";
      await move({ width: 844, height: 114 });
    } finally {
      delete root.dataset.keyboard;
      restore();
    }

    // 114 px is seven rows and the old 700 forty-three; 114 + 240 is these.
    expect(lastRows(10)).toBe(21);
    expect(distinct(10)).toHaveLength(2);
  });

  /**
   * Turned back with the keyboard still up, the height this way round was
   * measured before the first turn, so nothing is guessed and the desktop is
   * told the screen it was told then.
   */
  it("a turn back with the keyboard up says the height measured that way round", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { el, move } = movable(390, 700);
    renderHook(() => useMirrorFit(17, true, { current: el }));
    await frame();
    const upright = lastRows(17);
    const root = document.documentElement;

    try {
      await move({ width: 844, height: 300 });
      root.dataset.keyboard = "open";
      await move({ width: 844, height: 114 });
      await move({ width: 390, height: 380 });
    } finally {
      delete root.dataset.keyboard;
    }

    expect(lastRows(17)).toBe(upright);
    expect(distinct(17)).toHaveLength(2);
  });

  /**
   * A full-screen program anchors its prompt to the last row and its newest
   * output to the first. Drawn for the rows the keyboard covers too, the rows
   * left on screen were the empty ones between: early in a session the reply
   * just written was out of view. It is drawn for the rows that show, and for
   * the whole screen again once the keyboard goes.
   */
  it("a full-screen program is drawn for the rows the keyboard leaves", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { el, move } = movable(390, 700);
    renderHook(() => useMirrorFit(18, true, { current: el }));
    await frame();
    const whole = lastRows(18);
    const active = pool.term.buffer.active as { type?: string };
    const root = document.documentElement;

    try {
      active.type = "alternate";
      root.dataset.keyboard = "open";
      await move({ height: 380 });
      // 380 px at 16.25 px a row.
      expect(lastRows(18)).toBe(23);

      // The keys sheet stands in for the keyboard and is taller than it.
      delete root.dataset.keyboard;
      root.dataset.terminalKeys = "open";
      await move({ height: 200 });
      expect(lastRows(18)).toBe(23);

      delete root.dataset.terminalKeys;
      await move({ height: 700 });
      expect(lastRows(18)).toBe(whole);
    } finally {
      delete active.type;
      delete root.dataset.keyboard;
      delete root.dataset.terminalKeys;
    }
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

    // A reader's scroll comes with a gesture: a wheel, or a finger moving.
    fireEvent.wheel(el);
    el.scrollTop = 0;
    pool.term.buffer.active.cursorY = 56;
    await cursorMoves();

    expect(el.scrollTop).toBe(0);
  });

  /**
   * With the keyboard up a shell's grid is taller than the view, so a drag
   * moves the view before it reaches the history. A slow finger moves it a few
   * px between two frames: still within a row of the pin, where the view
   * counted as following and was put back on every frame. The drag moved
   * nothing and never reached the history; only a fast flick broke free.
   * Driven through the pane's own drag (`trackTouchScroll`), bound to the same
   * view as the pane binds it.
   */
  describe("under a finger", () => {
    const finger = (y: number) => ({ touches: [{ clientX: 200, clientY: y }] });

    async function pinnedView(leaf: number) {
      const { useMirrorFit } = await import("./mirrorFit");
      const { trackTouchScroll } = await import("./touchScroll");
      // A grid many rows taller than the view, as a keyboard leaves it.
      pool.term.rows = 120;
      pool.term.buffer.active.cursorY = 115;
      const { el, box } = scroller(390, 700);
      box.reach = 10_000;
      let back: boolean | null = null;
      renderHook(() =>
        useMirrorFit(leaf, true, { current: el }, "mirror", undefined, (b) => {
          back = b;
        }),
      );
      const off = trackTouchScroll(el, {
        scroller: () => el,
        term: () => pool.term as never,
        rowHeight: () => 1.25 * pool.term.options.fontSize,
      });
      await frame();
      const pin = await pinFor(115, 700);
      expect(pin).toBeGreaterThan(400);
      expect(el.scrollTop).toBe(pin);
      return { el, pin, off, back: () => back };
    }

    /** A finger held still before it lifts, so the lift starts no glide. */
    async function rest(el: HTMLElement, y: number) {
      for (let i = 0; i < 16; i += 1) fireEvent.touchMove(el, finger(y));
      await frame();
    }

    it("a slow drag up from the prompt moves the view and is not put back", async () => {
      const { el, pin, off } = await pinnedView(19);
      const row = 1.25 * pool.term.options.fontSize;

      fireEvent.touchStart(el, finger(100));
      let y = 100;
      for (let step = 0; step < 40; step += 1) {
        // Well under a row between two frames.
        y += 4;
        expect(4).toBeLessThan(row / 2);
        fireEvent.touchMove(el, finger(y));
        await frame();
      }
      expect(el.scrollTop).toBe(pin - (y - 100));

      await rest(el, y);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      // Rows above the prompt: the reader's place, kept after the lift.
      expect(el.scrollTop).toBe(pin - (y - 100));
      off();
    });

    it("let go within a row of the prompt, the view follows again", async () => {
      const { el, pin, off } = await pinnedView(20);
      const row = 1.25 * pool.term.options.fontSize;

      fireEvent.touchStart(el, finger(100));
      fireEvent.touchMove(el, finger(112));
      await frame();
      expect(12).toBeLessThan(row);
      expect(el.scrollTop).toBe(pin - 12);

      await rest(el, 112);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      expect(el.scrollTop).toBe(pin);
      off();
    });

    /**
     * Seen on a simulator: the phone shows part of a taller desktop screen, so
     * a drag back first moves this view, and the terminal's own history has
     * not moved at all. The rows shown were not the live ones, yet the cover
     * over them came back whole, as if the reader were at the bottom.
     */
    it("says the view is back while the reader has it above the prompt", async () => {
      const { el, pin, off, back } = await pinnedView(29);
      expect(back(), "pinned to the prompt").toBe(false);

      fireEvent.touchStart(el, finger(100));
      fireEvent.touchMove(el, finger(300));
      await frame();
      await rest(el, 300);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      expect(el.scrollTop).toBe(pin - 200);
      expect(pool.term.scrolledBack, "the history itself").toBe(0);
      expect(back(), "left above the prompt").toBe(true);

      // Back down to the prompt: following it, so live again.
      fireEvent.touchStart(el, finger(300));
      fireEvent.touchMove(el, finger(100));
      await frame();
      await rest(el, 100);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      expect(el.scrollTop).toBe(pin);
      expect(back(), "at the prompt again").toBe(false);
      off();
    });

    it("is live again when typing brings the view back to the line", async () => {
      const { noteTypedInto } = await import("./mirrorFit");
      const { el, off, back } = await pinnedView(30);
      fireEvent.touchStart(el, finger(100));
      fireEvent.touchMove(el, finger(300));
      await frame();
      await rest(el, 300);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      expect(back()).toBe(true);

      noteTypedInto(30);
      await frame();
      expect(back()).toBe(false);
      off();
    });

    /**
     * A flick keeps the view moving after the finger lifts, with no touch to
     * say so. Carried back down past the prompt it came to rest on the empty
     * rows under it. A move with no finger behind it is looked at too, and
     * one that reaches the prompt is held there.
     */
    it("a glide carried down past the prompt is held at the prompt", async () => {
      const { el, pin, off } = await pinnedView(25);
      // Up into the history, and let go there: the reader's place.
      fireEvent.touchStart(el, finger(100));
      fireEvent.touchMove(el, finger(300));
      await frame();
      await rest(el, 300);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      expect(el.scrollTop).toBe(pin - 200);

      // The glide, as the browser reports it: a scroll, and no touch.
      el.scrollTop = pin - 80;
      fireEvent.scroll(el);
      await frame();
      expect(el.scrollTop).toBe(pin - 80);
      el.scrollTop = pin + 300;
      fireEvent.scroll(el);
      await frame();
      expect(el.scrollTop).toBe(pin);
      off();
    });

    /**
     * Seen on a simulator with the keyboard up: dragged back into the history,
     * then typing and Enter put the grid back on its newest rows but left the
     * view where the drag had taken it, the typed line and its output some
     * eight rows down behind the keyboard.
     */
    describe("typing after a drag back into the history", () => {
      async function draggedBack(leaf: number) {
        const view = await pinnedView(leaf);
        fireEvent.touchStart(view.el, finger(100));
        fireEvent.touchMove(view.el, finger(300));
        await frame();
        await rest(view.el, 300);
        fireEvent.touchEnd(view.el, { touches: [] });
        await frame();
        pool.term.scrolledBack = 40;
        expect(view.el.scrollTop).toBe(view.pin - 200);
        return view;
      }

      it("a key typed in the grid brings the view back to the line", async () => {
        const { el, pin, off } = await draggedBack(26);
        fireEvent.keyDown(el.appendChild(document.createElement("textarea")), {
          key: "Enter",
        });
        await frame();
        expect(el.scrollTop).toBe(pin);
        expect(pool.term.scrolledBack).toBe(0);
        off();
      });

      it("a key sent from the keys bar brings the view back to the line", async () => {
        const { noteTypedInto } = await import("./mirrorFit");
        const { el, pin, off } = await draggedBack(27);
        noteTypedInto(27);
        await frame();
        expect(el.scrollTop).toBe(pin);
        expect(pool.term.scrolledBack).toBe(0);
        off();
      });

      it("another terminal's keys leave this view where the reader put it", async () => {
        const { noteTypedInto } = await import("./mirrorFit");
        const { el, pin, off } = await draggedBack(28);
        noteTypedInto(99);
        await frame();
        expect(el.scrollTop).toBe(pin - 200);
        expect(pool.term.scrolledBack).toBe(40);
        off();
      });
    });
  });

  /**
   * Between two sizes the view is, for a frame, taller than the grid, and the
   * browser moves its scroll offset to fit. No finger did that. Read as the
   * reader looking back, it stopped the view following for good: the keys
   * sheet opened over a terminal showing its top rows, the prompt out of view.
   */
  it("keeps following when the browser, not the reader, moved the view", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.rows = 60;
    pool.term.buffer.active.cursorY = 55;
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(14, true, { current: el }));
    await frame();
    const pin = await pinFor(55, 700);
    expect(el.scrollTop).toBe(pin);

    el.scrollTop = 0;
    await cursorMoves();

    expect(el.scrollTop).toBe(pin);
  });

  /**
   * The computer's grid is wider than the phone, so the view pans. One long
   * line took it right; the short lines after it then showed only their blank
   * ends with the cursor at the view's left edge, for as long as nothing wide
   * was printed again: output arriving every second on a screen that looked
   * dead. Seen on a simulator as a full-screen program's first rows missing.
   */
  it("pans back to the left edge once the cursor fits there, and leaves a reader's pan alone", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 145;
    pool.term.rows = 55;
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    Object.defineProperty(el, "scrollLeft", { value: 0, writable: true });
    renderHook(() => useMirrorFit(16, true, { current: el }));
    await frame();
    const col = 0.6 * pool.term.options.fontSize;
    expect(145 * col).toBeGreaterThan(390);

    // A long command line: the cursor is far past the right edge.
    pool.term.buffer.active.cursorX = 140;
    await cursorMoves();
    expect(el.scrollLeft).toBeCloseTo(141 * col - 390);

    // Then a short line. The whole of it must be on screen again.
    pool.term.buffer.active.cursorX = 24;
    await cursorMoves();
    expect(el.scrollLeft).toBe(0);

    // A reader who drags the view sideways keeps it there.
    fireEvent.touchMove(el);
    el.scrollLeft = 120;
    pool.term.buffer.active.cursorX = 30;
    await cursorMoves();
    expect(el.scrollLeft).toBe(120);

    // And gets the following pan back by returning to the left edge.
    fireEvent.touchMove(el);
    el.scrollLeft = 0;
    pool.term.buffer.active.cursorX = 140;
    await cursorMoves();
    pool.term.buffer.active.cursorX = 24;
    await cursorMoves();
    expect(el.scrollLeft).toBe(0);
    pool.term.buffer.active.cursorX = 0;
  });

  /**
   * With the keyboard up the view is pinned by its bottom edge and holds a
   * row and a part: the part showed at the top as a line of text cut in half.
   */
  it("clips the part-row at the top while it follows, and not for a reader", async () => {
    const { useMirrorFit, ROW_CUT_VAR } = await import("./mirrorFit");
    pool.term.rows = 60;
    pool.term.buffer.active.cursorY = 55;
    const { el, box } = scroller(390, 300);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(16, true, { current: el }));
    await frame();

    const row = 1.25 * pool.term.options.fontSize;
    const over = el.scrollTop % row;
    expect(over).toBeGreaterThan(1);
    expect(
      Number.parseFloat(el.style.getPropertyValue(ROW_CUT_VAR)),
    ).toBeCloseTo(row - over, 3);

    fireEvent.wheel(el);
    el.scrollTop = 7;
    await cursorMoves();
    expect(el.style.getPropertyValue(ROW_CUT_VAR)).toBe("0px");
  });

  /**
   * A full-screen program draws below its cursor: Claude Code keeps two status
   * lines under the line being typed. Pinned to the cursor row alone, the view
   * cut them off and the box's bottom edge with them.
   */
  it("shows the rows a program keeps under its cursor", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { pinScrollTop } = await import("@/mobile/gridFit");
    pool.term.rows = 60;
    pool.term.buffer.active.cursorY = 55;
    const active = pool.term.buffer.active as typeof pool.term.buffer.active & {
      baseY?: number;
      getLine?: (y: number) => { translateToString: () => string };
    };
    active.baseY = 0;
    // Two status lines under the prompt's own box edge, then an empty row.
    active.getLine = (y) => ({
      translateToString: () => (y <= 58 ? "x" : ""),
    });
    const { el, box } = scroller(390, 300);
    box.reach = 10_000;
    try {
      renderHook(() => useMirrorFit(15, true, { current: el }));
      await frame();

      const row = 1.25 * pool.term.options.fontSize;
      expect(el.scrollTop).toBe(pinScrollTop(58, row, 60 * row, 300));
      expect(el.scrollTop).toBeGreaterThan(await pinFor(55, 300));
    } finally {
      delete active.baseY;
      delete active.getLine;
    }
  });
});

describe("useMirrorFit font", () => {
  const core = pool.term._core as typeof pool.term._core & {
    _charSizeService?: { width: number; height: number };
  };
  const dims = core._renderService.dimensions;
  const DPR = 3;
  /** What 1 px of font is worth in glyph advance and line, before any snap. */
  const GLYPH = { advance: 0.6, line: 1.4 };

  beforeEach(() => {
    cleanup();
    const font = () => pool.term.options.fontSize;
    // The renderer as xterm's WebGL one snaps it: the advance down to a
    // device pixel, the line up to one.
    dims.css = {
      get cell() {
        return {
          width: Math.floor(GLYPH.advance * font() * DPR) / DPR,
          height: Math.ceil(GLYPH.line * font() * DPR) / DPR,
        };
      },
    };
    core._charSizeService = {
      get width() {
        return GLYPH.advance * font();
      },
      get height() {
        return GLYPH.line * font();
      },
    };
  });
  afterEach(() => {
    cleanup();
    dims.css = { cell: { width: 8.4, height: 17.5 } };
    delete core._charSizeService;
  });

  const keystroke = async () => {
    pool.term.buffer.active.cursorX += 1;
    for (const fn of [...pool.moved]) fn();
    await frame();
  };

  /**
   * Measured on a phone at 3x: a 45-column grid in 378 px went 14, 14.1, 14.2,
   * 14.3, 14.4, 14.5 — one tenth per key typed — then overflowed and snapped
   * back to 14, and the view jumped 19 px each time round. The font was chosen
   * from the cell as drawn, which the renderer had snapped to device pixels at
   * the font before.
   */
  it("holds one font through keystrokes while the drawn cell snaps to device pixels", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 45;
    pool.term.rows = 20;
    renderHook(() => useMirrorFit(21, true, { current: view(378, 512) }));
    await frame();
    await keystroke();
    const drawn = pool.term.options.fontSize;

    const seen = new Set<number>();
    for (let i = 0; i < 12; i++) {
      await keystroke();
      seen.add(pool.term.options.fontSize);
    }

    expect([...seen]).toEqual([drawn]);
    // And the grid it holds fits the screen it was fitted to.
    expect(dims.css.cell.width * 45).toBeLessThanOrEqual(378);
  });

  /**
   * A font that fills the width exactly sits on a tenth's edge: the glyph
   * measures a hair wider on one frame than the next, and the fit lands a
   * tenth lower, then back. Each flip redraws the whole grid mid-sentence.
   */
  it("holds one font while the glyph measures a hair either side of a tenth", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 45;
    pool.term.rows = 20;
    // 45 columns at 0.6 px a px of font fill 378 px at exactly 14.
    renderHook(() => useMirrorFit(24, true, { current: view(378, 512) }));
    await frame();
    const drawn = pool.term.options.fontSize;
    expect(drawn).toBe(14);

    const seen = new Set<number>();
    try {
      for (let i = 0; i < 8; i++) {
        GLYPH.advance = i % 2 === 0 ? 0.6004 : 0.6;
        await keystroke();
        seen.add(pool.term.options.fontSize);
      }
    } finally {
      GLYPH.advance = 0.6;
    }

    expect([...seen]).toEqual([drawn]);
  });

  /**
   * A terminal this phone controls has the grid this screen asked for, counted
   * at the reader's font. Fitting that grid again from a measured cell lands a
   * tenth or two under, and the whole grid draws narrower than the screen.
   */
  it("draws this screen's own grid at the reader's font exactly", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    renderHook(() => useMirrorFit(22, true, { current: view(378, 512) }));
    await frame();
    const [, cols, rows] = said.screens[said.screens.length - 1];

    pool.term.cols = cols;
    pool.term.rows = rows;
    for (const fn of [...pool.resized]) fn();
    await frame();
    await keystroke();

    expect(pool.term.options.fontSize).toBe(13);
  });

  /**
   * Measured on a simulator: a mirror taken from the computer showed about
   * one blank row under its last line. The screen was counted while the
   * computer's wide grid was drawn at a small font, from the glyph measured
   * at that font, and font metrics are whole pixels: the row it implied at
   * the reader's font was not the row drawn there. The screen is counted
   * again from a cell measured at the reader's font, and holds after that.
   */
  it("counts the screen from the cell at the reader's font once it is drawn there", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const font = () => pool.term.options.fontSize;
    // Line metrics rounded to a whole pixel, as the browser rounds them.
    core._charSizeService = {
      get width() {
        return GLYPH.advance * font();
      },
      get height() {
        return Math.round(1.42 * font());
      },
    };
    pool.term.cols = 136;
    pool.term.rows = 55;
    const H = 588;
    renderHook(() => useMirrorFit(26, true, { current: view(378, H) }));
    await frame();
    expect(font()).not.toBe(13);

    // The computer resizes to every screen said; the phone has control.
    const take = async () => {
      const [, cols, rows] = said.screens[said.screens.length - 1];
      pool.term.cols = cols;
      pool.term.rows = rows;
      for (const fn of [...pool.resized]) fn();
      await frame();
      await keystroke();
    };
    await take();
    await take();
    for (let i = 0; i < 6; i++) await keystroke();

    const row = dims.css.cell.height;
    expect(font()).toBe(13);
    expect(pool.term.rows * row).toBeLessThanOrEqual(H);
    expect((pool.term.rows + 1) * row).toBeGreaterThan(H);
    expect(distinct(26).length).toBeLessThanOrEqual(2);
  });

  // 150% text is a reader's font above the cap that keeps a small desktop
  // grid from drawing as billboard text; their own grid was counted at it.
  it("draws this screen's own grid at a reader's font above the cap", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    setPrefs({ terminalFontSize: 21, phoneTerminalFontSize: 21 });
    renderHook(() => useMirrorFit(23, true, { current: view(378, 512) }));
    await frame();
    const [, cols, rows] = said.screens[said.screens.length - 1];

    pool.term.cols = cols;
    pool.term.rows = rows;
    for (const fn of [...pool.resized]) fn();
    await frame();

    expect(pool.term.options.fontSize).toBe(21);
  });
});

describe("useMirrorFit keys sheet", () => {
  /**
   * The sheet takes the bottom of the screen as the keyboard does. Read as the
   * screen itself shrinking, opening it to send one key resized the terminal
   * under the program the key was for.
   */
  it("the keys sheet taking height tells the desktop nothing new", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const box = { width: 390, height: 700 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    renderHook(() => useMirrorFit(31, true, { current: el }));
    await frame();
    const root = document.documentElement;

    try {
      root.dataset.terminalKeys = "open";
      box.height = 260;
      for (const fn of [...pool.resized]) fn();
      await frame();
      await settled();
    } finally {
      delete root.dataset.terminalKeys;
    }

    expect(said.screens.filter(([l]) => l === 31)).toHaveLength(1);
  });
});

/**
 * DL-458: the keyboard rising slides the terminal's picture up by the
 * keyboard's height. The lines at the bottom of the screen stay the bottom
 * lines, now just above it; nothing is resized.
 *
 * Measured on a simulator: a 25-row grid in a 570 px view, the keyboard taking
 * it to 346. The view stayed where it was and the prompt went under the keys.
 */
describe("useMirrorFit keyboard up", () => {
  const dims = pool.term._core._renderService.dimensions;
  const active = pool.term.buffer.active as typeof pool.term.buffer.active & {
    baseY?: number;
    getLine?: (y: number) => { translateToString: () => string };
  };
  const root = document.documentElement;

  beforeEach(() => {
    cleanup();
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
    delete active.baseY;
    delete active.getLine;
    delete root.dataset.keyboard;
  });

  /** A view whose height the test moves, scrolled as freely as its content. */
  function pane(width: number, height: number) {
    const box = { height, top: 0 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { value: width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    Object.defineProperty(el, "scrollTop", {
      get: () => box.top,
      set: (v: number) => {
        box.top = Math.max(0, v);
      },
    });
    document.body.append(el);
    return { el, box };
  }

  /**
   * A view that scrolls as a browser's does over the phone's own grid box:
   * never above its top, never past where the box or the grid ends.
   */
  function heldPane(width: number, rest: number) {
    const box = { height: rest, top: 0 };
    const el = document.createElement("div");
    const reach = () =>
      Math.max(
        0,
        Math.max(
          pool.term.rows * 1.25 * pool.term.options.fontSize,
          Number.parseFloat(el.style.getPropertyValue("--phone-rest-height")) ||
            0,
          box.height,
        ) - box.height,
      );
    Object.defineProperty(el, "clientWidth", { value: width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    Object.defineProperty(el, "scrollTop", {
      get: () => Math.min(box.top, reach()),
      set: (v: number) => {
        box.top = Math.max(0, Math.min(reach(), v));
      },
    });
    document.body.append(el);
    return { el, box };
  }

  /** The keyboard, or what stands on it, leaving `height` of the view. */
  async function keyboardTo(height: number, box: { height: number }) {
    root.dataset.keyboard = "open";
    box.height = height;
    for (const fn of [...pool.moved]) fn();
    await frame();
  }

  /** The keyboard going away, and the frames after it settles. */
  async function keyboardDown(height: number, box: { height: number }) {
    delete root.dataset.keyboard;
    box.height = height;
    for (const fn of [...pool.moved]) fn();
    await frame();
    // Output, a blink, the browser's own scroll event: frames go on.
    for (const fn of [...pool.moved]) fn();
    await frame();
  }

  /**
   * Measured on a simulator: reading the history of a phone terminal, each
   * keyboard down and up moved the view about twelve rows toward the prompt.
   * With the keyboard down the view cannot go above its top, so it kept the
   * top line; with it up again it slid by the whole keyboard and kept the
   * bottom line. The reader's place must be where it was, every cycle.
   */
  it("keeps a reader's place through any number of keyboard cycles", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 43;
    pool.term.rows = 35;
    pool.term.options.fontSize = 13;
    active.cursorY = 34;
    const { el, box } = heldPane(378, 570);
    renderHook(() => useMirrorFit(44, true, { current: el }, "own"));
    await frame();

    await keyboardTo(346, box);
    expect(el.scrollTop).toBeGreaterThan(200);

    // A drag up past the pane's top and on into the history.
    fireEvent.touchMove(el);
    el.scrollTop = 0;
    await frame();
    fireEvent.touchEnd(el);
    await frame();
    const reading = el.scrollTop;
    expect(reading).toBe(0);

    for (let cycle = 0; cycle < 3; cycle += 1) {
      await keyboardDown(570, box);
      expect(el.scrollTop).toBe(0);
      await keyboardTo(346, box);
      expect(el.scrollTop).toBe(reading);
    }
  });

  /**
   * Measured on a simulator: a new terminal with two lines on it, and the
   * keyboard slid the empty rows under them up and the prompt off the top.
   * The view was blank but for the keys.
   */
  it("keeps the prompt on screen when only a few lines are written", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 43;
    pool.term.rows = 35;
    pool.term.options.fontSize = 13;
    active.cursorY = 2;
    active.baseY = 0;
    active.getLine = (y) => ({ translateToString: () => (y <= 2 ? "x" : "") });
    const { el, box } = heldPane(378, 570);
    renderHook(() => useMirrorFit(45, true, { current: el }, "own"));
    await frame();
    const row = 1.25 * 13;

    await keyboardTo(346, box);

    // Every written row, the prompt's with them, is inside the view.
    expect(el.scrollTop).toBeLessThanOrEqual(0);
    expect(3 * row).toBeLessThanOrEqual(bottomEdge(el));
  });

  /** Where the view's bottom edge sits in the grid's own px. */
  const bottomEdge = (el: HTMLElement) => el.scrollTop + el.clientHeight;

  // A full-screen program: the cursor near the top, its status line on the
  // grid's last row. Following the cursor left the status line under the keys.
  // The grid is shorter than the view: its last row sits right on the
  // keyboard, never above a band of empty rows.
  it("keeps a program's last rows above the keyboard and Compose", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 43;
    pool.term.rows = 25;
    active.cursorY = 5;
    active.baseY = 0;
    active.getLine = (y) => ({
      translateToString: () => (y <= 5 || y === 24 ? "x" : ""),
    });
    const { el, box } = pane(378, 570);
    renderHook(() => useMirrorFit(41, true, { current: el }));
    await frame();
    const row = 1.25 * pool.term.options.fontSize;
    // The whole grid shows with nothing over it.
    expect(25 * row).toBeLessThanOrEqual(570);
    const before = bottomEdge(el);
    expect(before).toBe(570);

    await keyboardTo(346, box);
    expect(bottomEdge(el)).toBeCloseTo(25 * row, 6);

    // Compose stands on the keyboard and takes more of the view.
    await keyboardTo(208, box);
    expect(bottomEdge(el)).toBeCloseTo(25 * row, 6);
    expect(pool.term.rows).toBe(25);
  });

  // A reader scrolled back keeps the lines they were reading at the bottom.
  it("slides a reader's own place up with the keyboard", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    pool.term.cols = 43;
    pool.term.rows = 60;
    active.cursorY = 59;
    const { el, box } = pane(378, 570);
    renderHook(() => useMirrorFit(42, true, { current: el }));
    await frame();

    fireEvent.wheel(el);
    el.scrollTop = 100;
    for (const fn of [...pool.moved]) fn();
    await frame();
    expect(el.scrollTop).toBe(100);

    await keyboardTo(346, box);
    expect(bottomEdge(el)).toBe(100 + 570);
  });

  /**
   * The phone's own terminal: its grid is the fit of its box, so it is held at
   * the height it has with nothing over it, and the view slides over that box.
   * Its font is the reader's, never refitted here.
   */
  it("holds the phone's own grid box and slides its view, font untouched", async () => {
    const mod = await import("./mirrorFit");
    pool.term.cols = 43;
    pool.term.rows = 28;
    pool.term.options.fontSize = 13;
    active.cursorY = 27;
    const { el, box } = pane(378, 570);
    renderHook(() => mod.useMirrorFit(43, true, { current: el }, "own"));
    await frame();
    expect(pool.term.options.fontSize).toBe(13);
    expect(el.style.getPropertyValue(mod.REST_HEIGHT_VAR)).toBe("570px");

    await keyboardTo(346, box);
    expect(el.style.getPropertyValue(mod.REST_HEIGHT_VAR)).toBe("570px");
    // The prompt's row, the grid's last, sits right on the keyboard.
    expect(bottomEdge(el)).toBe(28 * 1.25 * 13);
    expect(pool.term.options.fontSize).toBe(13);
    expect(said.screens.filter(([l]) => l === 43)).toHaveLength(0);
    // The pane's grid box reads the height held here.
    expect(mod.HELD_GRID_HEIGHT).toBe(
      `max(100%, var(${mod.REST_HEIGHT_VAR}, 0px))`,
    );
  });
});
