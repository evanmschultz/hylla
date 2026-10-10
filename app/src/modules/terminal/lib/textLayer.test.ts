// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import {
  drawnWithWebgl,
  installTerminalHost,
  layOutCells,
  parsed,
} from "../terminalBoundary.test-support";
import {
  holdWordAt,
  selectedText,
  TEXT_LAYER_CLASS,
  TextLayerAddon,
  wordCellsAt,
} from "./textLayer";

// A real xterm and the real layer. jsdom lays nothing out, so the cell is
// given the way the app's measure and the WebGL renderer would give it; the
// selection is made as the system makes one, by setting the page's own
// selection, and the event the browser fires for it is fired here.

const GLYPH = { width: 7.5, height: 15 };
/**
 * At 2x with one px of letter spacing the WebGL renderer draws a cell of
 * 15 + 1 = 16 device px across and 30 down: 8 by 15 CSS px.
 */
const ROW = 15;

beforeAll(() => {
  installTerminalHost();
  layOutCells(GLYPH);
});

const opened: Terminal[] = [];
afterEach(() => {
  for (const t of opened.splice(0)) t.dispose();
  document.getSelection()?.removeAllRanges();
  document.body.replaceChildren();
});

function open(opts: { cols?: number; rows?: number; scrollback?: number }) {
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
  // A cell of 16 device px at 2x: the glyph's 15 plus one of spacing.
  drawnWithWebgl(term, 2);
  term.loadAddon(new TextLayerAddon());
  return term;
}

/** Resolves after the grid's next render, as the screen would draw it. */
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
}

function layer(term: Terminal): HTMLElement {
  const el = term.element?.querySelector<HTMLElement>(`.${TEXT_LAYER_CLASS}`);
  if (!el) throw new Error("no text layer");
  return el;
}

function rowEls(term: Terminal): HTMLElement[] {
  return Array.from(
    layer(term).querySelectorAll<HTMLElement>("[data-term-row]"),
  );
}

const rowTexts = (term: Terminal) => rowEls(term).map((r) => r.textContent);

/** Selects from (row, offset) to (row, offset) of the layer's text. */
function select(term: Terminal, from: [number, number], to: [number, number]) {
  const rows = rowEls(term);
  const at = (row: number, offset: number): [Node, number] => {
    const walker = document.createTreeWalker(rows[row], NodeFilter.SHOW_TEXT);
    let left = offset;
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const len = n.textContent?.length ?? 0;
      if (left <= len) return [n, left];
      left -= len;
    }
    return [rows[row], rows[row].childNodes.length];
  };
  const range = document.createRange();
  range.setStart(...at(...from));
  range.setEnd(...at(...to));
  const sel = document.getSelection();
  sel?.removeAllRanges();
  sel?.addRange(range);
  document.dispatchEvent(new Event("selectionchange"));
}

function unselect() {
  document.getSelection()?.removeAllRanges();
  document.dispatchEvent(new Event("selectionchange"));
}

/** What a Copy puts on the clipboard, read at the page's own copy event. */
function copied(): string | null {
  let text: string | null = null;
  const e = new Event("copy", { bubbles: true, cancelable: true });
  Object.defineProperty(e, "clipboardData", {
    value: {
      setData: (type: string, value: string) => {
        if (type === "text/plain") text = value;
      },
    },
  });
  document.dispatchEvent(e);
  return e.defaultPrevented ? text : null;
}

/** The grid's screen at `at` on the page, one 8 x 15 px cell a column. */
function gridAt(term: Terminal, at: { left: number; top: number }) {
  const screen = term.element?.querySelector<HTMLElement>(".xterm-screen");
  if (!screen) throw new Error("no screen");
  screen.getBoundingClientRect = () =>
    ({
      left: at.left,
      top: at.top,
      width: term.cols * 8,
      height: term.rows * ROW,
      right: at.left + term.cols * 8,
      bottom: at.top + term.rows * ROW,
      x: at.left,
      y: at.top,
      toJSON: () => ({}),
    }) as DOMRect;
}

const shift = (term: Terminal) =>
  layer(term).querySelector<HTMLElement>("[data-term-rows]")?.style.transform;

describe("the text laid over a phone terminal's grid", () => {
  it("holds each row's text over its row, inside the grid's screen", async () => {
    const term = open({});
    await show(term, "$ ls -la\r\ntotal 8\r\n   indented  ");
    expect(layer(term).parentElement?.classList.contains("xterm-screen")).toBe(
      true,
    );
    expect(rowTexts(term)).toEqual(["$ ls -la", "total 8", "   indented", ""]);
  });

  it("puts every character on its cell: spacing to the cell, a box for a wide one", async () => {
    const term = open({});
    await show(term, "a界b");
    // Cell 8 CSS px across, glyph 7.5: half a px between characters.
    expect(layer(term).style.letterSpacing).toBe("0.5px");
    const box = rowEls(term)[0].querySelector("span");
    expect(box?.textContent).toBe("界");
    expect(box?.style.width).toBe("16px");
    expect(rowTexts(term)[0]).toBe("a界b");
  });

  it("gives every reader what the system selected, and draws no second highlight", async () => {
    const term = open({});
    await show(term, "hello world\r\nsecond line");
    select(term, [0, 6], [1, 6]);
    expect(selectedText(term)).toBe("world\nsecond");
    expect(term.hasSelection()).toBe(false);
    unselect();
    expect(selectedText(term)).toBe("");
    // With nothing selected over the grid, the terminal's own selection.
    term.selectAll();
    expect(selectedText(term)).toBe(term.getSelection());
    expect(selectedText(term)).toContain("hello world");
  });

  it("copies a line the grid wrapped as one line, without trailing blanks", async () => {
    const term = open({ cols: 10 });
    await show(term, "0123456789abcde\r\nnext   ");
    expect(rowTexts(term).slice(0, 3)).toEqual(["0123456789", "abcde", "next"]);
    select(term, [0, 2], [2, 4]);
    expect(copied()).toBe("23456789abcde\nnext");
    unselect();
    // Nothing selected here: the page's own copy goes ahead untouched.
    expect(copied()).toBeNull();
  });

  it("keeps the selection while output arrives, following its rows up", async () => {
    const term = open({ rows: 4 });
    await show(term, "keep me\r\n");
    select(term, [0, 0], [0, 4]);
    const before = document.getSelection()?.toString();
    await show(term, "a\r\nb\r\nc\r\nd\r\ne\r\n");
    expect(document.getSelection()?.isCollapsed).toBe(false);
    expect(document.getSelection()?.toString()).toBe(before);
    expect(rowTexts(term)[0]).toBe("keep me");
    // The grid moved down three lines; the held rows went up three rows.
    expect(shift(term)).toBe(`translateY(${-3 * ROW}px)`);
    expect(copied()).toBe("keep");
    // Let go, the rows show the grid as it is now.
    unselect();
    expect(shift(term)).toBe("");
    expect(rowTexts(term)).toEqual(["c", "d", "e", ""]);
  });

  it("keeps the selection while the reader scrolls the history", async () => {
    const term = open({ rows: 3 });
    await show(term, "1\r\n2\r\n3\r\n4\r\n5\r\n6");
    select(term, [1, 0], [1, 1]);
    term.scrollLines(-2);
    await rendered(term);
    expect(document.getSelection()?.toString()).toBe("5");
    expect(shift(term)).toBe(`translateY(${2 * ROW}px)`);
    expect(copied()).toBe("5");
  });

  it("keeps the selection through a resize", async () => {
    const term = open({ rows: 4, cols: 20 });
    await show(term, "resize me please");
    select(term, [0, 7], [0, 9]);
    term.resize(14, 3);
    await rendered(term);
    expect(document.getSelection()?.toString()).toBe("me");
    expect(copied()).toBe("me");
  });

  it("keeps following when old history is trimmed away under it", async () => {
    const term = open({ rows: 3, scrollback: 2 });
    await show(term, "a\r\nb\r\nc\r\nd\r\ne");
    select(term, [2, 0], [2, 1]);
    // Two lines more than the history holds: its oldest go, and the rows
    // still sit over the line they were laid from.
    await show(term, "\r\nf\r\ng");
    expect(document.getSelection()?.toString()).toBe("e");
    expect(shift(term)).toBe(`translateY(${-2 * ROW}px)`);
  });

  // A held selection copies the text it shows: what its cells hold now.

  it("follows its cells when the program rewrites them in place", async () => {
    const term = open({});
    await show(term, "hello world");
    select(term, [0, 6], [0, 11]);
    expect(copied()).toBe("world");
    // The line drawn again over itself, as a prompt or a status line is.
    await show(term, "\rhello WORLD");
    expect(rowTexts(term)[0]).toBe("hello WORLD");
    expect(document.getSelection()?.toString()).toBe("WORLD");
    expect(copied()).toBe("WORLD");
  });

  it("keeps its word while the program redraws the rest of the row", async () => {
    const term = open({});
    await show(term, "hello world");
    select(term, [0, 6], [0, 11]);
    await show(term, "\x1b7\x1b[1;15H*\x1b8");
    expect(rowTexts(term)[0]).toBe("hello world   *");
    expect(document.getSelection()?.toString()).toBe("world");
    expect(copied()).toBe("world");
  });

  it("is cleared, visibly, when the words under it are erased", async () => {
    const term = open({});
    await show(term, "hello world");
    select(term, [0, 6], [0, 11]);
    await show(term, "\r\x1b[2K");
    expect(rowTexts(term)[0]).toBe("");
    expect(document.getSelection()?.isCollapsed ?? true).toBe(true);
    expect(copied()).toBeNull();
    expect(selectedText(term)).toBe("");
  });

  it("is cleared, visibly, when the other screen takes over", async () => {
    const term = open({});
    await show(term, "hello world");
    select(term, [0, 6], [0, 11]);
    // A full-screen program starts: its screen, not these words, is shown.
    await show(term, "\x1b[?1049h\x1b[Hfull screen");
    expect(rowTexts(term)[0]).toBe("full screen");
    expect(document.getSelection()?.isCollapsed ?? true).toBe(true);
    expect(copied()).toBeNull();
  });

  it("on the full-screen program's screen, follows its cells as it redraws", async () => {
    const term = open({ rows: 4 });
    await show(term, "\x1b[?1049h\x1b[?1002h\x1b[H> pick this\r\nstatus 1");
    select(term, [0, 2], [0, 6]);
    expect(copied()).toBe("pick");
    // The status line ticks: the selection is untouched.
    await show(term, "\x1b[2;1H\x1b[2Kstatus 2");
    expect(document.getSelection()?.toString()).toBe("pick");
    // The program redraws the whole screen, the same words where they were.
    await show(term, "\x1b[2J\x1b[H> pick that\r\nstatus 3");
    expect(rowTexts(term).slice(0, 2)).toEqual(["> pick that", "status 3"]);
    expect(document.getSelection()?.toString()).toBe("pick");
    expect(copied()).toBe("pick");
  });

  it("follows its words through a resize that wraps them onto the next row", async () => {
    const term = open({ rows: 4, cols: 20 });
    await show(term, "resize me please\r\n");
    select(term, [0, 10], [0, 16]);
    // A phone turned: fewer columns, and fewer rows too.
    term.resize(8, 3);
    await rendered(term);
    // What is laid is what the grid shows now, and the words are on it.
    expect(rowTexts(term)).toEqual(["resize m", "e please", ""]);
    expect(document.getSelection()?.toString()).toBe("please");
    expect(copied()).toBe("please");
    // Back out to the first width: one row again, still on its words.
    term.resize(20, 4);
    await rendered(term);
    expect(rowTexts(term)[0]).toBe("resize me please");
    expect(document.getSelection()?.toString()).toBe("please");
    expect(copied()).toBe("please");
  });

  it("is cleared, visibly, when its line is trimmed from the history", async () => {
    const term = open({ rows: 2, scrollback: 1 });
    await show(term, "gone soon\r\nb");
    select(term, [0, 0], [0, 4]);
    await show(term, "\r\nc\r\nd\r\ne");
    expect(document.getSelection()?.isCollapsed ?? true).toBe(true);
    expect(copied()).toBeNull();
    expect(rowTexts(term)).toEqual(["d", "e"]);
  });

  it("finds the word under a finger from the grid's cells, past a wide character too", async () => {
    const term = open({});
    await show(term, "界 git status");
    gridAt(term, { left: 10, top: 20 });
    const at = (col: number) => wordCellsAt(term, 10 + col * 8 + 1, 25);
    // 界 takes two cells and the space one: "git" starts on the fourth.
    expect(at(4)).toEqual({ line: 0, start: 3, end: 6 });
    // The wide character's second cell is the character.
    expect(at(1)).toEqual({ line: 0, start: 0, end: 2 });
    expect(at(2)).toBeNull();
    expect(at(19)).toBeNull();
  });

  it("selects a pressed word from its cells after its row was laid again", async () => {
    const term = open({ rows: 4 });
    await show(term, "x\r\ny\r\nhello world");
    gridAt(term, { left: 0, top: 0 });
    // "world" on the third row, a finger on its "r".
    const word = holdWordAt(term, 8 * 8 + 2, 2 * ROW + 5);
    if (!word) throw new Error("no word under the finger");
    // Output scrolls the grid a row: every row is laid again under the press.
    const before = rowEls(term)[2].firstChild;
    await show(term, "\r\n1\r\n2");
    expect(before?.isConnected).toBe(false);
    expect(rowTexts(term)).toEqual(["y", "hello world", "1", "2"]);
    expect(word.select()).toBe(true);
    word.dispose();
    expect(document.getSelection()?.toString()).toBe("world");
    expect(copied()).toBe("world");
    // Nothing under a finger past the line's end.
    expect(holdWordAt(term, 15 * 8, 1 * ROW + 5)).toBeNull();
  });

  it("leaves the page when its terminal is disposed", async () => {
    const term = open({});
    await show(term, "x");
    const el = layer(term);
    term.dispose();
    opened.splice(opened.indexOf(term), 1);
    expect(el.isConnected).toBe(false);
  });
});
