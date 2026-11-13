// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  drawnWithWebgl,
  installTerminalHost,
  layOutCells,
  parsed,
} from "../terminalBoundary.test-support";
import { selectedText, wordCellsAt } from "./textLayer";
import {
  activeTouchSelection,
  cellAt,
  edgeStep,
  endTouchSelectionOnEscape,
  type Grid,
  inOrder,
  placeBar,
  selectArgs,
  showsCells,
  stepCell,
  touchSelectionFor,
} from "./touchSelection";

// A real xterm and the real touch selection. jsdom lays nothing out, so the
// grid's box is given as the page would give it: 8 x 15 px a cell from the
// page's top left.

const GLYPH = { width: 7.5, height: 15 };
const ROW = 15;
const COL = 8;

beforeAll(() => {
  installTerminalHost();
  layOutCells(GLYPH);
});

const opened: Terminal[] = [];
afterEach(() => {
  activeTouchSelection()?.clear();
  for (const t of opened.splice(0)) t.dispose();
  document.getSelection()?.removeAllRanges();
  document.body.replaceChildren();
  Reflect.deleteProperty(navigator, "clipboard");
});

function open(
  opts: { cols?: number; rows?: number; scrollback?: number } = {},
) {
  const host = document.createElement("div");
  document.body.append(host);
  const term = new Terminal({
    cols: opts.cols ?? 20,
    rows: opts.rows ?? 4,
    scrollback: opts.scrollback ?? 100,
    letterSpacing: 1,
    allowProposedApi: true,
  });
  opened.push(term);
  term.open(host);
  drawnWithWebgl(term, 2);
  const screen = term.element?.querySelector<HTMLElement>(".xterm-screen");
  if (!screen) throw new Error("no screen");
  screen.getBoundingClientRect = () =>
    ({
      left: 0,
      top: 0,
      width: term.cols * COL,
      height: term.rows * ROW,
      right: term.cols * COL,
      bottom: term.rows * ROW,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
  return term;
}

function rendered(term: Terminal): Promise<void> {
  return new Promise((done) => {
    const sub = term.onRender(() => {
      sub.dispose();
      done();
    });
    term.refresh(0, term.rows - 1);
  });
}

async function show(term: Terminal, text: string) {
  term.write(text);
  await parsed(term);
  await rendered(term);
  // xterm repairs and redraws a frame later; so does this.
  await Promise.resolve();
}

/** The middle of cell (col, row) on the page. */
const at = (col: number, row: number) => ({
  x: col * COL + COL / 2,
  y: row * ROW + ROW / 2,
});

/** A long-press on the word at (col, row), as the phone's press selects it. */
function holdWord(term: Terminal, col: number, row: number) {
  const p = at(col, row);
  const word = wordCellsAt(term, p.x, p.y);
  if (!word) throw new Error("no word there");
  touchSelectionFor(term).selectWord(word);
}

describe("the cells of a touch selection", () => {
  it("orders two ends and gives xterm's select arguments for them", () => {
    const a = { line: 3, col: 4 };
    const b = { line: 1, col: 6 };
    expect(inOrder(a, b)).toEqual({ start: b, end: a });
    expect(selectArgs(b, a, 20)).toEqual({ column: 6, row: 1, length: 38 });
  });

  it("reads xterm's row end as the next row's start", () => {
    const pos = { start: { x: 0, y: 0 }, end: { x: 20, y: 0 } };
    expect(showsCells(pos, { line: 0, col: 0 }, { line: 1, col: 0 }, 20)).toBe(
      true,
    );
    expect(showsCells(pos, { line: 0, col: 0 }, { line: 0, col: 19 }, 20)).toBe(
      false,
    );
    expect(
      showsCells(undefined, { line: 0, col: 0 }, { line: 0, col: 1 }, 20),
    ).toBe(false);
  });

  it("finds the boundary nearest a finger, inside the grid", () => {
    const grid: Grid = {
      box: { left: 10, top: 20, right: 10 + 20 * COL, bottom: 20 + 4 * ROW },
      cols: 20,
      rows: 4,
      viewportY: 7,
    };
    expect(cellAt(grid, 10 + 3 * COL + 5, 20 + ROW + 1)).toEqual({
      line: 8,
      col: 4,
    });
    // Past every edge: the grid's own edges.
    expect(cellAt(grid, -50, -50)).toEqual({ line: 7, col: 0 });
    expect(cellAt(grid, 999, 999)).toEqual({ line: 10, col: 20 });
  });

  it("scrolls one row a step at an edge, never more", () => {
    const band = { top: 100, bottom: 400 };
    expect(edgeStep(105, band, 15)).toBe(-1);
    expect(edgeStep(-5000, band, 15)).toBe(-1);
    expect(edgeStep(250, band, 15)).toBe(0);
    expect(edgeStep(395, band, 15)).toBe(1);
    expect(edgeStep(9000, band, 15)).toBe(1);
    expect(edgeStep(395, band, 0)).toBe(0);
  });

  it("steps a handle by a cell or a row, and stops at the buffer's ends", () => {
    expect(stepCell({ line: 2, col: 0 }, "ArrowLeft", 20, 5)).toEqual({
      line: 1,
      col: 19,
    });
    expect(stepCell({ line: 2, col: 3 }, "ArrowDown", 20, 5)).toEqual({
      line: 3,
      col: 3,
    });
    expect(stepCell({ line: 0, col: 3 }, "ArrowUp", 20, 5)).toEqual({
      line: 0,
      col: 0,
    });
    expect(stepCell({ line: 4, col: 19 }, "ArrowRight", 20, 5)).toEqual({
      line: 4,
      col: 20,
    });
    expect(stepCell({ line: 4, col: 20 }, "ArrowRight", 20, 5)).toEqual({
      line: 4,
      col: 20,
    });
    expect(stepCell({ line: 1, col: 1 }, "a", 20, 5)).toBeNull();
  });

  it("puts the bar above the selection, else below, and always on screen", () => {
    const band = { left: 0, top: 0, right: 320, bottom: 500 };
    const bar = { width: 160, height: 44 };
    const sel = { left: 100, right: 140, top: 200, bottom: 215 };
    expect(placeBar(sel, bar, band, 8, 14)).toEqual({
      left: 40,
      top: 200 - 14 - 8 - 44,
    });
    // No room above: below.
    const high = { ...sel, top: 10, bottom: 25 };
    expect(placeBar(high, bar, band, 8, 14)).toEqual({
      left: 40,
      top: 25 + 14 + 8,
    });
    // No room either way: inside the band, over it.
    const tall = { left: 0, right: 320, top: 10, bottom: 490 };
    expect(placeBar(tall, bar, band, 8, 14).top).toBe(8);
    // At the right edge: pulled in.
    const right = { ...sel, left: 300, right: 318 };
    expect(placeBar(right, bar, band, 8, 14).left).toBe(320 - 8 - 160);
  });
});

describe("a touch selection in a phone terminal", () => {
  it("a hold selects the word, in the terminal's own selection", async () => {
    const term = open();
    await show(term, "hello world");
    holdWord(term, 7, 0);
    expect(term.getSelection()).toBe("world");
    expect(selectedText(term)).toBe("world");
    expect(activeTouchSelection()?.term).toBe(term);
  });

  it("moving an end across rows selects the block between", async () => {
    const term = open();
    await show(term, "hello world\r\nsecond line\r\nthird");
    holdWord(term, 0, 0);
    touchSelectionFor(term).move("b", { line: 2, col: 3 });
    expect(term.getSelection()).toBe("hello world\nsecond line\nthi");
  });

  it("an end dragged past the other swaps them and goes on", async () => {
    const term = open();
    await show(term, "hello world\r\nsecond line");
    holdWord(term, 7, 1); // "line"
    const s = touchSelectionFor(term);
    // The end dragged up past the start, to "world".
    s.move("b", { line: 0, col: 6 });
    expect(term.getSelection()).toBe("world\nsecond ");
    expect(s.range()).toEqual({
      start: { line: 0, col: 6 },
      end: { line: 1, col: 7 },
    });
  });

  /**
   * The regression that made Claude Code unusable on the phone: a full-screen
   * program that asked for the mouse repaints its rows often, and for a moment
   * a selected row is empty. The selection is the person's, not the program's.
   */
  it("a render that empties and rewrites a selected row keeps the selection", async () => {
    const term = open();
    await show(
      term,
      "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[H> pick this\r\nstatus 0",
    );
    holdWord(term, 3, 0);
    expect(selectedText(term)).toBe("pick");
    for (let n = 1; n <= 3; n++) {
      // Erased, drawn, then the row redrawn whole.
      await show(term, "\x1b[1;1H\x1b[2K");
      await show(term, `\x1b[2J\x1b[H> pick this\r\nstatus ${n}`);
    }
    expect(selectedText(term)).toBe("pick");
    // The words under it change: it copies what is shown now.
    await show(term, "\x1b[1;1H\x1b[2K");
    await show(term, "\x1b[H> PICK that");
    expect(selectedText(term)).toBe("PICK");
    expect(term.hasSelection()).toBe(true);
  });

  it("is drawn again when the grid's rows change and xterm drops it", async () => {
    const term = open({ rows: 6 });
    await show(term, "hello world");
    holdWord(term, 0, 0);
    term.resize(20, 5);
    // xterm drops its own selection on a change of rows.
    await show(term, "");
    expect(term.getSelection()).toBe("hello");
  });

  it("is drawn again after typing drops xterm's copy of it", async () => {
    const term = open();
    await show(term, "hello world");
    holdWord(term, 0, 0);
    term.input("x");
    await Promise.resolve();
    expect(term.getSelection()).toBe("hello");
  });

  it("keeps its words while output scrolls them up, and clips at the history's top", async () => {
    const term = open({ rows: 3, scrollback: 2 });
    await show(term, "keep me\r\nnext");
    holdWord(term, 0, 0);
    touchSelectionFor(term).move("b", { line: 1, col: 4 });
    await show(term, "\r\na\r\nb");
    expect(term.getSelection()).toBe("keep me\nnext");
    // "keep me" goes off the history's top: what is left of it stays.
    await show(term, "\r\nc\r\nd");
    expect(activeTouchSelection()).not.toBeNull();
    expect(term.getSelection().startsWith("keep")).toBe(false);
    // All of it gone: nothing is held.
    await show(term, "\r\ne\r\nf\r\ng\r\nh");
    expect(activeTouchSelection()).toBeNull();
  });

  it("Select all holds the whole buffer", async () => {
    const term = open();
    await show(term, "one\r\ntwo");
    holdWord(term, 0, 0);
    touchSelectionFor(term).selectAll();
    expect(term.getSelection()).toContain("one\ntwo");
    expect(touchSelectionFor(term).range()?.start).toEqual({ line: 0, col: 0 });
  });

  it("Copy writes once, inside the press, and ends the selection", async () => {
    const writeText = vi.fn(async (_t: string) => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    const term = open();
    await show(term, "hello world");
    holdWord(term, 7, 0);
    expect(touchSelectionFor(term).copy()).toBe("world");
    // Called before the press returned, as the web clipboard needs.
    expect(writeText.mock.calls).toEqual([["world"]]);
    expect(activeTouchSelection()).toBeNull();
    expect(term.hasSelection()).toBe(false);
  });

  it("a hardware Escape ends it and is spent", async () => {
    const term = open();
    await show(term, "hello world");
    const key = new KeyboardEvent("keydown", {
      key: "Escape",
      cancelable: true,
    });
    expect(endTouchSelectionOnEscape(term, key)).toBe(false);
    holdWord(term, 0, 0);
    expect(endTouchSelectionOnEscape(term, key)).toBe(true);
    expect(key.defaultPrevented).toBe(true);
    expect(term.hasSelection()).toBe(false);
  });

  it("a new hold in another terminal ends the first", async () => {
    const first = open();
    const second = open();
    await show(first, "first one");
    await show(second, "second one");
    holdWord(first, 0, 0);
    holdWord(second, 0, 0);
    expect(first.hasSelection()).toBe(false);
    expect(second.getSelection()).toBe("second");
  });

  it("lets go when something else selects, as a mouse drag does", async () => {
    const term = open();
    await show(term, "hello world");
    holdWord(term, 0, 0);
    term.select(6, 0, 5);
    expect(activeTouchSelection()).toBeNull();
    expect(term.getSelection()).toBe("world");
  });

  it("ends when the program changes screens", async () => {
    const term = open();
    await show(term, "hello world");
    holdWord(term, 0, 0);
    await show(term, "\x1b[?1049h");
    expect(activeTouchSelection()).toBeNull();
  });
});
