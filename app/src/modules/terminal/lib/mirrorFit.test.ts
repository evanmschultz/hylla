// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { Terminal } from "@xterm/xterm";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  DesktopIpc,
  DesktopMirror,
  drawnWithWebgl,
  type IpcAnswer,
  installTerminalHost,
  layOutCells,
  parsed,
  remeasure,
  resized,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

/** The phone's own shell's output channel, once `pty_open` handed it over. */
let shellOutput: { onmessage: (m: ArrayBuffer) => void } | null = null;
/**
 * The desktop, across IPC: a phone's own shell opens as pty 900, and it knows
 * no installed font by the names these tests try.
 */
const desktop: IpcAnswer = (cmd, args) => {
  if (cmd === "installed_font_family") {
    throw { kind: "not_installed", family: (args as { name: string }).name };
  }
  if (cmd === "pty_open") {
    shellOutput = (args as { onData: typeof shellOutput }).onData;
    return 900;
  }
  return null;
};
const ipc = new DesktopIpc().install();
const mirror = new DesktopMirror(ipc, desktop);
installTerminalHost();

/** A face whose glyph is 0.6 px wide and 1.25 px tall per px of font. */
const SCALING = (font: number) => ({ width: 0.6 * font, height: 1.25 * font });
layOutCells(SCALING);
/** Device pixels fine enough that the renderer's cell is the glyph itself. */
const FINE = 1000;

const session = await import("./useTerminalSession");
const pool = await import("./rendererPool");
const { usePreferencesStore } = await import("@/modules/settings/preferences");

/** The reader's settings: the terminal's own font, at 13. */
const READER = {
  fontSize: 14,
  codeFontFamily: "",
  terminalFontOverride: true,
  terminalFontSize: 13,
  phoneTerminalFontSize: 13,
  terminalFontFamily: "",
  terminalFontWeight: "normal",
  terminalLetterSpacing: 0,
};

/** A settings write, as the store makes one: subscribers hear it at once. */
function setPrefs(patch: Record<string, unknown>): void {
  usePreferencesStore.setState(patch);
}

beforeAll(async () => {
  // The first import transforms the settings graph; paid once here rather than
  // inside whichever test happens to run first.
  await import("./mirrorFit");
}, 60_000);

beforeEach(() => {
  ipc.reset(ipc.answer);
  setPrefs(READER);
});

afterEach(async () => {
  cleanup();
  await frame();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  layOutCells(SCALING);
  setPrefs(READER);
  shellOutput = null;
  document.body.replaceChildren();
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

/** Every screen this phone told the desktop for `leaf`, in order. */
const screens = (leaf: number) =>
  ipc
    .argsOf("pty_resize")
    .map((a) => a as { id: number; cols: number; rows: number })
    .filter((a) => a.id === leaf)
    .map((a) => [leaf, a.cols, a.rows] as [number, number, number]);

/** Every screen said for `leaf`, once each, in the order first said. */
const distinct = (leaf: number) => [
  ...new Set(screens(leaf).map(([, c, r]) => `${c}x${r}`)),
];

const lastScreen = (leaf: number) => screens(leaf).pop() as number[];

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

/**
 * A leaf mirroring desktop session `leaf` through the phone's real session,
 * its grid `cols`x`rows` as the desktop sizes it, drawn by the app's renderer
 * at `dpr`. Writes reach it as the desktop's output.
 */
async function mirrored(
  leaf: number,
  { cols = 80, rows = 24, dpr = FINE } = {},
) {
  const connection = await mirror.connection();
  renderHook(() =>
    session.useTerminalSession({
      leafId: leaf,
      container: { current: document.createElement("div") },
      visible: true,
      remote: { connection, sessionId: leaf },
    }),
  );
  await waitFor(() => expect(pool.getSlotForLeaf(leaf)).not.toBeNull());
  await waitFor(() => expect(mirror.attaches()).toContain(leaf));
  const term = pool.getSlotForLeaf(leaf)?.term as Terminal;
  drawnWithWebgl(term, dpr);
  const grid = {
    term,
    /** The desktop resizing its terminal to `cols`x`rows`. */
    async sizeTo(c: number, r: number) {
      mirror.send({ kind: "size", cols: c, rows: r });
      await parsed(term);
    },
    /** The desktop's output, parsed. */
    async output(text: string) {
      mirror.send({ kind: "output", data: new TextEncoder().encode(text) });
      await parsed(term);
    },
  };
  await grid.sizeTo(cols, rows);
  return grid;
}

/** The phone's own terminal on `leaf`, fitted to `cols`x`rows` of its box. */
async function own(leaf: number, cols: number, rows: number) {
  renderHook(() =>
    session.useTerminalSession({
      leafId: leaf,
      container: { current: document.createElement("div") },
      visible: true,
    }),
  );
  await waitFor(() => expect(pool.getSlotForLeaf(leaf)).not.toBeNull());
  await waitFor(() => expect(shellOutput).not.toBeNull());
  const term = pool.getSlotForLeaf(leaf)?.term as Terminal;
  drawnWithWebgl(term, FINE);
  // The pool's fit of its box.
  term.resize(cols, rows);
  return {
    term,
    async output(text: string) {
      shellOutput?.onmessage(new TextEncoder().encode(text).buffer);
      await parsed(term);
    },
  };
}

/** The cursor to `row`, `col` (0-based), as a program moves it. */
const at = (row: number, col = 0) => `\x1b[${row + 1};${col + 1}H`;

/** `count` rows of text from the top, then the cursor to `row`. */
const written = (count: number, row: number) =>
  `${"x\r\n".repeat(count - 1)}x${at(row)}`;

/** The renderer's cell as the app draws it now. */
const cellOf = (term: Terminal) =>
  (
    term as unknown as {
      _core: {
        _renderService: {
          dimensions: { css: { cell: { width: number; height: number } } };
        };
      };
    }
  )._core._renderService.dimensions.css.cell;

async function mount(leaf = 1) {
  const { useMirrorFit } = await import("./mirrorFit");
  const grid = await mirrored(leaf);
  const el = view(390, 700);
  const ref = { current: el };
  renderHook(() => useMirrorFit(leaf, true, ref));
  await frame();
  return { el, term: grid.term };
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
    await mirrored(7);
    const ref = { current: view(400, 700) };
    renderHook(() => useMirrorFit(7, true, ref));
    await frame();

    expect(lastScreen(7)).toEqual([7, 51, 43]);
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
    const { useMirrorFit } = await import("./mirrorFit");
    const { term, sizeTo } = await mirrored(1);
    term.options.fontSize = 13;
    const el = view(390, 700);
    renderHook(() => useMirrorFit(1, true, { current: el }));
    await frame();
    expect(distinct(1)).toHaveLength(1);
    const [cols, rows] = distinct(1)[0].split("x").map(Number);

    for (const cell of [
      { width: 8.0, height: 16.9 },
      { width: 8.7, height: 18.1 },
    ]) {
      await sizeTo(cols, rows);
      layOutCells(cell);
      remeasure(term);
      resized(el);
      await frame();
    }

    expect(distinct(1)).toHaveLength(1);
  });

  it("says the screen again when the view itself changes size", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    await mirrored(2);
    const box = { width: 390, height: 700 };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    renderHook(() => useMirrorFit(2, true, { current: el }));
    await frame();

    box.width = 844;
    box.height = 350;
    resized(el);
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
    await mirrored(8);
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
      resized(el);
      await frame();
    }
    await settled();

    expect(screens(8)).toHaveLength(2);
  });

  /**
   * The keyboard slides in over several frames, and until it has risen far
   * enough to read as a keyboard each frame looked like a new resting height:
   * a resize per frame, and the rows the phone asked for shrank with it. The
   * keyboard takes height only, so it changes nothing the desktop is told.
   */
  it("a keyboard sliding in tells the desktop nothing new", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    await mirrored(9);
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
        resized(el);
        await frame();
      }
      await settled();
    } finally {
      delete root.dataset.keyboard;
    }

    expect(screens(9)).toHaveLength(1);
  });

  /**
   * A view whose box the test moves, as a turn or a keyboard moves it.
   */
  function movable(width: number, height: number) {
    const box = { width, height };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    document.body.append(el);
    const move = async (to: Partial<typeof box>) => {
      Object.assign(box, to);
      resized(el);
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

  const lastRows = (leaf: number) => screens(leaf).pop()?.[2];

  /**
   * Turned with the keyboard up, the phone has no resting height for the new
   * way round yet. The old one is the other orientation's, and the strip the
   * keyboard leaves is not the screen: measured on a phone, that strip was
   * said as five rows, and a prompt box does not fit in five. The screen is
   * the strip and what the keyboard covers.
   */
  it("a rotation with the keyboard up says the screen, not the strip the keyboard leaves", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    await mirrored(10);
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
    await mirrored(17);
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
    const { output } = await mirrored(18);
    const { el, move } = movable(390, 700);
    renderHook(() => useMirrorFit(18, true, { current: el }));
    await frame();
    const whole = lastRows(18);
    const root = document.documentElement;

    try {
      // The program takes the whole screen.
      await output("\x1b[?1049h");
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
    // At a phone's 3x: xterm adds the spacing in device pixels.
    const { term } = await mirrored(3, { dpr: 3 });
    const el = view(390, 700);
    renderHook(() => useMirrorFit(3, true, { current: el }));
    await frame();
    expect(distinct(3)).toHaveLength(1);

    for (const [pref, value, face] of [
      ["terminalFontFamily", "Wide Mono", 11.2],
      ["terminalLetterSpacing", 2, 11.2],
    ] as const) {
      // The face the setting names, as the page draws it.
      layOutCells((font) => ({
        width: (face / 14) * font,
        height: 1.25 * font,
      }));
      setPrefs({ [pref]: value });
      remeasure(term);
      resized(el);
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
    // At a phone's 3x: xterm adds the spacing in device pixels.
    await mirrored(4, { dpr: 3 });
    renderHook(() => useMirrorFit(4, true, { current: view(390, 700) }));
    await frame();
    expect(distinct(4)).toHaveLength(1);

    for (const [pref, value, face] of [
      ["terminalFontFamily", "Wide Mono", 11.2],
      ["terminalLetterSpacing", 2, 11.2],
    ] as const) {
      layOutCells((font) => ({
        width: (face / 14) * font,
        height: 1.25 * font,
      }));
      setPrefs({ [pref]: value });
      await frame();
    }

    expect(distinct(4)).toHaveLength(3);
    expect(screens(4)).toHaveLength(3);
  });

  /**
   * With the override off, the General size and code font are the reader's
   * font: a General change must reach the phone's screen too, or the desktop
   * keeps a grid measured at the old size.
   */
  it("re-measures when the General font moves and the override is off", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    setPrefs({ terminalFontOverride: false });
    await mirrored(6);
    renderHook(() => useMirrorFit(6, true, { current: view(390, 700) }));
    await frame();
    expect(distinct(6)).toHaveLength(1);

    for (const [pref, value, face] of [
      ["fontSize", 18, 8.4],
      ["codeFontFamily", "Wide Mono", 11.2],
    ] as const) {
      layOutCells((font) => ({
        width: (face / 14) * font,
        height: 1.25 * font,
      }));
      setPrefs({ [pref]: value });
      await frame();
    }
    expect(screens(6)).toHaveLength(3);

    // The terminal's own settings count for nothing while it is off.
    setPrefs({ terminalFontFamily: "Other Mono", terminalFontSize: 22 });
    await frame();
    expect(screens(6)).toHaveLength(3);
  });

  it("does not re-measure for a setting that leaves the cell alone", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    await mirrored(5);
    renderHook(() => useMirrorFit(5, true, { current: view(390, 700) }));
    await frame();
    layOutCells({ width: 8.0, height: 16.9 });

    setPrefs({ terminalScrollback: 5000 });
    await frame();

    expect(distinct(5)).toHaveLength(1);
  });
});

describe("useMirrorFit pinch", () => {
  it("magnifies while the fingers are down and fits again on release", async () => {
    const { el, term } = await mount();
    const fitted = term.options.fontSize as number;
    expect(fitted).toBeGreaterThan(0);

    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(200) });
    await frame();
    expect(term.options.fontSize).toBeGreaterThan(fitted);

    fireEvent.touchEnd(el, { touches: [] });
    await frame();
    expect(term.options.fontSize).toBe(fitted);
  });

  // The mirror re-measures its font from the scale, so pinching IN shows more
  // rows. That is why its floor is below 1 while the magnifier's is not.
  it("pinches out to show more of the desktop's grid", async () => {
    const { el, term } = await mount();
    const fitted = term.options.fontSize as number;

    fireEvent.touchStart(el, { touches: two(200) });
    fireEvent.touchMove(el, { touches: two(100) });
    await frame();
    expect(term.options.fontSize).toBeLessThan(fitted);
  });
});

describe("useMirrorFit opens on the latest output", () => {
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

  /** Where the pin puts the cursor row, at the font the hook chose. */
  async function pinFor(term: Terminal, cursorRow: number, viewHeight: number) {
    const { pinScrollTop } = await import("@/mobile/gridFit");
    const row = 1.25 * (term.options.fontSize as number);
    return pinScrollTop(cursorRow, row, term.rows * row, viewHeight);
  }

  // The desktop's grid arrives as one replay: the cursor goes from the top
  // row to the prompt many rows down between two frames.
  it("follows a replay that moves the cursor many rows at once", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { term, output } = await mirrored(11, { rows: 60 });
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(11, true, { current: el }));
    await frame();
    expect(el.scrollTop).toBe(0);

    await output(at(55));
    await frame();

    const pin = await pinFor(term, 55, 700);
    expect(pin).toBeGreaterThan(0);
    expect(el.scrollTop).toBe(pin);
  });

  // The first pin lands before the grid has grown, so the browser holds the
  // view at the top. That is the view not reaching, not the reader leaving.
  it("still reaches the prompt once the grid has grown under a clamped pin", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { term, output } = await mirrored(12, { rows: 60 });
    await output(at(55));
    const { el, box } = scroller(390, 700);
    renderHook(() => useMirrorFit(12, true, { current: el }));
    await frame();
    expect(el.scrollTop).toBe(0);

    box.reach = 10_000;
    await output(at(55, 1));
    await frame();

    expect(el.scrollTop).toBe(await pinFor(term, 55, 700));
  });

  it("does not drag back a reader who scrolled up", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const { term, output } = await mirrored(13, { rows: 60 });
    await output(at(55));
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(13, true, { current: el }));
    await frame();
    const pin = await pinFor(term, 55, 700);
    expect(el.scrollTop).toBe(pin);

    // A reader's scroll comes with a gesture: a wheel, or a finger moving.
    fireEvent.wheel(el);
    el.scrollTop = 0;
    await output(at(56));
    await frame();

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
      // A grid many rows taller than the view, as a keyboard leaves it, over
      // a history of its own.
      const { term, output } = await mirrored(leaf, { rows: 120 });
      // The prompt on row 115, nothing under it.
      await output(`${"history\r\n".repeat(200)}${at(115)}\x1b[J`);
      // xterm places its history's scroll offset a frame after output, at the
      // font it draws then; the view's fit changes the font after that. Taken
      // in this order every time: the other order hid a stale offset that a
      // loaded machine's frame timing exposed.
      await frame();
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
        term: () => term,
        rowHeight: () => 1.25 * (term.options.fontSize as number),
      });
      await frame();
      const pin = await pinFor(term, 115, 700);
      expect(pin).toBeGreaterThan(400);
      expect(el.scrollTop).toBe(pin);
      return { el, pin, off, term, back: () => back };
    }

    /** Rows the terminal's own history is back from its newest. */
    const scrolledBack = (term: Terminal) =>
      term.buffer.active.baseY - term.buffer.active.viewportY;

    /** A finger held still before it lifts, so the lift starts no glide. */
    async function rest(el: HTMLElement, y: number) {
      for (let i = 0; i < 16; i += 1) fireEvent.touchMove(el, finger(y));
      await frame();
    }

    it("a slow drag up from the prompt moves the view and is not put back", async () => {
      const { el, pin, off, term } = await pinnedView(19);
      const row = 1.25 * (term.options.fontSize as number);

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
      const { el, pin, off, term } = await pinnedView(20);
      const row = 1.25 * (term.options.fontSize as number);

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
      const { el, pin, off, back, term } = await pinnedView(29);
      expect(back(), "pinned to the prompt").toBe(false);

      fireEvent.touchStart(el, finger(100));
      fireEvent.touchMove(el, finger(300));
      await frame();
      await rest(el, 300);
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
      expect(el.scrollTop).toBe(pin - 200);
      expect(scrolledBack(term), "the history itself").toBe(0);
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
        // And on into the terminal's own history.
        view.term.scrollLines(-40);
        expect(scrolledBack(view.term)).toBe(40);
        expect(view.el.scrollTop).toBe(view.pin - 200);
        return view;
      }

      it("a key typed in the grid brings the view back to the line", async () => {
        const { el, pin, off, term } = await draggedBack(26);
        fireEvent.keyDown(el.appendChild(document.createElement("textarea")), {
          key: "Enter",
        });
        await frame();
        expect(el.scrollTop).toBe(pin);
        expect(scrolledBack(term)).toBe(0);
        off();
      });

      it("a key sent from the keys bar brings the view back to the line", async () => {
        const { noteTypedInto } = await import("./mirrorFit");
        const { el, pin, off, term } = await draggedBack(27);
        noteTypedInto(27);
        await frame();
        expect(el.scrollTop).toBe(pin);
        expect(scrolledBack(term)).toBe(0);
        off();
      });

      it("another terminal's keys leave this view where the reader put it", async () => {
        const { noteTypedInto } = await import("./mirrorFit");
        const { el, pin, off, term } = await draggedBack(28);
        noteTypedInto(99);
        await frame();
        expect(el.scrollTop).toBe(pin - 200);
        expect(scrolledBack(term)).toBe(40);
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
    const { term, output } = await mirrored(14, { rows: 60 });
    await output(at(55));
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(14, true, { current: el }));
    await frame();
    const pin = await pinFor(term, 55, 700);
    expect(el.scrollTop).toBe(pin);

    el.scrollTop = 0;
    await output(at(55, 1));
    await frame();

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
    const { term, output } = await mirrored(16, { cols: 145, rows: 55 });
    const { el, box } = scroller(390, 700);
    box.reach = 10_000;
    Object.defineProperty(el, "scrollLeft", { value: 0, writable: true });
    renderHook(() => useMirrorFit(16, true, { current: el }));
    await frame();
    const col = 0.6 * (term.options.fontSize as number);
    expect(145 * col).toBeGreaterThan(390);
    const cursorTo = async (x: number) => {
      await output(at(0, x));
      await frame();
    };

    // A long command line: the cursor is far past the right edge.
    await cursorTo(140);
    expect(el.scrollLeft).toBeCloseTo(141 * col - 390);

    // Then a short line. The whole of it must be on screen again.
    await cursorTo(24);
    expect(el.scrollLeft).toBe(0);

    // A reader who drags the view sideways keeps it there.
    fireEvent.touchMove(el);
    el.scrollLeft = 120;
    await cursorTo(30);
    expect(el.scrollLeft).toBe(120);

    // And gets the following pan back by returning to the left edge.
    fireEvent.touchMove(el);
    el.scrollLeft = 0;
    await cursorTo(140);
    await cursorTo(24);
    expect(el.scrollLeft).toBe(0);
  });

  /**
   * With the keyboard up the view is pinned by its bottom edge and holds a
   * row and a part: the part showed at the top as a line of text cut in half.
   */
  it("clips the part-row at the top while it follows, and not for a reader", async () => {
    const { useMirrorFit, ROW_CUT_VAR } = await import("./mirrorFit");
    const { term, output } = await mirrored(16, { rows: 60 });
    await output(at(55));
    const { el, box } = scroller(390, 300);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(16, true, { current: el }));
    await frame();

    const row = 1.25 * (term.options.fontSize as number);
    const over = el.scrollTop % row;
    expect(over).toBeGreaterThan(1);
    expect(
      Number.parseFloat(el.style.getPropertyValue(ROW_CUT_VAR)),
    ).toBeCloseTo(row - over, 3);

    fireEvent.wheel(el);
    el.scrollTop = 7;
    await output(at(55, 1));
    await frame();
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
    const { term, output } = await mirrored(15, { rows: 60 });
    // Two status lines under the prompt's own box edge, then an empty row.
    await output(written(59, 55));
    const { el, box } = scroller(390, 300);
    box.reach = 10_000;
    renderHook(() => useMirrorFit(15, true, { current: el }));
    await frame();

    const row = 1.25 * (term.options.fontSize as number);
    expect(el.scrollTop).toBe(pinScrollTop(58, row, 60 * row, 300));
    expect(el.scrollTop).toBeGreaterThan(await pinFor(term, 55, 300));
  });
});

describe("useMirrorFit font", () => {
  /** The phone's device pixels: the renderer snaps the cell to these. */
  const DPR = 3;
  /** What 1 px of font is worth in glyph advance and line, before any snap. */
  const GLYPH = { advance: 0.6, line: 1.4 };

  beforeEach(() => {
    layOutCells((font) => ({
      width: GLYPH.advance * font,
      height: GLYPH.line * font,
    }));
  });

  /** A grid on `leaf`, drawn at the phone's device pixels. */
  const snapped = (leaf: number, cols = 80, rows = 24) =>
    mirrored(leaf, { cols, rows, dpr: DPR });

  /** One key typed: the cursor moves a cell. */
  const keystroke = async (grid: { output(text: string): Promise<void> }) => {
    await grid.output("k");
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
    const grid = await snapped(21, 45, 20);
    renderHook(() => useMirrorFit(21, true, { current: view(378, 512) }));
    await frame();
    await keystroke(grid);
    const drawn = grid.term.options.fontSize;

    const seen = new Set<number | undefined>();
    for (let i = 0; i < 12; i++) {
      await keystroke(grid);
      seen.add(grid.term.options.fontSize);
    }

    expect([...seen]).toEqual([drawn]);
    // And the grid it holds fits the screen it was fitted to.
    expect(cellOf(grid.term).width * 45).toBeLessThanOrEqual(378);
  });

  /**
   * A font that fills the width exactly sits on a tenth's edge: the glyph
   * measures a hair wider on one frame than the next, and the fit lands a
   * tenth lower, then back. Each flip redraws the whole grid mid-sentence.
   */
  it("holds one font while the glyph measures a hair either side of a tenth", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const grid = await snapped(24, 45, 20);
    // 45 columns at 0.6 px a px of font fill 378 px at exactly 14.
    renderHook(() => useMirrorFit(24, true, { current: view(378, 512) }));
    await frame();
    const drawn = grid.term.options.fontSize;
    expect(drawn).toBe(14);

    const seen = new Set<number | undefined>();
    try {
      for (let i = 0; i < 8; i++) {
        GLYPH.advance = i % 2 === 0 ? 0.6004 : 0.6;
        remeasure(grid.term);
        await keystroke(grid);
        seen.add(grid.term.options.fontSize);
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
    const grid = await snapped(22);
    renderHook(() => useMirrorFit(22, true, { current: view(378, 512) }));
    await frame();
    const [, cols, rows] = lastScreen(22);

    await grid.sizeTo(cols, rows);
    await frame();
    await keystroke(grid);

    expect(grid.term.options.fontSize).toBe(13);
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
    // Line metrics rounded to a whole pixel, as the browser rounds them.
    layOutCells((font) => ({
      width: GLYPH.advance * font,
      height: Math.round(1.42 * font),
    }));
    const grid = await snapped(26, 136, 55);
    const font = () => grid.term.options.fontSize;
    const H = 588;
    renderHook(() => useMirrorFit(26, true, { current: view(378, H) }));
    await frame();
    expect(font()).not.toBe(13);

    // The computer resizes to every screen said; the phone has control.
    const take = async () => {
      const [, cols, rows] = lastScreen(26);
      await grid.sizeTo(cols, rows);
      await frame();
      await keystroke(grid);
    };
    await take();
    await take();
    for (let i = 0; i < 6; i++) await keystroke(grid);

    const row = cellOf(grid.term).height;
    expect(font()).toBe(13);
    expect(grid.term.rows * row).toBeLessThanOrEqual(H);
    expect((grid.term.rows + 1) * row).toBeGreaterThan(H);
    expect(distinct(26).length).toBeLessThanOrEqual(2);
  });

  // 150% text is a reader's font above the cap that keeps a small desktop
  // grid from drawing as billboard text; their own grid was counted at it.
  it("draws this screen's own grid at a reader's font above the cap", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    setPrefs({ terminalFontSize: 21, phoneTerminalFontSize: 21 });
    const grid = await snapped(23);
    renderHook(() => useMirrorFit(23, true, { current: view(378, 512) }));
    await frame();
    const [, cols, rows] = lastScreen(23);

    await grid.sizeTo(cols, rows);
    await frame();

    expect(grid.term.options.fontSize).toBe(21);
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
    await mirrored(31);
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
      resized(el);
      await frame();
      await settled();
    } finally {
      delete root.dataset.terminalKeys;
    }

    expect(screens(31)).toHaveLength(1);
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
  const root = document.documentElement;

  afterEach(() => {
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
  function heldPane(term: Terminal, width: number, rest: number) {
    const box = { height: rest, top: 0 };
    const el = document.createElement("div");
    const reach = () =>
      Math.max(
        0,
        Math.max(
          term.rows * 1.25 * (term.options.fontSize as number),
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
  async function keyboardTo(
    height: number,
    box: { height: number },
    el: Element,
  ) {
    root.dataset.keyboard = "open";
    box.height = height;
    resized(el);
    await frame();
  }

  /** The keyboard going away, and the frames after it settles. */
  async function keyboardDown(
    height: number,
    box: { height: number },
    el: Element,
    grid: { output(text: string): Promise<void> },
  ) {
    delete root.dataset.keyboard;
    box.height = height;
    resized(el);
    await frame();
    // Output, a blink, the browser's own scroll event: frames go on.
    await grid.output(" \b");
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
    const grid = await own(44, 43, 35);
    await grid.output(written(35, 34));
    const { el, box } = heldPane(grid.term, 378, 570);
    renderHook(() => useMirrorFit(44, true, { current: el }, "own"));
    await frame();

    await keyboardTo(346, box, el);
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
      await keyboardDown(570, box, el, grid);
      expect(el.scrollTop).toBe(0);
      await keyboardTo(346, box, el);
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
    const grid = await own(45, 43, 35);
    await grid.output(written(3, 2));
    const { el, box } = heldPane(grid.term, 378, 570);
    renderHook(() => useMirrorFit(45, true, { current: el }, "own"));
    await frame();
    const row = 1.25 * 13;

    await keyboardTo(346, box, el);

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
    const grid = await mirrored(41, { cols: 43, rows: 25 });
    await grid.output(`${written(6, 5)}${at(24)}x${at(5)}`);
    const { el, box } = pane(378, 570);
    renderHook(() => useMirrorFit(41, true, { current: el }));
    await frame();
    const row = 1.25 * (grid.term.options.fontSize as number);
    // The whole grid shows with nothing over it.
    expect(25 * row).toBeLessThanOrEqual(570);
    const before = bottomEdge(el);
    expect(before).toBe(570);

    await keyboardTo(346, box, el);
    expect(bottomEdge(el)).toBeCloseTo(25 * row, 6);

    // Compose stands on the keyboard and takes more of the view.
    await keyboardTo(208, box, el);
    expect(bottomEdge(el)).toBeCloseTo(25 * row, 6);
    expect(grid.term.rows).toBe(25);
  });

  // A reader scrolled back keeps the lines they were reading at the bottom.
  it("slides a reader's own place up with the keyboard", async () => {
    const { useMirrorFit } = await import("./mirrorFit");
    const grid = await mirrored(42, { cols: 43, rows: 60 });
    await grid.output(at(59));
    const { el, box } = pane(378, 570);
    renderHook(() => useMirrorFit(42, true, { current: el }));
    await frame();

    fireEvent.wheel(el);
    el.scrollTop = 100;
    await grid.output(at(59, 1));
    await frame();
    expect(el.scrollTop).toBe(100);

    await keyboardTo(346, box, el);
    expect(bottomEdge(el)).toBe(100 + 570);
  });

  /**
   * The phone's own terminal: its grid is the fit of its box, so it is held at
   * the height it has with nothing over it, and the view slides over that box.
   * Its font is the reader's, never refitted here.
   */
  it("holds the phone's own grid box and slides its view, font untouched", async () => {
    const mod = await import("./mirrorFit");
    const grid = await own(43, 43, 28);
    await grid.output(at(27));
    const { el, box } = pane(378, 570);
    renderHook(() => mod.useMirrorFit(43, true, { current: el }, "own"));
    await frame();
    expect(grid.term.options.fontSize).toBe(13);
    expect(el.style.getPropertyValue(mod.REST_HEIGHT_VAR)).toBe("570px");

    await keyboardTo(346, box, el);
    expect(el.style.getPropertyValue(mod.REST_HEIGHT_VAR)).toBe("570px");
    // The prompt's row, the grid's last, sits right on the keyboard.
    expect(bottomEdge(el)).toBe(28 * 1.25 * 13);
    expect(grid.term.options.fontSize).toBe(13);
    expect(screens(43)).toHaveLength(0);
    // The pane's grid box reads the height held here.
    expect(mod.HELD_GRID_HEIGHT).toBe(
      `max(100%, var(${mod.REST_HEIGHT_VAR}, 0px))`,
    );
  });
});

/**
 * Seen on a simulator, every time, both ways: reading back in the history, the
 * phone turned, and the first drag of ten rows moved 33 back (portrait to
 * landscape) or 13 forward (landscape to portrait). The second drag was exact.
 * The grid is resized to the turned screen, and xterm moves the row shown by
 * the rows the grid gained or lost but leaves its scroll offset where the old
 * row was, so the first drag counted from there. A mirror's font passes
 * through a fit of the old grid on the way and back, which re-placed the
 * offset by luck; the phone's own shell keeps its font and showed it bare.
 */
describe("useMirrorFit turned while reading the history", () => {
  const PORTRAIT = { width: 390, height: 700 };
  const LANDSCAPE = { width: 700, height: 390 };
  const finger = (y: number) => ({ touches: [{ clientX: 200, clientY: y }] });

  /** Rows the terminal's own history is back from its newest. */
  const scrolledBack = (term: Terminal) =>
    term.buffer.active.baseY - term.buffer.active.viewportY;

  /** The phone's own shell's grid, as the pool fits it to each box. */
  const OWN_GRID = (shape: typeof PORTRAIT) =>
    shape === PORTRAIT ? { cols: 43, rows: 38 } : { cols: 80, rows: 15 };

  /**
   * 300 lines deep in `kind`'s grid at `shape`, bound to the pane's drag as the
   * pane binds it. A mirror is of desktop session `leaf` with this phone in
   * control, its grid the screen it said; the phone's own shell is the pool's
   * fit of its box, at the reader's font. The pane sits at its top, so a drag
   * back goes on into the history.
   */
  async function reading(
    leaf: number,
    shape: typeof PORTRAIT,
    kind: "mirror" | "own" = "mirror",
  ) {
    const { useMirrorFit } = await import("./mirrorFit");
    const { trackTouchScroll } = await import("./touchScroll");
    const start = OWN_GRID(shape);
    const desktop = kind === "mirror" ? await mirrored(leaf) : null;
    const grid = desktop ?? (await own(leaf, start.cols, start.rows));
    const box = { ...shape };
    const el = document.createElement("div");
    Object.defineProperty(el, "clientWidth", { get: () => box.width });
    Object.defineProperty(el, "clientHeight", { get: () => box.height });
    Object.defineProperty(el, "scrollTop", {
      get: () => 0,
      set: () => {},
    });
    document.body.append(el);
    renderHook(() => useMirrorFit(leaf, true, { current: el }, kind));
    const off = trackTouchScroll(el, {
      scroller: () => el,
      term: () => grid.term,
      rowHeight: () => 1.25 * (grid.term.options.fontSize as number),
    });
    await frame();
    /** The grid's new size: the desktop's answer, or the pool's refit. */
    const sizeTo = async (next: typeof PORTRAIT) => {
      if (desktop) {
        const [, c, r] = lastScreen(leaf);
        await desktop.sizeTo(c, r);
      } else {
        const fit = OWN_GRID(next);
        grid.term.resize(fit.cols, fit.rows);
      }
    };
    await sizeTo(shape);
    await grid.output("history\r\n".repeat(300));
    await frame();
    await frame();

    const row = () => 1.25 * (grid.term.options.fontSize as number);
    /** A finger dragging `count` rows back, held still, then lifted. */
    const drag = async (count: number) => {
      const to = 100 + (count + 0.5) * row();
      fireEvent.touchStart(el, finger(100));
      fireEvent.touchMove(el, finger(to));
      for (let i = 0; i < 16; i += 1) fireEvent.touchMove(el, finger(to));
      fireEvent.touchEnd(el, { touches: [] });
      await frame();
    };
    /** The phone turning to `next`, and its grid resized to the turned box. */
    const turn = async (next: typeof PORTRAIT) => {
      const before = grid.term.rows;
      Object.assign(box, next);
      resized(el);
      await frame();
      await settled();
      await sizeTo(next);
      await frame();
      await frame();
      // A turn that moved no rows would test nothing here.
      expect(grid.term.rows).not.toBe(before);
    };
    return { term: grid.term, grid, drag, turn, off };
  }

  let nextLeaf = 60;
  for (const kind of ["mirror", "own"] as const) {
    for (const [name, from, to] of [
      ["portrait to landscape", PORTRAIT, LANDSCAPE],
      ["landscape to portrait", LANDSCAPE, PORTRAIT],
    ] as const) {
      const leaf = ++nextLeaf;
      it(`${kind}: the first drag after turning ${name} moves exactly the rows asked`, async () => {
        const { term, drag, turn, off } = await reading(leaf, from, kind);
        await drag(30);
        expect(scrolledBack(term), "the drag before turning").toBe(30);

        await turn(to);
        if (kind === "own") {
          // Nothing but the rows changed: no font for a resync to ride on.
          expect(term.options.fontSize).toBe(13);
        }
        const turned = scrolledBack(term);
        await drag(10);
        expect(scrolledBack(term), "the first drag after turning").toBe(
          turned + 10,
        );
        await drag(10);
        expect(scrolledBack(term), "the second").toBe(turned + 20);
        off();
      });
    }

    const leaf = ++nextLeaf;
    it(`${kind}: turned at the newest line, it stays on the newest line`, async () => {
      const { term, grid, drag, turn, off } = await reading(
        leaf,
        PORTRAIT,
        kind,
      );
      expect(scrolledBack(term)).toBe(0);

      await turn(LANDSCAPE);
      expect(scrolledBack(term), "after turning").toBe(0);
      await grid.output("more\r\n".repeat(5));
      await frame();
      expect(scrolledBack(term), "new output followed").toBe(0);
      await drag(10);
      expect(scrolledBack(term), "a drag from there").toBe(10);

      term.scrollToBottom();
      await turn(PORTRAIT);
      expect(scrolledBack(term), "turned back").toBe(0);
      off();
    });
  }
});
