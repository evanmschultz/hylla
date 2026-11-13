import { Button } from "@/components/ui/button";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactElement,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
} from "react";
import { createPortal } from "react-dom";
import { copyOnPhoneKey } from "../lib/textLayer";
import {
  activeTouchSelection,
  cellAt,
  EDGE_STEP_MS,
  type End,
  edgeStep,
  gridOf,
  placeBar,
  pointOf,
  stepCell,
  subscribeTouchSelection,
  type TouchSelection,
  visibleBand,
} from "../lib/touchSelection";
import { useTap } from "../lib/useTap";

/** The handles' names, by which end of the selection each one is now. */
export const START_HANDLE_NAME = "Start of selection";
export const END_HANDLE_NAME = "End of selection";

/** Space kept between the bar and the selection, and the screen's edges. */
const BAR_GAP_PX = 8;
/** How far a handle's knob reaches past its row. */
const KNOB_PX = 14;

// A press on the bar or a handle must not take the focus: the terminal's
// input would let go, and the soft keyboard with it.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();

function BarButton({ label, onTap }: { label: string; onTap: () => void }) {
  const tap = useTap(onTap);
  return (
    <Button size="touch" variant="ghost" onMouseDown={keepFocus} {...tap}>
      {label}
    </Button>
  );
}

/**
 * The selection's handles and its Copy bar, over whichever phone terminal
 * holds a touch selection now. Drawn on the page, outside the terminal, so a
 * finger on them never reaches the terminal's scroll or its program.
 */
export function TerminalTouchSelection(): ReactElement | null {
  const sel = useSyncExternalStore(
    subscribeTouchSelection,
    activeTouchSelection,
    () => null,
  );
  if (!sel) return null;
  return createPortal(
    <SelectionOverlay sel={sel} />,
    document.body,
    String(sel.id),
  );
}

type Refs = {
  a: RefObject<HTMLButtonElement | null>;
  b: RefObject<HTMLButtonElement | null>;
  bar: RefObject<HTMLDivElement | null>;
};

/** What was last written to an element's style, so a still frame writes nothing. */
const written = new WeakMap<HTMLElement, string>();

function putAt(el: HTMLElement, x: number, y: number, shown: boolean): void {
  const key = `${x}|${y}|${shown}`;
  if (written.get(el) === key) return;
  written.set(el, key);
  el.style.transform = `translate(${x}px, ${y}px)`;
  el.style.visibility = shown ? "visible" : "hidden";
}

/**
 * Puts the handles on the selection's ends and the bar beside it, as the
 * grid is drawn now: after its scroll, its zoom and pan, and a pinch, which
 * all move the grid's box on the page.
 */
function place(sel: TouchSelection, refs: Refs): void {
  const a = refs.a.current;
  const b = refs.b.current;
  const bar = refs.bar.current;
  const ends = sel.ends();
  const grid = gridOf(sel.term);
  if (!a || !b || !bar || !ends || !grid) return;
  const band = visibleBand(sel.term, grid);
  // Every size is read before anything is written, so a frame lays out once.
  const sizes = {
    a: a.offsetWidth / 2,
    b: b.offsetWidth / 2,
    bar: { width: bar.offsetWidth, height: bar.offsetHeight },
  };
  const pa = pointOf(grid, ends.a);
  const pb = pointOf(grid, ends.b);
  const aFirst =
    ends.a.line < ends.b.line ||
    (ends.a.line === ends.b.line && ends.a.col <= ends.b.col);
  const inBand = (p: { top: number; bottom: number; shown: boolean }) =>
    p.shown && p.bottom > band.top && p.top < band.bottom;
  const knob = (
    el: HTMLElement,
    half: number,
    p: typeof pa,
    first: boolean,
  ) => {
    // The start's knob sits above its row, the end's below, as iOS draws them.
    const y = first ? p.top - KNOB_PX / 2 : p.bottom + KNOB_PX / 2;
    putAt(el, p.x - half, y - half, inBand(p));
    const name = first ? START_HANDLE_NAME : END_HANDLE_NAME;
    if (el.getAttribute("aria-label") !== name) {
      el.setAttribute("aria-label", name);
      el.dataset.end = first ? "start" : "end";
    }
  };
  knob(a, sizes.a, pa, aFirst);
  knob(b, sizes.b, pb, !aFirst);

  const start = aFirst ? pa : pb;
  const end = aFirst ? pb : pa;
  const top = Math.max(band.top, Math.min(start.top, band.bottom));
  const bottom = Math.min(band.bottom, Math.max(end.bottom, band.top));
  const oneRow = start.top === end.top;
  const box = {
    left: oneRow ? Math.min(start.x, end.x) : grid.box.left,
    right: oneRow ? Math.max(start.x, end.x) : grid.box.right,
    top,
    bottom,
  };
  const screen = {
    left: 0,
    top: band.top,
    right: window.innerWidth,
    bottom: band.bottom,
  };
  const at = placeBar(box, sizes.bar, screen, BAR_GAP_PX, KNOB_PX);
  putAt(bar, at.left, at.top, true);
}

/**
 * Drags `end`'s handle: the end follows the finger cell by cell, one update a
 * frame, and at the top or bottom edge the terminal's history scrolls under
 * it. A handle dragged past the other swaps order and goes on.
 */
function dragHandle(el: HTMLElement, sel: TouchSelection, end: End) {
  let grab: { dx: number; dy: number } | null = null;
  let finger: { x: number; y: number } | null = null;
  let frame = 0;
  let edge: ReturnType<typeof setInterval> | null = null;
  let edgeDir: -1 | 0 | 1 = 0;

  const stopEdge = () => {
    if (edge !== null) clearInterval(edge);
    edge = null;
    edgeDir = 0;
  };

  const follow = () => {
    frame = 0;
    const grid = gridOf(sel.term);
    if (!grab || !finger || !grid) return;
    sel.move(end, cellAt(grid, finger.x - grab.dx, finger.y - grab.dy));
    const band = visibleBand(sel.term, grid);
    const rowH = (grid.box.bottom - grid.box.top) / grid.rows;
    // The other screen has no history to scroll.
    const dir =
      sel.term.buffer.active.type === "normal"
        ? edgeStep(finger.y, band, rowH)
        : 0;
    if (dir === edgeDir) return;
    stopEdge();
    if (dir === 0) return;
    edgeDir = dir;
    edge = setInterval(() => {
      sel.term.scrollLines(edgeDir);
      if (frame === 0) frame = requestAnimationFrame(follow);
    }, EDGE_STEP_MS);
  };

  const onStart = (e: TouchEvent) => {
    if (e.touches.length !== 1) return;
    if (e.cancelable) e.preventDefault();
    e.stopPropagation();
    const t = e.touches[0];
    const grid = gridOf(sel.term);
    const ends = sel.ends();
    if (!grid || !ends) return;
    const p = pointOf(grid, ends[end]);
    grab = { dx: t.clientX - p.x, dy: t.clientY - (p.top + p.bottom) / 2 };
    finger = { x: t.clientX, y: t.clientY };
    sel.setDragging(true);
  };
  const onMove = (e: TouchEvent) => {
    if (!grab) return;
    if (e.cancelable) e.preventDefault();
    e.stopPropagation();
    const t = e.touches[0];
    if (!t) return;
    finger = { x: t.clientX, y: t.clientY };
    if (frame === 0) frame = requestAnimationFrame(follow);
  };
  const onEnd = (e: TouchEvent) => {
    if (e.cancelable) e.preventDefault();
    e.stopPropagation();
    if (frame !== 0) cancelAnimationFrame(frame);
    if (grab && finger && e.type === "touchend") follow();
    frame = 0;
    stopEdge();
    grab = null;
    finger = null;
    sel.setDragging(false);
  };

  const opts = { passive: false } as const;
  el.addEventListener("touchstart", onStart, opts);
  el.addEventListener("touchmove", onMove, opts);
  el.addEventListener("touchend", onEnd, opts);
  el.addEventListener("touchcancel", onEnd, opts);
  return () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    stopEdge();
    if (grab) sel.setDragging(false);
    el.removeEventListener("touchstart", onStart);
    el.removeEventListener("touchmove", onMove);
    el.removeEventListener("touchend", onEnd);
    el.removeEventListener("touchcancel", onEnd);
  };
}

/** Arrow keys move a focused handle's end by a cell, or by a row. */
function stepHandle(sel: TouchSelection, end: End, e: ReactKeyboardEvent) {
  const ends = sel.ends();
  if (!ends) return;
  const term = sel.term;
  const next = stepCell(ends[end], e.key, term.cols, term.buffer.active.length);
  if (!next) return;
  e.preventDefault();
  sel.move(end, next);
  // Kept in view: an end moved past the grid's edge brings its row in.
  const top = term.buffer.active.viewportY;
  if (next.line < top) term.scrollLines(next.line - top);
  else if (next.line >= top + term.rows) {
    term.scrollLines(next.line - (top + term.rows - 1));
  }
}

function Handle({
  sel,
  end,
  handleRef,
  first,
}: {
  sel: TouchSelection;
  end: End;
  handleRef: RefObject<HTMLButtonElement | null>;
  first: boolean;
}) {
  return (
    <Button
      ref={handleRef}
      type="button"
      variant="ghost"
      size="icon-touch"
      aria-label={first ? START_HANDLE_NAME : END_HANDLE_NAME}
      data-end={first ? "start" : "end"}
      data-testid="terminal-selection-handle"
      // A circle by its own classes: the knob's target is as wide as it is tall.
      className="fixed top-0 left-0 z-50 size-(--touch-target) rounded-full hover:bg-transparent dark:hover:bg-transparent"
      style={{ touchAction: "none", visibility: "hidden" }}
      onMouseDown={keepFocus}
      onKeyDown={(e) => stepHandle(sel, end, e)}
    >
      <span
        aria-hidden="true"
        className="pointer-events-none block size-3.5 rounded-full bg-primary shadow-sm ring-2 ring-background"
      />
    </Button>
  );
}

function SelectionOverlay({ sel }: { sel: TouchSelection }) {
  const a = useRef<HTMLButtonElement>(null);
  const b = useRef<HTMLButtonElement>(null);
  const bar = useRef<HTMLDivElement>(null);

  // Placed every frame while a selection is held: output, a scroll, the
  // view's zoom and pan and a pinch all move the grid, and only some of them
  // say so. A frame where nothing moved writes nothing.
  useLayoutEffect(() => {
    let frame = 0;
    const refs = { a, b, bar };
    const tick = () => {
      place(sel, refs);
      frame = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(frame);
  }, [sel]);

  useEffect(() => {
    const ea = a.current;
    const eb = b.current;
    if (!ea || !eb) return;
    const offA = dragHandle(ea, sel, "a");
    const offB = dragHandle(eb, sel, "b");
    return () => {
      offA();
      offB();
    };
  }, [sel]);

  // A hardware Escape or Cmd+C with the terminal's input not focused. With
  // it focused, the terminal's own key handler takes them and spends them.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.target === sel.term.textarea) return;
      if (copyOnPhoneKey(sel.term, e)) return;
      if (e.key !== "Escape") return;
      if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      sel.clear();
      e.preventDefault();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [sel]);

  const r = sel.ends();
  const aFirst =
    !r || r.a.line < r.b.line || (r.a.line === r.b.line && r.a.col <= r.b.col);
  return (
    <>
      <div
        ref={bar}
        role="toolbar"
        aria-label="Edit"
        data-testid="terminal-selection-bar"
        className="fixed top-0 left-0 z-50 flex gap-1 rounded-lg border bg-background p-1 shadow-md"
        style={{ visibility: "hidden" }}
      >
        <BarButton label="Copy" onTap={() => sel.copy()} />
        <BarButton label="Select all" onTap={() => sel.selectAll()} />
      </div>
      <Handle sel={sel} end="a" handleRef={a} first={aFirst} />
      <Handle sel={sel} end="b" handleRef={b} first={!aFirst} />
    </>
  );
}
