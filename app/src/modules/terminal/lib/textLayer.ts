import type {
  IBufferCell,
  IBufferLine,
  IDisposable,
  IMarker,
  ITerminalAddon,
  Terminal,
} from "@xterm/xterm";
import { drawnCell, glyphSize } from "./cellSize";

/**
 * The phone selects text the way iOS does everywhere else: a long-press, two
 * handles to drag, and the system's Copy menu. None of that reaches a grid
 * drawn on a canvas, so this lays the grid's own text over it, one row per
 * row, cell for cell and invisible, for the system to select. The terminal's
 * own selection stays out of it: it would draw a second highlight, a row wide,
 * beside the system's. Every copy reads the system's (`selectedText`).
 *
 * While text is selected the rows hold still: output arriving or a scroll
 * would rewrite the words under the handles and drop the selection. They only
 * follow the history, so the selection stays on the words it was made on, and
 * catch up the moment it is gone.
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

/** A row as laid out. */
type RowText = {
  /** The next row carries on this line: no line break between them. */
  continues: boolean;
  /** What was laid out, to skip rows that did not change. */
  key: string;
};

type Held = {
  /** The first row's line, moved by xterm as history is trimmed. */
  marker: IMarker;
  buffer: "normal" | "alternate";
};

type Point = { row: number; offset: number };

const layers = new WeakMap<Terminal, TextLayerAddon>();

/**
 * The text selected in `term`: what the system selected over its grid, else
 * the terminal's own selection; "" when there is neither.
 */
export function selectedText(term: Terminal): string {
  return layers.get(term)?.selectedText() ?? term.getSelection();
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

/**
 * The word of a terminal's text under (x, y) inside `root`; null where there
 * is none. For a long-press the system leaves alone: while a text field has
 * the focus, its long-press belongs to that field.
 */
export function wordRangeAt(root: Element, x: number, y: number): Range | null {
  const doc = root.ownerDocument;
  const caret = doc.caretRangeFromPoint?.(x, y);
  const node = caret?.startContainer;
  if (!caret || !(node instanceof Text) || !root.contains(node)) return null;
  if (!layerOf(node)) return null;
  const text = node.data;
  const isWord = (c: string | undefined) => c !== undefined && /\S/.test(c);
  let start = caret.startOffset;
  // A point on a word's right half puts the caret after it.
  if (!isWord(text[start]) && isWord(text[start - 1])) start--;
  if (!isWord(text[start])) return null;
  while (start > 0 && isWord(text[start - 1])) start--;
  let end = start;
  while (end < text.length && isWord(text[end])) end++;
  const word = doc.createRange();
  word.setStart(node, start);
  word.setEnd(node, end);
  return word;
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
 * Lays one buffer line into `el`. Trailing blanks are left out, as a copy
 * leaves them, unless the line carries on into the next row.
 */
function layRow(
  el: HTMLElement,
  line: IBufferLine | undefined,
  continues: boolean,
  cell: IBufferCell,
  cellWidth: number,
  was: RowText | undefined,
): RowText {
  let length = line?.length ?? 0;
  if (line && !continues) {
    while (length > 0) {
      const c = line.getCell(length - 1, cell)?.getChars() ?? "";
      if (c !== "" && c !== " ") break;
      length--;
    }
  }
  const parts: (string | { text: string; width: number })[] = [];
  let run = "";
  let key = "";
  for (let x = 0; x < length; x++) {
    const c = line?.getCell(x, cell);
    const width = c?.getWidth() ?? 1;
    // The second half of a wide character: drawn by the first.
    if (width === 0) continue;
    const text = c?.getChars() || " ";
    if (width === 1 && ONE_CELL.test(text)) {
      run += text;
      key += text;
      continue;
    }
    if (run) parts.push(run);
    run = "";
    parts.push({ text, width });
    key += `\u0000${width}:${text}\u0000`;
  }
  if (run) parts.push(run);
  key += `|${cellWidth}|${continues}`;
  const laid = { continues, key };
  if (was?.key === key) return laid;
  const doc = el.ownerDocument;
  el.replaceChildren(
    ...parts.map((p) => {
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
  return laid;
}

/**
 * Loaded into every phone terminal after `open`; disposed with it. Throws
 * when the terminal has no screen, which only an unopened one lacks.
 */
export class TextLayerAddon implements ITerminalAddon {
  private term: Terminal | null = null;
  private layer: HTMLDivElement | null = null;
  private rowsEl: HTMLDivElement | null = null;
  private laid: RowText[] = [];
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
    doc.addEventListener("selectionchange", onSelection);
    doc.addEventListener("copy", onCopy);
    this.subs = [
      // Every change to what the grid shows ends in a render: output, a
      // scroll, a resize, a font, the other screen.
      term.onRender((e) => this.render(e.start, e.end)),
      {
        dispose: () => {
          doc.removeEventListener("selectionchange", onSelection);
          doc.removeEventListener("copy", onCopy);
        },
      },
    ];
    this.render(0, term.rows - 1);
  }

  dispose(): void {
    for (const s of this.subs) s.dispose();
    this.subs = [];
    this.held?.marker.dispose();
    this.held = null;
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
    const rows = this.rowsEl;
    if (!term || !layer || !rows) return;
    const refit = this.sizeToCells(term, layer);
    if (this.held) {
      this.place(term, rows);
      return;
    }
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
    const all = refit || resized;
    const from = all ? 0 : Math.max(0, start);
    const to = all ? term.rows - 1 : Math.min(term.rows - 1, end);
    const buffer = term.buffer.active;
    const cell = buffer.getNullCell();
    for (let i = from; i <= to; i++) {
      const y = buffer.viewportY + i;
      this.laid[i] = layRow(
        rows.children[i] as HTMLElement,
        buffer.getLine(y),
        buffer.getLine(y + 1)?.isWrapped === true,
        cell,
        this.cellWidth,
        this.laid[i],
      );
    }
  }

  /** Held rows move with the history they were laid from. */
  private place(term: Terminal, rows: HTMLDivElement): void {
    const held = this.held;
    if (!held || held.marker.isDisposed) return;
    const buffer = term.buffer.active;
    const shift =
      buffer.type === held.buffer ? held.marker.line - buffer.viewportY : 0;
    rows.style.transform = `translateY(${shift * this.cellHeight}px)`;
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

  private followSelection(): void {
    const term = this.term;
    if (!term) return;
    const selected = this.selected() !== null;
    if (selected && !this.held) {
      // A marker on the first row's line: xterm moves it as old lines are
      // trimmed away, which no row index does.
      const buffer = term.buffer.active;
      const top = buffer.viewportY - (buffer.baseY + buffer.cursorY);
      this.held = { marker: term.registerMarker(top), buffer: buffer.type };
    } else if (!selected && this.held) {
      this.held.marker.dispose();
      this.held = null;
      this.render(0, term.rows - 1);
    }
  }

  /**
   * The selected words as the rows hold them, null when none are: a line the
   * grid wrapped comes back whole, and trailing blanks go, as a terminal's
   * own copy gives them.
   */
  selectedText(): string | null {
    const ends = this.selected();
    const rows = this.rowsEl;
    if (!ends || !rows) return null;
    const { start, end } = ends;
    let text = "";
    for (let r = start.row; r <= end.row; r++) {
      const all = rows.children[r]?.textContent ?? "";
      const piece = all.slice(
        r === start.row ? start.offset : 0,
        r === end.row ? end.offset : all.length,
      );
      if (r === end.row) text += piece;
      else if (this.laid[r]?.continues) text += piece;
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
}
