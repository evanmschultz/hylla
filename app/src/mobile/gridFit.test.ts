import { describe, expect, it } from "vitest";
import {
  FIT_MIN_FONT,
  followsCursor,
  gridFontSize,
  gridPans,
  MAX_FONT,
  panScrollLeft,
  pinRow,
  pinScrollTop,
  pinsToCursor,
  READ_MIN_FONT,
  screenGrid,
  steadyFontSize,
} from "./gridFit";
import { chordAction, ctrlChord, NO_MODS } from "./keys";
import { viewportBox } from "./viewport";

const CELL = { advance: 0.6, line: 1.25 };
const ADV = CELL.advance;
// iPhone 17 Pro grid areas (CSS px) once banner, header and key bar are drawn.
const PORTRAIT = { width: 402, height: 540 };
const LANDSCAPE = { width: 874, height: 230 };
const TALL = { width: 874, height: 2000 };

const rowsHeight = (rows: number, font: number) => rows * CELL.line * font;

describe("screenGrid", () => {
  /** What the terminal becomes when this phone takes control. */
  it("is the whole cells the screen holds at the reader's font", () => {
    expect([
      screenGrid(PORTRAIT, CELL, 13),
      screenGrid(LANDSCAPE, CELL, 13),
      screenGrid(PORTRAIT, CELL, 11),
    ]).toEqual([
      { cols: 51, rows: 33 },
      { cols: 112, rows: 14 },
      { cols: 60, rows: 39 },
    ]);
  });

  it("says nothing until laid out, so no zero grid reaches the desktop", () => {
    expect([
      screenGrid({ width: 0, height: 540 }, CELL, 13),
      screenGrid(PORTRAIT, { advance: 0, line: 1.25 }, 13),
      screenGrid(PORTRAIT, CELL, 0),
      screenGrid({ width: 5, height: 5 }, CELL, 13),
    ]).toEqual([null, null, null, null]);
  });
});

describe("gridFontSize", () => {
  it("read keeps a wide desktop grid legible, so it pans", () => {
    const f = gridFontSize("read", PORTRAIT, 120, 30, CELL) as number;
    expect(f).toBe(READ_MIN_FONT);
    expect(gridPans(PORTRAIT.width, 120, ADV, f)).toBe(true);
  });

  it("fit puts every column on screen", () => {
    const f = gridFontSize("fit", PORTRAIT, 120, 30, CELL) as number;
    expect(f).toBeLessThan(READ_MIN_FONT);
    expect(gridPans(PORTRAIT.width, 120, ADV, f)).toBe(false);
  });

  it("fit never drops below the noise floor; below it the grid pans", () => {
    const f = gridFontSize("fit", PORTRAIT, 400, 30, CELL) as number;
    expect(f).toBe(FIT_MIN_FONT);
    expect(gridPans(PORTRAIT.width, 400, ADV, f)).toBe(true);
  });

  it("a small grid with room on both axes caps at the max font", () => {
    for (const mode of ["read", "fit"] as const) {
      expect(gridFontSize(mode, TALL, 37, 24, CELL)).toBe(MAX_FONT);
    }
  });

  it("row height caps the font: a tall narrow desktop grid is not sized by width alone", () => {
    // 37x55 in portrait: width alone would allow 18px, twice the height the grid area has.
    const byWidthOnly = PORTRAIT.width / (37 * ADV);
    const f = gridFontSize("read", PORTRAIT, 37, 55, CELL) as number;
    expect(byWidthOnly).toBeGreaterThan(MAX_FONT);
    expect(f).toBeLessThan(MAX_FONT);
    // Legibility wins over the last rows: read stops at its floor, and pinning shows the cursor.
    expect(f).toBe(READ_MIN_FONT);
    const fit = gridFontSize("fit", PORTRAIT, 37, 55, CELL) as number;
    expect(rowsHeight(55, fit)).toBeLessThanOrEqual(PORTRAIT.height);
  });

  it("a grid whose rows fit at a legible size fits both axes in read mode", () => {
    const f = gridFontSize("read", PORTRAIT, 37, 24, CELL) as number;
    expect(f).toBeGreaterThanOrEqual(READ_MIN_FONT);
    expect(rowsHeight(24, f)).toBeLessThanOrEqual(PORTRAIT.height);
    expect(gridPans(PORTRAIT.width, 37, ADV, f)).toBe(false);
  });

  it("landscape: an 80x24 prompt is legible and wide enough not to pan", () => {
    const f = gridFontSize("read", LANDSCAPE, 80, 24, CELL) as number;
    expect(f).toBeGreaterThanOrEqual(READ_MIN_FONT);
    expect(gridPans(LANDSCAPE.width, 80, ADV, f)).toBe(false);
  });

  it("returns null before layout rather than a zero or infinite font", () => {
    expect(
      gridFontSize("read", { width: 0, height: 540 }, 80, 24, CELL),
    ).toBeNull();
    expect(
      gridFontSize("read", { width: 402, height: 0 }, 80, 24, CELL),
    ).toBeNull();
    expect(gridFontSize("read", PORTRAIT, 0, 24, CELL)).toBeNull();
    expect(gridFontSize("read", PORTRAIT, 80, 0, CELL)).toBeNull();
    expect(
      gridFontSize("fit", PORTRAIT, 80, 24, { advance: 0, line: 1.25 }),
    ).toBeNull();
    expect(
      gridFontSize("fit", PORTRAIT, 80, 24, { advance: 0.6, line: 0 }),
    ).toBeNull();
  });
});

describe("cursor pinning", () => {
  const RH = 13.75; // 11px font x 1.25
  const GRID = 55 * RH;
  const VIEW = 540;

  it("a cursor near the top needs no scroll", () => {
    expect(pinScrollTop(2, RH, GRID, VIEW)).toBe(0);
  });

  it("a cursor below the fold scrolls until its row's bottom meets the view's bottom", () => {
    const top = pinScrollTop(50, RH, GRID, VIEW);
    expect(top).toBeCloseTo(51 * RH - VIEW);
    expect(51 * RH - top).toBeLessThanOrEqual(VIEW);
    expect(50 * RH - top).toBeGreaterThanOrEqual(0);
  });

  it("never scrolls past the grid's end", () => {
    expect(pinScrollTop(54, RH, GRID, VIEW)).toBe(GRID - VIEW);
    expect(pinScrollTop(54, RH, 300, VIEW)).toBe(0);
  });

  it("scrolling up more than a row stops following; returning resumes", () => {
    const pin = pinScrollTop(50, RH, GRID, VIEW);
    expect(followsCursor(pin, pin, RH)).toBe(true);
    expect(followsCursor(pin - RH / 2, pin, RH)).toBe(true);
    expect(followsCursor(pin - RH * 3, pin, RH)).toBe(false);
    expect(followsCursor(GRID - VIEW, pin, RH)).toBe(true);
  });

  // The soft keyboard halves the view, so the pin drops far below where the
  // reader was sitting a frame ago. Measuring after the resize calls that a
  // look-back and leaves the prompt off the bottom of the screen.
  it("the keyboard shrinking the view keeps the prompt in sight", () => {
    const openTop = pinScrollTop(50, RH, GRID, VIEW);
    const shutTop = pinScrollTop(50, RH, GRID, VIEW / 2);
    expect(followsCursor(openTop, shutTop, RH)).toBe(false);
    expect(pinsToCursor(true, true, openTop, shutTop, RH)).toBe(true);
  });

  it("a resize does not drag back a reader who had scrolled away", () => {
    const pin = pinScrollTop(50, RH, GRID, VIEW);
    expect(pinsToCursor(true, false, pin, pin, RH)).toBe(false);
  });

  it("with no resize the scroll position alone decides", () => {
    const pin = pinScrollTop(50, RH, GRID, VIEW);
    expect(pinsToCursor(false, false, pin, pin, RH)).toBe(true);
    expect(pinsToCursor(false, true, pin - RH * 3, pin, RH)).toBe(false);
  });

  it("a cursor that jumped many rows keeps a view still at its last pin", () => {
    const was = pinScrollTop(10, RH, GRID, VIEW);
    const now = pinScrollTop(50, RH, GRID, VIEW);
    expect(pinsToCursor(false, true, was, now, RH, was)).toBe(true);
  });

  it("a pin the browser clamped short is not the reader leaving", () => {
    const pin = pinScrollTop(50, RH, GRID, VIEW);
    expect(pinsToCursor(false, true, 0, pin, RH, 0)).toBe(true);
  });

  it("a reader who scrolled up from the last pin stays where they are", () => {
    const was = pinScrollTop(50, RH, GRID, VIEW);
    const now = pinScrollTop(51, RH, GRID, VIEW);
    expect(pinsToCursor(false, true, was - RH * 3, now, RH, was)).toBe(false);
  });

  it("a reader who stopped following is not pulled back by the last pin", () => {
    const was = pinScrollTop(10, RH, GRID, VIEW);
    const now = pinScrollTop(50, RH, GRID, VIEW);
    expect(pinsToCursor(false, false, was, now, RH, was)).toBe(false);
  });
});

describe("horizontal pan", () => {
  const CW = 6.6; // 11px font x 0.6
  const GRID = 120 * CW;
  const VIEW = 402;

  it("a cursor already in view does not move the pan", () => {
    expect(panScrollLeft(10, CW, GRID, VIEW, 0)).toBe(0);
    const at = 100;
    expect(panScrollLeft(20, CW, GRID, VIEW, at)).toBe(at);
  });

  it("a cursor past the right edge scrolls exactly enough to show it", () => {
    const left = panScrollLeft(80, CW, GRID, VIEW, 0);
    expect(left).toBeCloseTo(81 * CW - VIEW);
    expect(81 * CW - left).toBeLessThanOrEqual(VIEW);
  });

  it("a cursor left of the pan scrolls back to it", () => {
    expect(panScrollLeft(5, CW, GRID, VIEW, 300)).toBeCloseTo(5 * CW);
  });

  // One long line pans the view right. Every shorter line after it then shows
  // only its blank end, with the cursor at the view's left edge: a terminal
  // that reads as having stopped drawing while its output goes on arriving.
  it("a view the reader has not panned goes home when the cursor fits there", () => {
    // Left where a long line put it, the short line's text is all off screen.
    expect(panScrollLeft(24, CW, GRID, VIEW, 145)).toBe(145);
    expect(panScrollLeft(24, CW, GRID, VIEW, 145, true)).toBe(0);
    // A cursor that does not fit at the left edge still gets the least move.
    expect(panScrollLeft(80, CW, GRID, VIEW, 0, true)).toBeCloseTo(
      81 * CW - VIEW,
    );
    // The reader's own pan is kept while the cursor stays in it.
    expect(panScrollLeft(20, CW, GRID, VIEW, 100, false)).toBe(100);
  });

  it("never scrolls past the grid's edges", () => {
    expect(panScrollLeft(119, CW, GRID, VIEW, 0)).toBe(GRID - VIEW);
    expect(panScrollLeft(10, CW, 200, VIEW, 0)).toBe(0);
    expect(panScrollLeft(10, CW, GRID, VIEW, -50)).toBe(0);
    expect(panScrollLeft(119, CW, GRID, VIEW, 9999)).toBe(GRID - VIEW);
  });
});

describe("viewportBox", () => {
  it("full visual viewport is no keyboard", () => {
    expect(viewportBox(874, 874, 0)).toEqual({
      top: 0,
      height: 874,
      keyboard: false,
    });
  });

  it("a keyboard-sized shrink with an offset pins the shell to the visible band", () => {
    expect(viewportBox(874, 520.4, 180.6)).toEqual({
      top: 181,
      height: 520,
      keyboard: true,
    });
  });

  it("a toolbar-sized shrink is not a keyboard", () => {
    expect(viewportBox(874, 800, 0).keyboard).toBe(false);
  });

  /**
   * Measured on an iPhone 17 Pro in landscape at 155% text: the keyboard is
   * 164 points of glass, which a page zoomed that far counts as 106 px. Read
   * as px it was no keyboard: the tab bar stayed up and the terminal got no
   * rows at all.
   */
  it("a landscape keyboard on a zoomed page is still a keyboard", () => {
    expect(viewportBox(259, 153, 0).keyboard).toBe(false);
    expect(viewportBox(259, 153, 0, 1.55).keyboard).toBe(true);
    // The zoom must not make a keyboard of the chrome settling.
    expect(viewportBox(259, 215, 0, 1.55).keyboard).toBe(false);
  });
});

describe("pinRow", () => {
  // A shell's prompt is the last thing on its screen: the view rests on it.
  it("is the cursor's row when nothing is drawn under it", () => {
    expect(pinRow(18, 18, 11)).toBe(18);
  });

  // Claude Code: the cursor on row 21 of 25, its status lines on 23 and 24.
  it("goes on to the rows a program draws under its cursor", () => {
    expect(pinRow(21, 24, 11)).toBe(24);
  });

  // The line being typed outranks anything under it.
  it("never takes the cursor's row off the top of the view", () => {
    expect(pinRow(3, 24, 11)).toBe(13);
    expect(pinRow(3, 24, 0.4)).toBe(3);
  });
});

describe("steadyFontSize", () => {
  it("keeps the font drawn when the one wanted is a tenth either side", () => {
    expect(steadyFontSize(14, 13.9)).toBe(14);
    expect(steadyFontSize(14, 14.1)).toBe(14);
  });

  it("takes a font that is really different, and the first one", () => {
    expect(steadyFontSize(14, 13.8)).toBe(13.8);
    expect(steadyFontSize(11, 14)).toBe(14);
    expect(steadyFontSize(undefined, 12.3)).toBe(12.3);
  });
});

describe("screenGrid at a whole number of cells", () => {
  // 378 px of 8.4 px cells is 45 of them; in floating point it divides to
  // 44.99999999999999, and a column lost there is a column of every line.
  it("counts the last cell a screen holds exactly", () => {
    expect(
      screenGrid({ width: 378, height: 500 }, { advance: 0.6, line: 1.25 }, 14)
        ?.cols,
    ).toBe(45);
  });
});

describe("key mapping", () => {
  it("arrows follow DECCKM and Ctrl", () => {
    const at = (applicationCursor: boolean) => ({
      applicationCursor,
      altScreen: true,
      desktopIsMac: false,
    });
    const ctrl = { ...NO_MODS, ctrl: true };
    const data = (a: ReturnType<typeof chordAction>) =>
      a.kind === "bytes" ? a.data : a.kind;
    expect(data(chordAction(NO_MODS, "up", at(false)))).toBe("\x1b[A");
    expect(data(chordAction(NO_MODS, "up", at(true)))).toBe("\x1bOA");
    expect(data(chordAction(ctrl, "left", at(true)))).toBe("\x1b[1;5D");
    expect(data(chordAction(ctrl, "esc", at(false)))).toBe("\x1b");
    expect(data(chordAction(NO_MODS, "tab", at(false)))).toBe("\t");
  });

  it("Ctrl chords map letters to C0 and refuse multi-char input", () => {
    expect(ctrlChord("c")).toBe("\x03");
    expect(ctrlChord("C")).toBe("\x03");
    expect(ctrlChord(" ")).toBe("\x00");
    expect(ctrlChord("?")).toBe("\x7f");
    expect(ctrlChord("1")).toBeNull();
    expect(ctrlChord("ab")).toBeNull();
  });
});
