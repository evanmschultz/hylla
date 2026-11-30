/**
 * The graph pane's click and key model, with no DOM: what is selected, whether
 * it is pinned, and the open list of next steps. Every event is one function
 * from a stage to the next; the canvas and the panel only call them.
 *
 * - A first click selects: the info box opens and the chain lights.
 * - A second click on the same node pins it: the graph shows only its chain.
 * - While pinned, a click on a chain member pins that member; a click on the
 *   background does nothing.
 * - Left is up and right is down, one edge at a time; where several nodes are
 *   one edge away, a list of them opens.
 * - Esc steps back once per press: the list, then the pin, then the selection.
 * - A pin holds only a selection whose chain is lit (see {@link pinSelection}).
 */

import type { EdgeFamily } from "@/lib/hylla";

/** Up is toward containers and dependents; down toward contents and dependencies. */
export type Direction = "up" | "down";

/** One node one edge away, as the list of next steps names it. */
export interface StepItem {
  readonly id: string;
  readonly name: string;
  readonly kind: string;
  /** The edge families that lead there; a pair may share several. */
  readonly families: readonly EdgeFamily[];
}

/** The open list of several next steps. */
export interface StepList {
  readonly dir: Direction;
  readonly items: readonly StepItem[];
  /** Index of the active row. */
  readonly active: number;
}

export interface Stage {
  readonly selection: string | null;
  /** The selection is pinned: the graph is filtered to its chain. */
  readonly pinned: boolean;
  readonly list: StepList | null;
}

export const EMPTY_STAGE: Stage = {
  selection: null,
  pinned: false,
  list: null,
};

/**
 * Whether a node can show its chain: drawn, hidden inside a folded container,
 * or left out of the graph by a filter.
 */
export type PinReach = "drawn" | "folded" | "filtered";

/** What a key needs to know about the graph as it is drawn now. */
export interface StageNav {
  /** The drawn nodes one edge from `id` in `dir`. */
  step(id: string, dir: Direction): readonly StepItem[];
  /** The node's dependency level, or undefined when it is not drawn. */
  level(id: string): number | undefined;
  /** The drawn nodes at one level. */
  atLevel(level: number): readonly string[];
  /** Screen positions of drawn nodes. */
  where(ids: readonly string[]): ReadonlyMap<string, { x: number; y: number }>;
  /** Where the keys start when nothing is selected. */
  start(): string | null;
  /** Whether a node can show its chain, for a pin. */
  reach(id: string): PinReach;
}

/** Selects `id`, keeping a pin on: a move while pinned moves the pin. */
function moveTo(s: Stage, id: string): Stage {
  return { selection: id, pinned: s.pinned, list: null };
}

/**
 * A click on a node. `onPinnedChain` says whether a node is on the pinned
 * chain; it is asked only while pinned.
 */
export function clickNode(
  s: Stage,
  id: string,
  onPinnedChain: (id: string) => boolean,
): Stage {
  if (s.pinned) {
    if (id === s.selection || !onPinnedChain(id)) {
      return s.list === null ? s : { ...s, list: null };
    }
    return { selection: id, pinned: true, list: null };
  }
  if (s.selection === id) return { selection: id, pinned: true, list: null };
  return { selection: id, pinned: false, list: null };
}

/** A click on the canvas's background. */
export function clickBackground(s: Stage): Stage {
  if (s.pinned) return s.list === null ? s : { ...s, list: null };
  return s.selection === null && s.list === null ? s : EMPTY_STAGE;
}

/**
 * A node picked outside the canvas: a search hit, a concept member, a row of
 * the info box. On the pinned chain it takes the pin; anywhere else the pin is
 * dropped and the node is selected.
 */
export function outsidePick(
  s: Stage,
  id: string | null,
  onPinnedChain: (id: string) => boolean,
): Stage {
  if (id === null) return EMPTY_STAGE;
  return { selection: id, pinned: s.pinned && onPinnedChain(id), list: null };
}

/**
 * The one rule of a pin: it holds only a selection whose chain is lit. A
 * selection inside a folded container is pinned, and the canvas opens the
 * folds above it so its chain lights; a selection a filter left out of the
 * graph has no chain to show, so the pin is refused and the stage stays.
 */
export function pinSelection(s: Stage, reach: PinReach): Stage {
  if (s.selection === null || s.pinned || reach === "filtered") return s;
  return { selection: s.selection, pinned: true, list: null };
}

/** P, or the Pin button: pins the selection, or unpins it. */
export function togglePin(s: Stage, reach: PinReach): Stage {
  if (s.selection === null) return s;
  if (s.pinned) return { selection: s.selection, pinned: false, list: null };
  return pinSelection(s, reach);
}

/**
 * A tap on the phone's info box or its backdrop, which cover the canvas.
 * `overSelected` says whether the tap lies over the selected node's point:
 * then it is the second click on that node, and pins it. Anywhere else, and
 * with nothing selected or a pin already on, the tap is not the canvas's
 * (null), so the box and its backdrop handle it as before.
 */
export function coveredTap(s: Stage, overSelected: boolean): Stage | null {
  if (!overSelected || s.selection === null || s.pinned) return null;
  return { selection: s.selection, pinned: true, list: null };
}

/** Whether a tap lies within a point's hit radius, in screen pixels. */
export function withinPoint(
  tap: { readonly x: number; readonly y: number },
  point: { readonly x: number; readonly y: number },
  radius: number,
): boolean {
  return Math.hypot(tap.x - point.x, tap.y - point.y) <= radius;
}

/** One step back, or null when there is nothing to step back from. */
export function escapeStep(s: Stage): Stage | null {
  if (s.list !== null) return { ...s, list: null };
  if (s.pinned) return { ...s, pinned: false };
  if (s.selection !== null) return EMPTY_STAGE;
  return null;
}

/** Picks a row of the open list. */
export function chooseFromList(s: Stage, index: number): Stage {
  const item = s.list?.items[index];
  return item === undefined ? s : moveTo(s, item.id);
}

/** One edge up or down: a move when one node is there, a list when several are. */
function stepEdge(
  s: Stage,
  here: string,
  dir: Direction,
  nav: StageNav,
): Stage {
  const items = nav.step(here, dir);
  if (items.length === 0) return s;
  if (items.length === 1) return moveTo(s, items[0].id);
  return { ...s, list: { dir, items, active: 0 } };
}

/** The next node at the same level, top to bottom on screen, then left to right. */
function sameLevel(
  s: Stage,
  here: string,
  key: "ArrowUp" | "ArrowDown",
  nav: StageNav,
): Stage {
  const level = nav.level(here);
  if (level === undefined) return s;
  const ids = nav.atLevel(level);
  const where = nav.where(ids);
  const sorted = [...ids].sort((a, b) => {
    const pa = where.get(a) ?? { x: 0, y: 0 };
    const pb = where.get(b) ?? { x: 0, y: 0 };
    return pa.y - pb.y || pa.x - pb.x;
  });
  const at = sorted.indexOf(here);
  if (at === -1) return s;
  const next = sorted[at + (key === "ArrowDown" ? 1 : -1)];
  return next === undefined ? s : moveTo(s, next);
}

/** Keys of the open list: Up and Down move in it, Enter picks, Esc closes it. */
function listKey(s: Stage, list: StepList, key: string): Stage | null {
  switch (key) {
    case "ArrowUp":
    case "ArrowDown": {
      const active = list.active + (key === "ArrowDown" ? 1 : -1);
      if (active < 0 || active >= list.items.length) return s;
      return { ...s, list: { ...list, active } };
    }
    case "Enter":
      return chooseFromList(s, list.active);
    case "Escape":
      return { ...s, list: null };
    default:
      return null;
  }
}

/**
 * The stage after a key, or null when the key is not the graph's (the caller
 * then leaves the event alone). A key the graph owns but that changes nothing
 * returns `s` itself.
 */
export function stageKey(s: Stage, key: string, nav: StageNav): Stage | null {
  if (s.list !== null) return listKey(s, s.list, key);
  switch (key) {
    case "Escape":
      return escapeStep(s);
    case "p":
    case "P":
      return s.selection === null ? null : togglePin(s, nav.reach(s.selection));
    case "Enter":
      if (s.selection === null) return null;
      return pinSelection(s, nav.reach(s.selection));
    case "ArrowLeft":
    case "ArrowRight":
    case "ArrowUp":
    case "ArrowDown": {
      if (s.selection === null) {
        const start = nav.start();
        return start === null ? s : moveTo(s, start);
      }
      if (key === "ArrowLeft") return stepEdge(s, s.selection, "up", nav);
      if (key === "ArrowRight") return stepEdge(s, s.selection, "down", nav);
      return sameLevel(s, s.selection, key, nav);
    }
    default:
      return null;
  }
}

/** The canvas the camera frames into. */
export interface FrameView {
  readonly width: number;
  readonly height: number;
  /** Screen pixels per space unit at zoom 1. */
  readonly pxPerUnitAtZoom1: number;
  readonly maxZoom: number;
  /**
   * The lower half of the canvas is covered: 1 when space y grows down the
   * screen, -1 when it grows up, 0 when nothing is covered. The box then
   * reaches as far again downward, so the chain sits in the upper half.
   */
  readonly reserveBelow?: 1 | -1 | 0;
}

/**
 * The space box the camera fits to frame points: their own bounds, widened around their centre to at least what the canvas shows at the
 * zoom ceiling, so a chain of one point or a few close ones never takes the
 * camera past it. `positions` is flat `[x0, y0, x1, y1, …]` in space units.
 * Returns `[minX, minY, maxX, maxY]`.
 */
export function frameBox(
  positions: readonly number[],
  view: FrameView,
): [number, number, number, number] {
  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (let i = 0; i + 1 < positions.length; i += 2) {
    minX = Math.min(minX, positions[i]);
    maxX = Math.max(maxX, positions[i]);
    minY = Math.min(minY, positions[i + 1]);
    maxY = Math.max(maxY, positions[i + 1]);
  }
  const scale = view.pxPerUnitAtZoom1 * view.maxZoom;
  const halfW = view.width / scale / 2;
  const halfH = view.height / scale / 2;
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const x0 = Math.min(minX, cx - halfW);
  const x1 = Math.max(maxX, cx + halfW);
  let y0 = Math.min(minY, cy - halfH);
  let y1 = Math.max(maxY, cy + halfH);
  const tall = y1 - y0;
  if (view.reserveBelow === 1) y1 += tall;
  if (view.reserveBelow === -1) y0 -= tall;
  return [x0, y0, x1, y1];
}

/** What a fit of ours frames. */
export interface FitScene {
  /** Per point; 0 where it is not drawn (folded, or off a pinned chain). */
  readonly pointSizes: ArrayLike<number>;
  /** Flat `[x0, y0, x1, y1, …]` in space units. */
  readonly positions: ArrayLike<number>;
  /** A pin is on: the drawn points are its chain. */
  readonly pinned: boolean;
}

/**
 * The corners every fit of ours hands the camera, as flat positions: the box
 * of the drawn points from {@link frameBox}, so no fit lands past the zoom
 * ceiling. cosmos.gl applies a fit on a later frame, so a ceiling set right
 * after the fit is read too early; the scale is capped before the fit
 * instead. Under a pin the drawn points are the chain, and the phone's
 * covered lower half is kept free; a whole graph keeps the full canvas.
 * Empty when no drawn point has a position.
 */
export function fitTarget(scene: FitScene, view: FrameView): number[] {
  const drawn: number[] = [];
  for (let i = 0; i < scene.pointSizes.length; i += 1) {
    if (!(scene.pointSizes[i] > 0)) continue;
    const x = scene.positions[i * 2];
    const y = scene.positions[i * 2 + 1];
    if (Number.isFinite(x) && Number.isFinite(y)) drawn.push(x, y);
  }
  if (drawn.length === 0) return [];
  return frameBox(drawn, {
    ...view,
    reserveBelow: scene.pinned ? view.reserveBelow : 0,
  });
}
