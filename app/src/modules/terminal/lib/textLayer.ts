import type {
  IBufferCell,
  IBufferLine,
  IDisposable,
  IMarker,
  ITerminalAddon,
  Terminal,
} from "@xterm/xterm";
import { drawnCell, glyphSize } from "./cellSize";
import { writeTerminalClipboard } from "./terminalClipboard";
import { heldSelectionText } from "./touchSelection";

/**
 * The phone selects text the way iOS does everywhere else: a long-press, two
 * handles to drag, and the system's Copy menu. None of that reaches a grid
 * drawn on a canvas, so this lays the grid's own text over it, one row per
 * row, cell for cell and invisible, for the system to select. The terminal's
 * own selection stays out of it: it would draw a second highlight, a row wide,
 * beside the system's.
 *
 * A selection belongs to the grid's CELLS, never to the text nodes showing
 * them: rows are laid again whenever what they show changes, and a node a
 * selection pointed into is gone with them. So every selection is kept as two
 * cell positions in the buffer, the page's selection is drawn from them after
 * every relayout, and a copy reads the cells as they are now. A copy is
 * therefore always the text the highlight stands on.
 *
 * While text is selected the rows hold still and only follow the history, so
 * output arriving or a scroll moves the words under the handles without
 * replacing them. A row under the selection that changes is laid again in
 * place and the selection drawn again on its cells; one whose words are gone
 * (erased, trimmed from the history, the other screen shown) clears it.
 */

/** The layer's class: the phone's selection rules (`phoneSelect.css`) name it. */
export const TEXT_LAYER_CLASS = "hylla-term-text";

const ROW_ATTR = "data-term-row";
const ROW_HEIGHT_VAR = "--term-text-row";

/** What every monospace font draws one cell wide; anything else gets a box. */
const ONE_CELL = /^[\x20-\x7e]$/;

/**
 * How far from either end of a selection a finger still lands on its handle,
 * in CSS px: a fingertip, and the system draws the handle outside the text.
 */
const HANDLE_REACH_PX = 44;

type Part = string | { text: string; width: number };

/** A buffer line as text laid cell for cell. */
type LineText = {
  parts: Part[];
  text: string;
  /**
   * The cell each offset of `text` starts on, one more for its end. Every
   * unit of a character a box holds carries that character's cell.
   */
  cols: number[];
  /** The next row carries on this line: no line break between them. */
  continues: boolean;
  /** What was laid out, to skip rows that did not change. */
  key: string;
};

type BufferKind = "normal" | "alternate";

/**
 * A line of the active buffer, kept as the history moves. In the normal
 * buffer a marker, which xterm moves as lines are trimmed, inserted or
 * reflowed; the other screen has no history and its lines never move.
 */
type LineRef = { marker: IMarker } | { y: number };

/**
 * A cell, as its distance into the line it belongs to, unwrapped: a resize
 * rewraps a line, and a cell keeps its distance into it where its row and
 * column do not.
 */
type Anchor = { first: LineRef; off: number };

type CellPos = { line: number; col: number };

type Held = {
  buffer: BufferKind;
  start: Anchor;
  end: Anchor;
  /** The line the first row was laid from. */
  top: LineRef;
  /** The grid the rows were laid for: another one lays them all again. */
  cols: number;
  rows: number;
  /** The page's selection as last drawn or seen, in row and offset. */
  shown: { start: Point; end: Point } | null;
};

type Point = { row: number; offset: number };

const layers = new WeakMap<Terminal, TextLayerAddon>();

/**
 * The text selected in `term`: what the system selected over its grid, else
 * a touch selection held in the terminal's own, else the terminal's own
 * selection; "" when there is none. The held one is asked first because
 * xterm may have dropped its copy of it a moment ago.
 */
export function selectedText(term: Terminal): string {
  return (
    layers.get(term)?.selectedText() ??
    heldSelectionText(term) ??
    term.getSelection()
  );
}

/**
 * A hardware keyboard's Cmd+C on the phone, as the keys sheet's Cmd C copies:
 * with Shift, Ctrl or Option it is another key.
 */
function isPhoneCopyKey(e: KeyboardEvent): boolean {
  return (
    e.type === "keydown" &&
    e.metaKey &&
    !e.ctrlKey &&
    !e.altKey &&
    !e.shiftKey &&
    (e.code === "KeyC" || e.key === "c" || e.key === "C")
  );
}

/**
 * For a phone terminal's key handler: copies `term`'s selection on a hardware
 * Cmd+C typed into it; true when it did, and the key is then spent. iPadOS
 * fires no copy event while the terminal's textarea holds only a caret, so
 * the text is written inside the key, as the keys sheet writes it. With
 * nothing selected the key stays WebKit's.
 */
export function copyOnPhoneKey(term: Terminal, e: KeyboardEvent): boolean {
  if (!isPhoneCopyKey(e)) return false;
  const text = selectedText(term);
  if (!text) return false;
  void writeTerminalClipboard(text);
  e.preventDefault();
  return true;
}

function layerOf(node: Node | null): Element | null {
  const el = node instanceof Element ? node : (node?.parentElement ?? null);
  return el?.closest(`.${TEXT_LAYER_CLASS}`) ?? null;
}

/** The page's selection when it is text of a terminal inside `root`. */
export function selectionIn(root: Element): Range | null {
  const sel = root.ownerDocument.getSelection();
  if (!sel || sel.isCollapsed || sel.rangeCount === 0) return null;
  const range = sel.getRangeAt(0);
  const layer = layerOf(range.startContainer) ?? layerOf(range.endContainer);
  return layer && root.contains(layer) ? range : null;
}

/** A word's cells in `term`'s active buffer; `end` is the cell after it. */
export type WordCells = { line: number; start: number; end: number };

/**
 * The word the grid draws under (x, y), from the buffer's own cells; null
 * where there is none, as past a line's end.
 */
export function wordCellsAt(
  term: Terminal,
  x: number,
  y: number,
): WordCells | null {
  const screen = term.element?.querySelector(".xterm-screen");
  if (!screen) return null;
  const r = screen.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return null;
  const col = Math.floor((x - r.left) / (r.width / term.cols));
  const row = Math.floor((y - r.top) / (r.height / term.rows));
  if (col < 0 || col >= term.cols || row < 0 || row >= term.rows) return null;
  const buffer = term.buffer.active;
  const lineNo = buffer.viewportY + row;
  const line = buffer.getLine(lineNo);
  if (!line) return null;
  const cell = buffer.getNullCell();
  const isWord = (c: number): boolean => {
    if (c < 0 || c >= line.length) return false;
    const at = line.getCell(c, cell);
    if (!at) return false;
    // The second half of a wide character is the character.
    if (at.getWidth() === 0) return isWord(c - 1);
    return /\S/.test(at.getChars());
  };
  if (!isWord(col)) return null;
  let start = col;
  while (isWord(start - 1)) start--;
  let end = col + 1;
  while (isWord(end)) end++;
  return { line: lineNo, start, end };
}

/** A pressed word's cells, kept on them until it is selected or let go. */
export type HeldWord = {
  /** Selects the word where it is now; false when it is not on screen. */
  select(): boolean;
  dispose(): void;
};

/**
 * The word under (x, y) of a terminal with its text laid over it, held by its
 * cells: rows laid again before the finger lifts take nothing from it.
 */
export function holdWordAt(
  term: Terminal,
  x: number,
  y: number,
): HeldWord | null {
  const layer = layers.get(term);
  const word = wordCellsAt(term, x, y);
  if (!layer || !word) return null;
  return layer.holdCells(word);
}

/**
 * Whether a finger at (x, y) lands on a handle of text selected in a terminal
 * inside `root`: that drag widens the selection and must not scroll.
 */
export function selectionHandleNear(root: Element, x: number, y: number) {
  const range = selectionIn(root);
  if (!range) return false;
  const rects = Array.from(range.getClientRects()).filter(
    (r) => r.width > 0 || r.height > 0,
  );
  const first = rects[0];
  const last = rects[rects.length - 1];
  if (!first || !last) return false;
  const near = (edge: number, top: number, bottom: number) =>
    Math.abs(x - edge) <= HANDLE_REACH_PX &&
    y >= top - HANDLE_REACH_PX &&
    y <= bottom + HANDLE_REACH_PX;
  return (
    near(first.left, first.top, first.bottom) ||
    near(last.right, last.top, last.bottom)
  );
}

/**
 * One buffer line as it is laid. Trailing blanks are left out, as a copy
 * leaves them, unless the line carries on into the next row.
 */
function lineText(
  line: IBufferLine | undefined,
  continues: boolean,
  cell: IBufferCell,
  cellWidth: number,
): LineText {
  let length = line?.length ?? 0;
  if (line && !continues) {
    while (length > 0) {
      const c = line.getCell(length - 1, cell)?.getChars() ?? "";
      if (c !== "" && c !== " ") break;
      length--;
    }
  }
  const parts: Part[] = [];
  const cols: number[] = [];
  let run = "";
  let text = "";
  let key = "";
  let next = 0;
  for (let x = 0; x < length; x++) {
    const c = line?.getCell(x, cell);
    const width = c?.getWidth() ?? 1;
    // The second half of a wide character: drawn by the first.
    if (width === 0) continue;
    const chars = c?.getChars() || " ";
    for (let i = 0; i < chars.length; i++) cols.push(x);
    text += chars;
    next = x + width;
    if (width === 1 && ONE_CELL.test(chars)) {
      run += chars;
      key += chars;
      continue;
    }
    if (run) parts.push(run);
    run = "";
    parts.push({ text: chars, width });
    key += `\u0000${width}:${chars}\u0000`;
  }
  if (run) parts.push(run);
  cols.push(next);
  key += `|${cellWidth}|${continues}`;
  return { parts, text, cols, continues, key };
}

/** Whether `offset` falls between two characters of a laid line. */
function boundary(laid: LineText, offset: number): boolean {
  return (
    offset === 0 ||
    offset === laid.text.length ||
    laid.cols[offset] !== laid.cols[offset - 1]
  );
}

/**
 * The offset a selection end on cell `col` takes in a laid line: a start
 * takes in a character it lands inside, an end takes in one it ends inside.
 */
function offsetOf(laid: LineText, col: number, isEnd: boolean): number {
  const n = laid.text.length;
  if (isEnd) {
    for (let k = 0; k <= n; k++) {
      if (boundary(laid, k) && laid.cols[k] >= col) return k;
    }
    return n;
  }
  let at = 0;
  for (let k = 0; k <= n; k++) {
    if (!boundary(laid, k)) continue;
    if (laid.cols[k] > col) break;
    at = k;
  }
  return at;
}

/** Puts `laid` into `el`, unless `was` already laid the same; true when it did. */
function layRow(
  el: HTMLElement,
  laid: LineText,
  was: LineText | undefined,
  cellWidth: number,
): boolean {
  if (was?.key === laid.key) return false;
  const doc = el.ownerDocument;
  el.replaceChildren(
    ...laid.parts.map((p) => {
      if (typeof p === "string") return doc.createTextNode(p);
      // A glyph the font may draw at any width keeps its cells' width, so
      // every character after it stays over its own cell.
      const box = doc.createElement("span");
      box.style.display = "inline-block";
      box.style.width = `${p.width * cellWidth}px`;
      box.textContent = p.text;
      return box;
    }),
  );
  return true;
}

/** The DOM position `offset` characters into `row`'s text. */
function domPoint(row: Element, offset: number): [Node, number] {
  const walk = row.ownerDocument.createTreeWalker(row, NodeFilter.SHOW_TEXT);
  let left = offset;
  let last: Node | null = null;
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const len = n.textContent?.length ?? 0;
    if (left <= len) return [n, left];
    left -= len;
    last = n;
  }
  if (last) return [last, last.textContent?.length ?? 0];
  return [row, 0];
}

const samePoint = (a: Point, b: Point) =>
  a.row === b.row && a.offset === b.offset;

/**
 * Loaded into every phone terminal after `open`; disposed with it. Throws
 * when the terminal has no screen, which only an unopened one lacks.
 */
export class TextLayerAddon implements ITerminalAddon {
  private term: Terminal | null = null;
  private layer: HTMLDivElement | null = null;
  private rowsEl: HTMLDivElement | null = null;
  private laid: LineText[] = [];
  /** Where the rows were last laid from while nothing was selected. */
  private laidTop = 0;
  private laidBuffer: BufferKind = "normal";
  private held: Held | null = null;
  private style = "";
  private cellWidth = 0;
  private cellHeight = 0;
  private subs: IDisposable[] = [];

  activate(term: Terminal): void {
    const screen = term.element?.querySelector<HTMLElement>(".xterm-screen");
    if (!screen) {
      throw new Error(
        "the terminal has no screen to lay its text over: load the text layer after open",
      );
    }
    const doc = screen.ownerDocument;
    const layer = doc.createElement("div");
    layer.className = TEXT_LAYER_CLASS;
    // The grid's own accessibility (xterm's screen reader mode) speaks for
    // it; this copy is for the finger only and would be read twice.
    layer.setAttribute("aria-hidden", "true");
    layer.style.cssText =
      "position:absolute;inset:0;z-index:5;overflow:hidden;color:transparent;white-space:pre;font-kerning:none;font-variant-ligatures:none;";
    const rows = doc.createElement("div");
    rows.setAttribute("data-term-rows", "");
    layer.append(rows);
    screen.append(layer);
    this.term = term;
    this.layer = layer;
    this.rowsEl = rows;
    layers.set(term, this);

    const onSelection = () => this.followSelection();
    const onCopy = (e: ClipboardEvent) => this.copy(e);
    const onKey = (e: KeyboardEvent) => this.copyKey(e);
    doc.addEventListener("selectionchange", onSelection);
    doc.addEventListener("copy", onCopy);
    doc.addEventListener("keydown", onKey);
    this.subs = [
      // Every change to what the grid shows ends in a render: output, a
      // scroll, a resize, a font, the other screen.
      term.onRender((e) => this.render(e.start, e.end)),
      {
        dispose: () => {
          doc.removeEventListener("selectionchange", onSelection);
          doc.removeEventListener("copy", onCopy);
          doc.removeEventListener("keydown", onKey);
        },
      },
    ];
    this.render(0, term.rows - 1);
  }

  dispose(): void {
    for (const s of this.subs) s.dispose();
    this.subs = [];
    this.letGo();
    this.layer?.remove();
    this.layer = null;
    this.rowsEl = null;
    if (this.term) layers.delete(this.term);
    this.term = null;
  }

  /** Font, row height and letter spacing that put each character on its cell. */
  private sizeToCells(term: Terminal, layer: HTMLDivElement): boolean {
    const cell = drawnCell(term);
    const glyph = glyphSize(term);
    const o = term.options;
    const width = cell?.width ?? 0;
    const height = cell?.height ?? 0;
    const spacing = cell && glyph ? cell.width - glyph.width : 0;
    const style = `${o.fontFamily}|${o.fontSize}|${o.fontWeight}|${width}|${height}|${spacing}`;
    if (style === this.style) return false;
    this.style = style;
    this.cellWidth = width;
    this.cellHeight = height;
    layer.style.fontFamily = o.fontFamily ?? "";
    layer.style.fontSize = `${o.fontSize ?? 0}px`;
    layer.style.fontWeight = String(o.fontWeight ?? "normal");
    layer.style.lineHeight = `${height}px`;
    layer.style.letterSpacing = `${spacing}px`;
    layer.style.setProperty(ROW_HEIGHT_VAR, `${height}px`);
    return true;
  }

  private render(start: number, end: number): void {
    const term = this.term;
    const layer = this.layer;
    if (!term || !layer || !this.rowsEl) return;
    const refit = this.sizeToCells(term, layer);
    // A selection the system made since the last event is held before any
    // row under it is laid again.
    if (!this.held) this.followSelection();
    if (this.held) {
      this.renderHeld(start, end, refit);
      return;
    }
    this.layViewport(start, end, refit);
  }

  /** Lays rows [start, end] from the lines the grid shows; all of them with `all`. */
  private layViewport(start: number, end: number, all: boolean): void {
    const term = this.term;
    const rows = this.rowsEl;
    if (!term || !rows) return;
    rows.style.transform = "";
    const doc = rows.ownerDocument;
    const resized = rows.children.length !== term.rows;
    while (rows.children.length < term.rows) {
      const row = doc.createElement("div");
      row.setAttribute(ROW_ATTR, String(rows.children.length));
      // Only as wide as its text: a press past a line's end lands on no
      // text, and stays the terminal's own long-press.
      row.style.cssText = `width:fit-content;height:var(${ROW_HEIGHT_VAR})`;
      rows.append(row);
    }
    while (rows.children.length > term.rows) rows.lastElementChild?.remove();
    this.laid.length = Math.min(this.laid.length, term.rows);
    const every = all || resized;
    const from = every ? 0 : Math.max(0, start);
    const to = every ? term.rows - 1 : Math.min(term.rows - 1, end);
    const buffer = term.buffer.active;
    for (let i = from; i <= to; i++) {
      this.layLine(i, buffer.viewportY + i);
    }
    this.laidTop = buffer.viewportY;
    this.laidBuffer = buffer.type;
  }

  /** Lays buffer line `y` into row `row`; true when the row changed. */
  private layLine(row: number, y: number): boolean {
    const term = this.term;
    const el = this.rowsEl?.children[row];
    if (!term || !(el instanceof HTMLElement)) return false;
    const buffer = term.buffer.active;
    const laid = lineText(
      buffer.getLine(y),
      buffer.getLine(y + 1)?.isWrapped === true,
      buffer.getNullCell(),
      this.cellWidth,
    );
    const changed = layRow(el, laid, this.laid[row], this.cellWidth);
    this.laid[row] = laid;
    return changed;
  }

  private renderHeld(start: number, end: number, refit: boolean): void {
    const term = this.term;
    const held = this.held;
    if (!term || !held) return;
    const buffer = term.buffer.active;
    // The other screen shows other words: these are not on it.
    if (buffer.type !== held.buffer) {
      this.clear();
      return;
    }
    const top = this.lineOf(held.top);
    if (
      refit ||
      top === null ||
      term.cols !== held.cols ||
      term.rows !== held.rows
    ) {
      this.rehold();
      return;
    }
    const s = this.cellOf(held.start, false);
    const e = this.cellOf(held.end, true);
    if (!s || !e) {
      this.clear();
      return;
    }
    let touched = false;
    for (let i = Math.max(0, start); i <= Math.min(term.rows - 1, end); i++) {
      const y = buffer.viewportY + i;
      const row = y - top;
      if (row < 0 || row >= held.rows) continue;
      if (this.layLine(row, y) && y >= s.line && y <= e.line) touched = true;
    }
    this.place(top);
    if (touched) this.draw();
  }

  /** Held rows move with the history they were laid from. */
  private place(top: number): void {
    const term = this.term;
    const rows = this.rowsEl;
    if (!term || !rows) return;
    const shift = top - term.buffer.active.viewportY;
    rows.style.transform = shift
      ? `translateY(${shift * this.cellHeight}px)`
      : "";
  }

  /**
   * Lays every row from the lines the grid shows now and draws the selection
   * on them again: after a resize, a new cell size, or the line the rows were
   * held from going.
   */
  private rehold(): void {
    const term = this.term;
    const held = this.held;
    if (!term || !held) return;
    this.layViewport(0, term.rows - 1, true);
    this.dropRef(held.top);
    held.top = this.refTo(this.laidTop);
    held.cols = term.cols;
    held.rows = term.rows;
    this.draw();
  }

  /** The selection gone from the page and from here. */
  private clear(): void {
    this.letGo();
    this.layer?.ownerDocument.getSelection()?.removeAllRanges();
    const term = this.term;
    if (term) this.layViewport(0, term.rows - 1, true);
  }

  private letGo(): void {
    const held = this.held;
    if (!held) return;
    this.held = null;
    this.dropRef(held.top);
    this.dropRef(held.start.first);
    this.dropRef(held.end.first);
  }

  private refTo(y: number): LineRef {
    const term = this.term;
    if (!term || term.buffer.active.type === "alternate") return { y };
    const buffer = term.buffer.active;
    return { marker: term.registerMarker(y - (buffer.baseY + buffer.cursorY)) };
  }

  private dropRef(ref: LineRef): void {
    if ("marker" in ref) ref.marker.dispose();
  }

  private lineOf(ref: LineRef): number | null {
    if (!("marker" in ref)) return ref.y;
    return ref.marker.isDisposed ? null : ref.marker.line;
  }

  /** The cell (line, col) of the active buffer, kept by its distance into its line. */
  private anchor(line: number, col: number): Anchor {
    const term = this.term as Terminal;
    const buffer = term.buffer.active;
    let first = line;
    while (first > 0 && buffer.getLine(first)?.isWrapped) first--;
    return { first: this.refTo(first), off: (line - first) * term.cols + col };
  }

  /** Where `a` is in the grid as it is now; null once its line is gone. */
  private cellOf(a: Anchor, isEnd: boolean): CellPos | null {
    const term = this.term;
    const first = this.lineOf(a.first);
    if (!term || first === null) return null;
    const cols = term.cols;
    // An end on a row's last cell stays on that row, not the next one's start.
    if (isEnd && a.off > 0) {
      const p = a.off - 1;
      return { line: first + Math.floor(p / cols), col: (p % cols) + 1 };
    }
    return { line: first + Math.floor(a.off / cols), col: a.off % cols };
  }

  /** The selection's ends inside the rows; null when none is here. */
  private selected(): { start: Point; end: Point } | null {
    const layer = this.layer;
    const rows = this.rowsEl;
    const sel = layer?.ownerDocument.getSelection();
    if (!layer || !rows || !sel || sel.isCollapsed || sel.rangeCount === 0) {
      return null;
    }
    const range = sel.getRangeAt(0);
    const inStart = layer.contains(range.startContainer);
    const inEnd = layer.contains(range.endContainer);
    if (!inStart && !inEnd) return null;
    const count = rows.children.length;
    if (count === 0) return null;
    const lastLength = rows.children[count - 1]?.textContent?.length ?? 0;
    // An end outside the layer stops at the layer's edge.
    const start = inStart
      ? this.point(range.startContainer, range.startOffset)
      : { row: 0, offset: 0 };
    const end = inEnd
      ? this.point(range.endContainer, range.endOffset)
      : { row: count - 1, offset: lastLength };
    return { start, end };
  }

  private point(node: Node, offset: number): Point {
    const rows = this.rowsEl as HTMLDivElement;
    const count = rows.children.length;
    const el = node instanceof Element ? node : node.parentElement;
    const row = el?.closest(`[${ROW_ATTR}]`);
    if (row && rows.contains(row)) {
      const r = row.ownerDocument.createRange();
      r.setStart(row, 0);
      r.setEnd(node, offset);
      return {
        row: Number(row.getAttribute(ROW_ATTR)),
        offset: r.toString().length,
      };
    }
    // Between rows, or before them: the start of the row after.
    if (node === rows && offset < count) return { row: offset, offset: 0 };
    if (node === this.layer && offset === 0) return { row: 0, offset: 0 };
    // After them: the end of the last.
    const last = rows.children[count - 1];
    return { row: count - 1, offset: last?.textContent?.length ?? 0 };
  }

  /** The cell a point of the rows stands on, kept by its distance into its line. */
  private anchorAt(p: Point, top: number): Anchor {
    const laid = this.laid[p.row];
    const offset = Math.min(p.offset, laid?.text.length ?? 0);
    return this.anchor(top + p.row, laid?.cols[offset] ?? 0);
  }

  /** Takes the page's selection as the system left it. */
  private followSelection(): void {
    const term = this.term;
    if (!term) return;
    const pts = this.selected();
    const held = this.held;
    if (!pts) {
      if (held) this.release();
      return;
    }
    if (!held) {
      // Laid from the screen that is gone: these words are not on it.
      if (this.laidBuffer !== term.buffer.active.type) return;
      const top = this.laidTop;
      this.held = {
        buffer: this.laidBuffer,
        start: this.anchorAt(pts.start, top),
        end: this.anchorAt(pts.end, top),
        top: this.refTo(top),
        cols: term.cols,
        rows: term.rows,
        shown: pts,
      };
      return;
    }
    const top = this.lineOf(held.top);
    if (top === null) return;
    // Only an end the system moved is taken: one drawn clipped at the rows'
    // edge keeps its cell past it.
    if (!held.shown || !samePoint(pts.start, held.shown.start)) {
      this.dropRef(held.start.first);
      held.start = this.anchorAt(pts.start, top);
    }
    if (!held.shown || !samePoint(pts.end, held.shown.end)) {
      this.dropRef(held.end.first);
      held.end = this.anchorAt(pts.end, top);
    }
    held.shown = pts;
  }

  /** Let go by the person: the rows show the grid as it is now. */
  private release(): void {
    this.letGo();
    const term = this.term;
    if (term) this.layViewport(0, term.rows - 1, true);
  }

  /**
   * Draws the held selection on its cells as the rows hold them now; clears
   * it when none of them is in the rows or nothing is left under it.
   */
  private draw(): void {
    const held = this.held;
    const sel = this.layer?.ownerDocument.getSelection();
    if (!held || !sel) return;
    const drawn = this.rangeOf(held);
    if (!drawn) {
      this.clear();
      return;
    }
    held.shown = drawn.shown;
    sel.removeAllRanges();
    sel.addRange(drawn.range);
  }

  /** The held selection's range in the rows; null when nothing of it is there. */
  private rangeOf(
    held: Held,
  ): { range: Range; shown: { start: Point; end: Point } } | null {
    const rows = this.rowsEl;
    if (!rows) return null;
    const top = this.lineOf(held.top);
    const s = this.cellOf(held.start, false);
    const e = this.cellOf(held.end, true);
    if (top === null || !s || !e) return null;
    const count = rows.children.length;
    const startRow = s.line - top;
    const endRow = e.line - top;
    if (endRow < 0 || startRow >= count) return null;
    const start: Point =
      startRow < 0
        ? { row: 0, offset: 0 }
        : {
            row: startRow,
            offset: this.laid[startRow]
              ? offsetOf(this.laid[startRow], s.col, false)
              : 0,
          };
    const lastRow = Math.min(endRow, count - 1);
    const lastLaid = this.laid[lastRow];
    const end: Point = {
      row: lastRow,
      offset: !lastLaid
        ? 0
        : endRow >= count
          ? lastLaid.text.length
          : offsetOf(lastLaid, e.col, true),
    };
    if (
      start.row > end.row ||
      (start.row === end.row && start.offset >= end.offset)
    ) {
      return null;
    }
    const startEl = rows.children[start.row];
    const endEl = rows.children[end.row];
    if (!startEl || !endEl) return null;
    const range = rows.ownerDocument.createRange();
    range.setStart(...domPoint(startEl, start.offset));
    range.setEnd(...domPoint(endEl, end.offset));
    return range.collapsed ? null : { range, shown: { start, end } };
  }

  /** Selects cells of the grid as the system would; false when none is on screen. */
  private selectCells(word: { first: LineRef; start: number; end: number }) {
    const term = this.term;
    const line = this.lineOf(word.first);
    if (!term || line === null) return false;
    this.letGo();
    // Rows laid from the grid as it is now, the selection drawn on them.
    this.layViewport(0, term.rows - 1, true);
    this.held = {
      buffer: term.buffer.active.type,
      start: this.anchor(line, word.start),
      end: this.anchor(line, word.end),
      top: this.refTo(this.laidTop),
      cols: term.cols,
      rows: term.rows,
      shown: null,
    };
    this.draw();
    return this.held !== null;
  }

  /** A word's cells, held from now until it is selected or let go. */
  holdCells(word: WordCells): HeldWord {
    const term = this.term;
    const buffer = term?.buffer.active.type;
    const first = this.refTo(word.line);
    let live = true;
    const dispose = () => {
      if (!live) return;
      live = false;
      this.dropRef(first);
    };
    return {
      select: () => {
        // Its screen is gone: the word is not on the one shown.
        if (!live || !this.term || this.term.buffer.active.type !== buffer) {
          return false;
        }
        return this.selectCells({ first, start: word.start, end: word.end });
      },
      dispose,
    };
  }

  /**
   * The selected words as the grid holds them now, null when none are: a line
   * the grid wrapped comes back whole, and trailing blanks go, as a
   * terminal's own copy gives them.
   */
  selectedText(): string | null {
    this.followSelection();
    const term = this.term;
    const held = this.held;
    if (!term || !held || !this.selected()) return null;
    const buffer = term.buffer.active;
    if (buffer.type !== held.buffer) return null;
    const s = this.cellOf(held.start, false);
    const e = this.cellOf(held.end, true);
    if (!s || !e) return null;
    const cell = buffer.getNullCell();
    let text = "";
    for (let y = s.line; y <= e.line; y++) {
      const laid = lineText(
        buffer.getLine(y),
        buffer.getLine(y + 1)?.isWrapped === true,
        cell,
        this.cellWidth,
      );
      const from = y === s.line ? offsetOf(laid, s.col, false) : 0;
      const to = y === e.line ? offsetOf(laid, e.col, true) : laid.text.length;
      const piece = laid.text.slice(from, Math.max(from, to));
      if (y === e.line) text += piece;
      else if (laid.continues) text += piece;
      else text += `${piece.replace(/\s+$/, "")}\n`;
    }
    return text;
  }

  private copy(e: ClipboardEvent): void {
    const text = this.selectedText();
    if (text === null || !e.clipboardData) return;
    e.clipboardData.setData("text/plain", text);
    e.preventDefault();
  }

  /**
   * A hardware Cmd+C with this layer's text selected. iPadOS fires no copy
   * event for it when nothing editable has focus, so the text is written
   * here, inside the key. A key typed into this terminal is its key
   * handler's (`copyOnPhoneKey`), and one another handler took is left alone.
   */
  private copyKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || !isPhoneCopyKey(e)) return;
    if (this.term && e.target === this.term.textarea) return;
    const text = this.selectedText();
    if (!text) return;
    void writeTerminalClipboard(text);
    e.preventDefault();
  }
}
