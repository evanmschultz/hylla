import type {
  IBufferRange,
  IDisposable,
  IMarker,
  Terminal,
} from "@xterm/xterm";
import { writeTerminalClipboard } from "./terminalClipboard";

/**
 * Touch selection in a phone terminal, drawn by the app in xterm's own
 * selection model: the same highlight a mouse drag makes on the Mac. A hold
 * on a word starts it; two handles drawn by the app widen it; a bar offers
 * Copy and Select all; a tap elsewhere ends it. It does not depend on the
 * program in the terminal or on what iOS decides.
 *
 * The selection is held here as two cells of the buffer, never as xterm's
 * selection: xterm drops its own when the grid's rows change, when a key is
 * typed, or when a program asks for the mouse. After every render the held
 * cells are drawn again if xterm no longer shows them. Output that rewrites
 * or empties the selected rows never ends it; only a person does.
 */

/** A finger held this long, and still, is a long-press. */
export const LONG_PRESS_MS = 500;
/** A finger drifting further than this is a scroll, not a press or a tap. */
export const TOUCH_SLOP_PX = 10;
/** While a handle waits at an edge, the terminal scrolls one row this often. */
export const EDGE_STEP_MS = 80;

/**
 * A boundary between cells in the active buffer. `line` counts from the top
 * of the history; `col` runs from 0 to the grid's width, which is a row's end.
 */
export type Cell = { line: number; col: number };

/** A word's cells, as `wordCellsAt` finds them; `end` is the cell after it. */
export type WordCells = { line: number; start: number; end: number };

/** Which of the two held ends. They swap order freely as a handle passes. */
export type End = "a" | "b";

export type Box = { left: number; top: number; right: number; bottom: number };

/** Where the grid is drawn on the page, and which lines it shows. */
export type Grid = { box: Box; cols: number; rows: number; viewportY: number };

export function compareCells(a: Cell, b: Cell): number {
  return a.line - b.line || a.col - b.col;
}

export function inOrder(a: Cell, b: Cell): { start: Cell; end: Cell } {
  return compareCells(a, b) <= 0 ? { start: a, end: b } : { start: b, end: a };
}

/** xterm's `select(column, row, length)` for the cells from `start` to `end`. */
export function selectArgs(
  start: Cell,
  end: Cell,
  cols: number,
): { column: number; row: number; length: number } {
  return {
    column: start.col,
    row: start.line,
    length: (end.line - start.line) * cols + end.col - start.col,
  };
}

/**
 * Whether xterm shows exactly the cells from `start` to `end`. Compared as
 * distances into the buffer: xterm says a row's end as the next row's start.
 */
export function showsCells(
  pos: IBufferRange | undefined,
  start: Cell,
  end: Cell,
  cols: number,
): boolean {
  if (!pos) return false;
  return (
    pos.start.y * cols + pos.start.x === start.line * cols + start.col &&
    pos.end.y * cols + pos.end.x === end.line * cols + end.col
  );
}

/** The cell boundary nearest (x, y), inside the grid's rows. */
export function cellAt(grid: Grid, x: number, y: number): Cell {
  const { box, cols, rows } = grid;
  const w = (box.right - box.left) / cols;
  const h = (box.bottom - box.top) / rows;
  const row = Math.min(rows - 1, Math.max(0, Math.floor((y - box.top) / h)));
  const col = Math.min(cols, Math.max(0, Math.round((x - box.left) / w)));
  return { line: grid.viewportY + row, col };
}

/** Where a boundary is drawn: its x, its row's top and bottom, and if shown. */
export function pointOf(
  grid: Grid,
  cell: Cell,
): { x: number; top: number; bottom: number; shown: boolean } {
  const { box, cols, rows } = grid;
  const w = (box.right - box.left) / cols;
  const h = (box.bottom - box.top) / rows;
  const row = cell.line - grid.viewportY;
  const top = box.top + row * h;
  return {
    x: box.left + cell.col * w,
    top,
    bottom: top + h,
    shown: row >= 0 && row < rows,
  };
}

/**
 * Which way a handle at `y` scrolls the terminal: back (-1) within a row of
 * the visible top, on (1) within a row of the visible bottom, else 0. One
 * row a step, so the speed is bounded by the step's time alone.
 */
export function edgeStep(
  y: number,
  band: { top: number; bottom: number },
  rowHeight: number,
): -1 | 0 | 1 {
  if (!(rowHeight > 0)) return 0;
  if (y < band.top + rowHeight) return -1;
  if (y > band.bottom - rowHeight) return 1;
  return 0;
}

/**
 * Where the Copy bar goes: above the selection, else below it, else inside
 * `band` over it; always inside `band` and the window, `gap` from each edge.
 * `room` keeps it clear of the handle drawn past the selection's edge.
 */
export function placeBar(
  sel: Box,
  bar: { width: number; height: number },
  band: Box,
  gap: number,
  room: number,
): { left: number; top: number } {
  const above = sel.top - room - gap - bar.height;
  const below = sel.bottom + room + gap;
  let top: number;
  if (above >= band.top + gap) top = above;
  else if (below + bar.height <= band.bottom - gap) top = below;
  else top = band.top + gap;
  top = Math.min(top, band.bottom - gap - bar.height);
  top = Math.max(top, band.top + gap);
  const middle = (sel.left + sel.right) / 2;
  const minLeft = band.left + gap;
  const maxLeft = band.right - gap - bar.width;
  const left = Math.max(minLeft, Math.min(middle - bar.width / 2, maxLeft));
  return { left, top };
}

/** The grid as drawn now; null before it has a size. */
export function gridOf(term: Terminal): Grid | null {
  const screen = term.element?.querySelector(".xterm-screen");
  if (!screen) return null;
  const r = screen.getBoundingClientRect();
  if (!(r.width > 0) || !(r.height > 0)) return null;
  return {
    box: { left: r.left, top: r.top, right: r.right, bottom: r.bottom },
    cols: term.cols,
    rows: term.rows,
    viewportY: term.buffer.active.viewportY,
  };
}

/**
 * The part of the grid a person can see: inside the pane that scrolls it,
 * and above what covers the page's bottom, as the keyboard does.
 */
export function visibleBand(term: Terminal, grid: Grid): Box {
  let { left, top, right, bottom } = grid.box;
  const pane = term.element?.closest("[data-phone-scroll]");
  if (pane) {
    const p = pane.getBoundingClientRect();
    left = Math.max(left, p.left);
    top = Math.max(top, p.top);
    right = Math.min(right, p.right);
    bottom = Math.min(bottom, p.bottom);
  }
  const vv = window.visualViewport;
  const pageTop = vv ? vv.offsetTop : 0;
  const pageBottom = vv ? vv.offsetTop + vv.height : window.innerHeight;
  top = Math.max(top, pageTop);
  bottom = Math.min(bottom, pageBottom);
  left = Math.max(left, 0);
  right = Math.min(right, window.innerWidth);
  return {
    left,
    top,
    right: Math.max(left, right),
    bottom: Math.max(top, bottom),
  };
}

/** Where a finger or a pointer that moves a selection's end is now. */
export type Follower = {
  /** The pointer is at (x, y) now: taken at the next frame. */
  to(x: number, y: number): void;
  /** Takes the last place now, before the drag ends. */
  flush(): void;
  /** The drag ended: no frame, no scroll is left behind. */
  stop(): void;
};

/**
 * Moves a selection's end after a finger or a pointer, one update a frame:
 * `place` is told where it is on the grid as drawn then. At the top or bottom
 * edge of the visible grid the history scrolls under it, one row a step.
 */
export function followPointer(
  sel: TouchSelection,
  place: (grid: Grid, x: number, y: number) => void,
): Follower {
  let at: { x: number; y: number } | null = null;
  let frame = 0;
  let edge: ReturnType<typeof setInterval> | null = null;
  let edgeDir: -1 | 0 | 1 = 0;

  const stopEdge = () => {
    if (edge !== null) clearInterval(edge);
    edge = null;
    edgeDir = 0;
  };
  const cancelFrame = () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    frame = 0;
  };

  const follow = () => {
    frame = 0;
    const grid = gridOf(sel.term);
    if (!at || !grid) return;
    place(grid, at.x, at.y);
    const band = visibleBand(sel.term, grid);
    const rowH = (grid.box.bottom - grid.box.top) / grid.rows;
    // The other screen has no history to scroll.
    const dir =
      sel.term.buffer.active.type === "normal" ? edgeStep(at.y, band, rowH) : 0;
    if (dir === edgeDir) return;
    stopEdge();
    if (dir === 0) return;
    edgeDir = dir;
    edge = setInterval(() => {
      sel.term.scrollLines(edgeDir);
      if (frame === 0) frame = requestAnimationFrame(follow);
    }, EDGE_STEP_MS);
  };

  return {
    to(x, y) {
      at = { x, y };
      if (frame === 0) frame = requestAnimationFrame(follow);
    },
    flush() {
      cancelFrame();
      if (at) follow();
    },
    stop() {
      cancelFrame();
      stopEdge();
      at = null;
    },
  };
}

/**
 * A line of the active buffer, kept as the history moves. In the normal
 * buffer a marker, which xterm moves as lines are trimmed and disposes once
 * its line is gone; the other screen has no history and its lines never move.
 */
type LineRef = { marker: IMarker } | { y: number };

type Anchor = { ref: LineRef; col: number };

type Held = { buffer: "normal" | "alternate"; a: Anchor; b: Anchor };

const selections = new WeakMap<Terminal, TouchSelection>();
let active: TouchSelection | null = null;
const activeListeners = new Set<() => void>();
let nextId = 1;

function setActive(next: TouchSelection | null): void {
  if (active === next) return;
  const was = active;
  active = next;
  // One selection on the phone at a time, as on any touch screen.
  was?.clear();
  for (const fn of activeListeners) fn();
}

/** The terminal's touch selection; made on first ask, idle until used. */
export function touchSelectionFor(term: Terminal): TouchSelection {
  let s = selections.get(term);
  if (!s) {
    s = new TouchSelection(term);
    selections.set(term, s);
  }
  return s;
}

/** The selection a person holds now, in any terminal; null when none. */
export function activeTouchSelection(): TouchSelection | null {
  return active;
}

/** Heard when a selection starts or ends. */
export function subscribeTouchSelection(fn: () => void): () => void {
  activeListeners.add(fn);
  return () => activeListeners.delete(fn);
}

/** The text held in `term`'s touch selection; null when none is held. */
export function heldSelectionText(term: Terminal): string | null {
  const s = selections.get(term);
  return s?.holding ? s.text() : null;
}

/**
 * For a phone terminal's key handler: a hardware Escape ends a held touch
 * selection, and is then spent. A program such as Claude Code reads Escape as
 * "stop", which a person dismissing a selection never means.
 */
export function endTouchSelectionOnEscape(
  term: Terminal,
  e: KeyboardEvent,
): boolean {
  if (e.type !== "keydown" || e.key !== "Escape") return false;
  if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return false;
  const s = selections.get(term);
  if (!s?.holding) return false;
  s.clear();
  e.preventDefault();
  return true;
}

/** What moves a selection's end: a finger on a handle, or a mouse's drag. */
export type DragBy = "handle" | "pointer";

/**
 * One terminal's touch selection. Its two ends are anchored in the buffer;
 * the person moves them, and xterm only draws them. A finger on a handle and
 * a mouse's drag (`pointerSelection.ts`) drive the same ends (`set`, `move`).
 */
export class TouchSelection {
  readonly id = nextId++;
  private held: Held | null = null;
  private subs: IDisposable[] = [];
  /** xterm is being told the selection now: its echo is not news. */
  private applying = false;
  private repairQueued = false;
  private dragging: DragBy | null = null;
  private dragListeners = new Set<() => void>();

  constructor(readonly term: Terminal) {}

  get holding(): boolean {
    return this.held !== null;
  }

  /** A handle or a mouse is choosing cells now: the view must hold still under it. */
  get handleDragging(): boolean {
    return this.dragging !== null;
  }

  /** A mouse is choosing cells now: the handles and the bar would sit under it. */
  get pointerDragging(): boolean {
    return this.dragging === "pointer";
  }

  setDragging(on: boolean, by: DragBy = "handle"): void {
    const next = on ? by : null;
    if (this.dragging === next) return;
    this.dragging = next;
    for (const fn of this.dragListeners) fn();
  }

  onDragChange(fn: () => void): IDisposable {
    this.dragListeners.add(fn);
    return { dispose: () => this.dragListeners.delete(fn) };
  }

  /** The two ends where the buffer holds them now; null when none is held. */
  ends(): { a: Cell; b: Cell } | null {
    const held = this.held;
    if (!held) return null;
    const buffer = this.term.buffer.active;
    if (buffer.type !== held.buffer) return null;
    const a = this.cellOf(held.a);
    const b = this.cellOf(held.b);
    // Both lines gone from the history: nothing of it is left.
    if (!a && !b) return null;
    // One gone off the history's top: the selection starts there now.
    const top: Cell = { line: 0, col: 0 };
    return { a: a ?? top, b: b ?? top };
  }

  /** The held cells in reading order; null when none is held. */
  range(): { start: Cell; end: Cell } | null {
    const e = this.ends();
    return e ? inOrder(e.a, e.b) : null;
  }

  selectWord(word: WordCells): void {
    this.set(
      { line: word.line, col: word.start },
      { line: word.line, col: word.end },
    );
  }

  /** Holds the cells from `a` to `b`, starting a selection if none is held. */
  set(a: Cell, b: Cell): void {
    if (compareCells(a, b) === 0) return;
    const term = this.term;
    const buffer = term.buffer.active.type;
    if (this.held && this.held.buffer !== buffer) this.release();
    if (!this.held) {
      this.held = { buffer, a: this.anchor(a), b: this.anchor(b) };
      this.subscribe();
      setActive(this);
    } else {
      this.drop(this.held.a.ref);
      this.drop(this.held.b.ref);
      this.held.a = this.anchor(a);
      this.held.b = this.anchor(b);
    }
    this.show();
  }

  /** Moves one end to `to`; ignored where it would meet the other end. */
  move(end: End, to: Cell): void {
    const held = this.held;
    const now = this.ends();
    if (!held || !now) return;
    const other = end === "a" ? now.b : now.a;
    if (compareCells(to, other) === 0) return;
    const cur = end === "a" ? now.a : now.b;
    if (compareCells(to, cur) === 0) return;
    const was = held[end];
    held[end] = this.anchor(to);
    this.drop(was.ref);
    this.show();
  }

  selectAll(): void {
    const term = this.term;
    this.applying = true;
    try {
      term.selectAll();
    } finally {
      this.applying = false;
    }
    const buffer = term.buffer.active;
    this.set(
      { line: 0, col: 0 },
      { line: buffer.baseY + term.rows - 1, col: term.cols },
    );
  }

  /** The text under the held cells as the grid holds it now. */
  text(): string {
    if (!this.held) return "";
    this.show();
    return this.term.getSelection();
  }

  /**
   * Writes the selection to the clipboard inside the press that asked, then
   * ends it, as a phone's own Copy does. A refused write is shown by the
   * clipboard module. Returns the text written; "" when there was none.
   */
  copy(): string {
    const text = this.text();
    if (text) void writeTerminalClipboard(text);
    this.clear();
    return text;
  }

  /** Ends the selection: the highlight goes from the grid too. */
  clear(): void {
    if (!this.held) return;
    this.release();
    this.applying = true;
    try {
      this.term.clearSelection();
    } finally {
      this.applying = false;
    }
    this.setDragging(false);
    if (active === this) setActive(null);
  }

  /** Lets go of the held cells, leaving xterm's selection as it is. */
  private release(): void {
    const held = this.held;
    if (!held) return;
    this.held = null;
    for (const s of this.subs) s.dispose();
    this.subs = [];
    this.drop(held.a.ref);
    this.drop(held.b.ref);
  }

  private subscribe(): void {
    const term = this.term;
    this.subs = [
      // Every change to what the grid shows ends in a render.
      term.onRender(() => this.show()),
      term.onSelectionChange(() => this.heard()),
      // The other screen shows other text: the held cells are not on it.
      term.buffer.onBufferChange(() => this.clear()),
    ];
  }

  /** xterm's selection changed, and not by this. */
  private heard(): void {
    if (this.applying || !this.held) return;
    // Something else selected, as a mouse drag does: that selection is the
    // person's now, and this one lets it be.
    if (this.term.hasSelection()) {
      const r = this.range();
      if (
        !r ||
        !showsCells(
          this.term.getSelectionPosition(),
          r.start,
          r.end,
          this.term.cols,
        )
      ) {
        this.release();
        this.setDragging(false);
        if (active === this) setActive(null);
        return;
      }
    }
    // Dropped by xterm: drawn again once xterm is done with what dropped it.
    if (this.repairQueued) return;
    this.repairQueued = true;
    queueMicrotask(() => {
      this.repairQueued = false;
      this.show();
    });
  }

  /** Makes xterm draw the held cells, if it does not already. */
  private show(): void {
    if (this.applying || !this.held) return;
    const r = this.range();
    if (!r) {
      this.clear();
      return;
    }
    const term = this.term;
    if (showsCells(term.getSelectionPosition(), r.start, r.end, term.cols)) {
      return;
    }
    const { column, row, length } = selectArgs(r.start, r.end, term.cols);
    if (length <= 0) return;
    this.applying = true;
    try {
      term.select(column, row, length);
    } finally {
      this.applying = false;
    }
  }

  private anchor(cell: Cell): Anchor {
    const term = this.term;
    const buffer = term.buffer.active;
    const line = Math.max(0, Math.min(cell.line, buffer.length - 1));
    const col = Math.max(0, Math.min(cell.col, term.cols));
    if (buffer.type === "alternate") return { ref: { y: line }, col };
    const marker = term.registerMarker(line - (buffer.baseY + buffer.cursorY));
    return { ref: marker ? { marker } : { y: line }, col };
  }

  private cellOf(a: Anchor): Cell | null {
    const ref = a.ref;
    const line =
      "marker" in ref
        ? ref.marker.isDisposed
          ? null
          : ref.marker.line
        : ref.y;
    if (line === null || line < 0) return null;
    const buffer = this.term.buffer.active;
    return {
      line: Math.min(line, buffer.length - 1),
      col: Math.min(a.col, this.term.cols),
    };
  }

  private drop(ref: LineRef): void {
    if ("marker" in ref) ref.marker.dispose();
  }
}

/** The steps a key moves a handle: a cell sideways, a row up or down. */
export function stepCell(
  cell: Cell,
  key: string,
  cols: number,
  lines: number,
): Cell | null {
  const at = cell.line * cols + cell.col;
  const by =
    key === "ArrowLeft"
      ? -1
      : key === "ArrowRight"
        ? 1
        : key === "ArrowUp"
          ? -cols
          : key === "ArrowDown"
            ? cols
            : 0;
  if (by === 0) return null;
  const next = Math.max(0, Math.min(at + by, lines * cols));
  // A row's end is the next row's start; the end of the last row stays its own.
  if (next === lines * cols) return { line: lines - 1, col: cols };
  return { line: Math.floor(next / cols), col: next % cols };
}

export type PressTarget = {
  term: () => Terminal | null | undefined;
  /** The finger went down: anything an earlier press opened closes. */
  onPress?: () => void;
  /** A long-press where there is no word: the caller offers Paste. */
  onEmptyHold: (at: { x: number; y: number }) => void;
  /** Finds the word the grid draws under (x, y); null where there is none. */
  wordAt: (term: Terminal, x: number, y: number) => WordCells | null;
};

/**
 * The phone terminal's presses on `el`: a long-press on a word selects it, a
 * long-press elsewhere asks for Paste, and a tap while a selection is held
 * ends it. That tap goes nowhere else: no click, no mouse report to the
 * program, no focus. Drags are left to the scroll handler. Returns the unbind.
 */
export function trackTerminalPress(
  el: HTMLElement,
  target: PressTarget,
): () => void {
  let press: {
    x: number;
    y: number;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;
  let tap: { x: number; y: number } | null = null;
  let pressed = false;

  const cancelPress = () => {
    if (press) clearTimeout(press.timer);
    press = null;
  };

  const longPress = (x: number, y: number) => {
    pressed = true;
    tap = null;
    const term = target.term();
    const word = term ? target.wordAt(term, x, y) : null;
    if (term && word) {
      touchSelectionFor(term).selectWord(word);
      return;
    }
    activeTouchSelection()?.clear();
    target.onEmptyHold({ x, y });
  };

  const onStart = (e: TouchEvent) => {
    target.onPress?.();
    cancelPress();
    tap = null;
    if (e.touches.length !== 1) return;
    const { clientX: x, clientY: y } = e.touches[0];
    tap = { x, y };
    press = {
      x,
      y,
      timer: setTimeout(() => {
        press = null;
        longPress(x, y);
      }, LONG_PRESS_MS),
    };
  };

  const onMove = (e: TouchEvent) => {
    const t = e.touches[0];
    if (!t) return;
    const from = press ?? tap;
    if (
      from &&
      Math.hypot(t.clientX - from.x, t.clientY - from.y) > TOUCH_SLOP_PX
    ) {
      cancelPress();
      tap = null;
    }
  };

  const onEnd = (e: TouchEvent) => {
    cancelPress();
    const wasTap = tap !== null && e.type === "touchend";
    tap = null;
    // The lift that ends a long-press would otherwise raise the keyboard.
    if (pressed) {
      pressed = false;
      if (e.cancelable) e.preventDefault();
      return;
    }
    const term = target.term();
    const held = activeTouchSelection();
    if (!wasTap || !term || held?.term !== term) return;
    held.clear();
    if (e.cancelable) e.preventDefault();
  };

  const opts = { capture: true, passive: false } as const;
  el.addEventListener("touchstart", onStart, opts);
  el.addEventListener("touchmove", onMove, opts);
  el.addEventListener("touchend", onEnd, opts);
  el.addEventListener("touchcancel", onEnd, opts);
  return () => {
    cancelPress();
    el.removeEventListener("touchstart", onStart, opts);
    el.removeEventListener("touchmove", onMove, opts);
    el.removeEventListener("touchend", onEnd, opts);
    el.removeEventListener("touchcancel", onEnd, opts);
  };
}
