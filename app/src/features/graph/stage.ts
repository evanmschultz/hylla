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
import { motionMs } from "./motion";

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

/** What the graph's key handlers read of a key event. */
export type GraphKey = Pick<KeyboardEvent, "key"> &
  Partial<Pick<KeyboardEvent, "isComposing" | "keyCode">>;

/**
 * Whether a key belongs to a text composition: an input method takes every
 * key, Esc too, until the composition ends. Some browsers report such a key
 * only by keyCode 229.
 */
export function isComposingKey(event: GraphKey): boolean {
  return event.isComposing === true || event.keyCode === 229;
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
   * The lower part of the canvas is covered: 1 when space y grows down the
   * screen, -1 when it grows up, 0 when nothing is covered. The box then
   * reaches further downward, so the chain sits in the part left free.
   */
  readonly reserveBelow?: 1 | -1 | 0;
  /** The share of the canvas height covered from its bottom edge; 0.5 when
   * not given. */
  readonly reserveShare?: number;
  /** The padding share the fit adds on each side; 0 when not given. */
  readonly padding?: number;
  /**
   * The right part of the canvas is covered: 1 when space x grows right on
   * the screen, -1 when it grows left, 0 when nothing is covered. The box
   * then reaches further that way, so the chain sits in the part left free.
   */
  readonly reserveRight?: 1 | -1 | 0;
  /** The share of the canvas width covered from its right edge; 0 when not
   * given. */
  readonly reserveRightShare?: number;
}

/** The most of the canvas a reserve may cover, so a frame never collapses. */
const MAX_RESERVE_SHARE = 0.9;

/** The most padding a fit takes on each side, as a share of the canvas: under
 * half, so the two sides never meet and the fit never turns over. */
export const MAX_FIT_PADDING = 0.45;

/** The covered share a frame keeps free of the chain. */
function reserveShareOf(view: FrameView): number {
  return Math.min(Math.max(view.reserveShare ?? 0.5, 0), MAX_RESERVE_SHARE);
}

/**
 * The padding a fit takes. With a reserve, the padding above the chain must
 * leave room in the free part, so it is never more than half of it.
 */
export function fitPadding(padding: number, view: FrameView): number {
  if ((view.reserveBelow ?? 0) === 0) return padding;
  return Math.min(padding, (1 - reserveShareOf(view)) / 2);
}

/**
 * The space box the camera fits to frame points: their own bounds, widened around their centre to at least what the canvas shows at the
 * zoom ceiling, so a chain of one point or a few close ones never takes the
 * camera past it. `positions` is flat `[x0, y0, x1, y1, …]` in space units.
 * Returns `[minX, minY, maxX, maxY]`, or no box for a canvas with no size.
 */
export function frameBox(
  positions: readonly number[],
  view: FrameView,
): number[] {
  if (!(view.width > 0 && view.height > 0)) return [];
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
  const share = reserveShareOf(view);
  const pad = fitPadding(view.padding ?? 0, view);
  const tall = y1 - y0;
  // The fit centres the box and pads it on both sides, so past half the
  // padding pulls the chain toward the centre, under the reserve: the box
  // reaches further down to keep the chain's lower edge at the free part's.
  let below =
    tall * Math.max(share / (1 - share), (share - pad) / (1 - share - pad));
  // Past half the free part lies above the centre: a fit bound by the width
  // would draw the chain smaller and toward the centre, so the box is made at
  // least as tall, for its width, as the canvas.
  if (share > 0.5)
    below = Math.max(below, ((x1 - x0) * view.height) / view.width - tall);
  if (view.reserveBelow === 1) y1 += below;
  if (view.reserveBelow === -1) y0 -= below;
  // The same reach sideways: past the box's share the fit, padded on both
  // sides, would put the chain's right edge under the box.
  const side = Math.min(
    Math.max(view.reserveRightShare ?? 0, 0),
    MAX_RESERVE_SHARE,
  );
  if ((view.reserveRight ?? 0) !== 0 && side > 0) {
    const pad = view.padding ?? 0;
    const wide = x1 - x0;
    const beside =
      wide *
      Math.max(side / (1 - side), (side - pad) / Math.max(1 - side - pad, 0.1));
    if (view.reserveRight === 1) return [x0, y0, x1 + beside, y1];
    return [x0 - beside, y0, x1, y1];
  }
  return [x0, y0, x1, y1];
}

/**
 * The frame a fit aims at so that what it frames keeps `marginPx` from every
 * edge of the part of the canvas left free: the margin is added to the share
 * the info box covers, and it is the least padding on every side;
 * `sideMarginPx`, where larger, is the least at the left and right (room for
 * the names drawn over the points at those edges). On a canvas
 * too small to hold the margin on both sides the padding stops at
 * {@link MAX_FIT_PADDING}, so the frame keeps some room in every case.
 */
export function fitFrame(
  view: FrameView,
  marginPx: number,
  sideMarginPx: number = marginPx,
): FrameView {
  if (!(view.width > 0 && view.height > 0)) return view;
  const margin = Math.max(marginPx, 0);
  const mx = Math.max(sideMarginPx, margin) / view.width;
  const my = margin / view.height;
  const below = (view.reserveBelow ?? 0) !== 0;
  const side =
    (view.reserveRight ?? 0) !== 0 && (view.reserveRightShare ?? 0) > 0;
  return {
    ...view,
    padding: Math.min(Math.max(view.padding ?? 0, mx, my), MAX_FIT_PADDING),
    ...(below ? { reserveShare: reserveShareOf(view) + my } : {}),
    ...(side ? { reserveRightShare: (view.reserveRightShare ?? 0) + mx } : {}),
  };
}

/** What a fit of ours frames. */
export interface FitScene {
  /** Per point; 0 where it is not framed (folded, off a pinned chain, or off
   * the chain that is framed). */
  readonly pointSizes: ArrayLike<number>;
  /** Flat `[x0, y0, x1, y1, …]` in space units. */
  readonly positions: ArrayLike<number>;
}

/**
 * The corners every fit of ours hands the camera, as flat positions: the box
 * of the framed points from {@link frameBox}, so no fit lands past the zoom
 * ceiling. cosmos.gl applies a fit on a later frame, so a ceiling set right
 * after the fit is read too early; the scale is capped before the fit
 * instead. What is framed, a pinned chain or the whole graph, keeps clear of
 * the part of the canvas the info box covers. Empty when no framed point has
 * a position.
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
  return frameBox(drawn, view);
}

/** What the camera does after the canvas changes size or band: `pick`
 * places the picked node again for the new size. */
export type Reframe = "none" | "fit" | "keep" | "pick";

/** What placed the camera last: a fit of what is drawn; a move that keeps
 * the zoom (the person's, a key move's, a pan out from under the info box);
 * or a pick, which chose its zoom for the canvas's size. */
export type CameraPlaced = "fit" | "moved" | "pick";

/** A canvas's size, in whole CSS pixels, and its band: the frame a fit was
 * made for. */
export function frameKey(width: number, height: number, band: string): string {
  return `${Math.round(width)}x${Math.round(height)}:${band}`;
}

/**
 * The camera once the canvas changed size or band (`now` is not `last`, the
 * frame of the last look at it). It refits once, at once, while the camera
 * is at a fit. After a pick the picked node is placed again for the new size,
 * at the zoom a pick takes there; when the picked node is no longer drawn
 * (`pickedDrawn` false) there is nothing to place, so the camera fits, which
 * leaves the pick. After any other move the view stays and only the selection
 * is kept in the part of the canvas left free. Nothing while a layout runs,
 * whose own settle fits.
 */
export function reframeFor(at: {
  readonly settled: boolean;
  readonly last: string | null;
  readonly now: string;
  readonly placed: CameraPlaced;
  readonly pickedDrawn: boolean;
}): Reframe {
  if (!at.settled || at.last === at.now) return "none";
  if (at.placed === "pick") return at.pickedDrawn ? "pick" : "fit";
  return at.placed === "moved" ? "keep" : "fit";
}

/** How the camera was placed last, and the node a pick placed it on. */
export interface PickHold {
  readonly placed: CameraPlaced;
  readonly picked: string | null;
}

/**
 * The camera's placement once the selection changed from `was` to `now`. A
 * pick holds only while its node is the selection: any other selection,
 * none included, leaves it, and the camera counts as moved, so a resize keeps
 * the view instead of jumping back to the old pick. A pick renders its own
 * selection after it places the camera, so an unchanged selection keeps it.
 */
export function pickAfterSelect(
  hold: PickHold,
  was: string | null,
  now: string | null,
): PickHold {
  if (was === now || hold.placed !== "pick" || now === hold.picked) return hold;
  return { placed: "moved", picked: null };
}

/** A share of a canvas from each of its edges. */
export interface Sides {
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
  readonly left: number;
}

/** The canvas a selection is kept clear of the info box in: what a person
 * sees is the canvas minus what the box covers. */
export interface SheetView {
  readonly width: number;
  readonly height: number;
  /** The share of the canvas the box covers from each edge: of the height
   * from the top and bottom, of the width from the left and right. */
  readonly covered: Sides;
  /** The margin, in pixels, a selected node keeps from the box's edge and
   * from the canvas's edges once the camera moves it;
   * {@link SHEET_MARGIN_PX} when not given. */
  readonly marginPx?: number;
}

/** The most of the graph's height the info sheet covers from the bottom, as
 * NodeDetailPanel draws it. */
export const PHONE_SHEET_SHARE = 0.45;
/** The share the pinned info sheet covers: the lower half. */
export const PHONE_PINNED_SHARE = 0.5;

/** The info box as it is shown: pinned or not, and while it is mounted its
 * top edge (a sheet) or left edge (a box at the right) in viewport pixels. A
 * null edge is the box at its largest: the pinned sheet's share or the
 * sheet's cap, or the box at its full width. */
export interface ShownBox {
  readonly pinned: boolean;
  readonly top: number | null;
  readonly left?: number | null;
}

/** The box at its largest: what a camera move aims beside when no box was
 * mounted before it, so one move holds however tall the sheet grows. */
export const SHEET_AT_CAP: ShownBox = { pinned: false, top: null, left: null };

/**
 * Whether the node's info box is shown: NodeDetailPanel, where a page mounts
 * it, renders for every selection. The comparison preview mounts none.
 */
export function detailPanelShown(
  selection: string | null,
): selection is string {
  return selection !== null;
}

/**
 * Whether the info box is shown over the canvas, so a legend under a sheet is
 * hidden: only where the canvas is given a box, and only while a selection
 * shows it.
 */
export function sheetOpen(
  sheetGiven: boolean,
  selection: string | null,
): boolean {
  return sheetGiven && detailPanelShown(selection);
}

/**
 * The box a camera move on selection `target` aims beside. With no box
 * given, none, so nothing pans for it. When the mounted box already shows
 * `target`, the box as it is measured. Otherwise the box at its largest: it
 * still shows the last selection's detail, or none, and grows once
 * `target`'s detail arrives.
 */
export function aimedBox(aim: {
  readonly mounted: ShownBox | null;
  readonly shown: string | null;
  readonly target: string | null;
  readonly sheetGiven: boolean;
}): ShownBox | null {
  if (!aim.sheetGiven) return null;
  return aim.shown === aim.target && aim.mounted !== null
    ? aim.mounted
    : SHEET_AT_CAP;
}

/** Where the info box sits in a layout: a sheet over the bottom, or a box
 * `sideBoxPx` wide at the right edge. */
export interface BoxPlace {
  readonly sheet: boolean;
  readonly sideBoxPx: number;
}

/** `value` held within `[low, high]`. */
function clamp(value: number, low: number, high: number): number {
  return Math.min(Math.max(value, low), high);
}

/**
 * The canvas as the shown info box covers it. The box sits in the graph's own
 * container, which the canvas fills: a sheet from the mounted box's top
 * edge, or with no top from the pinned share or the sheet's cap of the
 * canvas's height; a box at the right from its left edge, or with no edge at
 * its full width. No box covers nothing. `canvas` and the box's edges are in
 * viewport pixels. Null for a canvas with no size.
 */
export function sheetViewFor(
  canvas: {
    readonly width: number;
    readonly height: number;
    readonly bottom: number;
    readonly right: number;
  },
  box: ShownBox | null,
  place: BoxPlace,
): SheetView | null {
  if (!(canvas.height > 0) || !(canvas.width > 0)) return null;
  let bottom = 0;
  let right = 0;
  if (box !== null && place.sheet) {
    const share = box.pinned ? PHONE_PINNED_SHARE : PHONE_SHEET_SHARE;
    const top = box.top ?? canvas.bottom - canvas.height * share;
    bottom = clamp(canvas.bottom - top, 0, canvas.height) / canvas.height;
  }
  if (box !== null && !place.sheet) {
    const left = box.left ?? canvas.right - place.sideBoxPx;
    right = clamp(canvas.right - left, 0, canvas.width) / canvas.width;
  }
  return {
    width: canvas.width,
    height: canvas.height,
    covered: { top: 0, right, bottom, left: 0 },
  };
}

/**
 * Whether the phone's camera checks the selection against the sheet now, and
 * the selection it has then checked. A selection counts as checked only once
 * its node is drawn, so a node a fold hid is checked when it opens; a pin, a
 * deselect or a selection that is not drawn clears it, so the same node is
 * checked again afterwards.
 */
export function sheetCheck(
  checked: string | null,
  selection: string | null,
  pinned: boolean,
  drawn: boolean,
): { readonly checked: string | null; readonly run: boolean } {
  if (pinned || selection === null) return { checked: null, run: false };
  if (checked === selection) return { checked, run: false };
  if (!drawn) return { checked: null, run: false };
  return { checked: selection, run: true };
}

/**
 * The selection the phone's camera counts as checked once the user pans or
 * zooms: the one shown then, so nothing moves the camera back afterwards.
 */
export function sheetUserMoved(selection: string | null): string | null {
  return selection;
}

/**
 * How long a selection's check against the sheet waits: for the rest of a
 * zoom-changing glide that still runs, from its end time, else not at all. A
 * pan keeps the zoom, so a check never waits for one.
 */
export function sheetCheckDelay(now: number, zoomGlideEnd: number): number {
  return Math.max(zoomGlideEnd - now, 0);
}

/**
 * The margin, in rem, between what the camera frames or moves and each edge of
 * the part of the canvas left free: the info box's edge and the canvas's own.
 * In rem, so it follows the reader's text size.
 */
export const FREE_MARGIN_REM = 1.5;

/** {@link FREE_MARGIN_REM} in pixels at the default text size: how near a
 * selected node may come to the sheet's top edge before the camera moves it,
 * when a view gives no margin of its own. */
export const SHEET_MARGIN_PX = FREE_MARGIN_REM * 16;

/** A pan of the camera: how far the node moves on screen, and over how long. */
export interface SheetPan {
  readonly dx: number;
  readonly dy: number;
  readonly ms: number;
}

/** `value` held within `[low, high]`, or the middle when the range is empty. */
function within(value: number, low: number, high: number): number {
  if (high < low) return (low + high) / 2;
  return Math.min(Math.max(value, low), high);
}

/**
 * The camera on a selection. It moves only when the node's screen point lies
 * under the info box, within the view's margin ({@link FREE_MARGIN_REM}) of
 * the box's edge, or off screen; it then pans, keeping the zoom, by the least
 * distance that puts the node in the part of the canvas left free. Null when the node is in that
 * part, so the camera stays and a second tap finds the node where it was.
 * `glideMs` is the pan's glide; reduced motion makes it 0.
 */
export function sheetPan(
  point: { readonly x: number; readonly y: number },
  view: SheetView,
  glideMs: number,
): SheetPan | null {
  const { x, y } = point;
  const gap = Math.max(view.marginPx ?? SHEET_MARGIN_PX, 0);
  const share = (v: number): number => clamp(v, 0, 1);
  const left = view.width * share(view.covered.left);
  const right = view.width * (1 - share(view.covered.right));
  const top = view.height * share(view.covered.top);
  const bottom = view.height * (1 - share(view.covered.bottom));
  // A covered edge keeps the margin; an edge of the canvas itself only the
  // screen's.
  const margin = (covered: number): number => (covered > 0 ? gap : 0);
  const free =
    x >= left + margin(view.covered.left) &&
    x <= right - margin(view.covered.right) &&
    y >= top + margin(view.covered.top) &&
    y <= bottom - margin(view.covered.bottom) &&
    x >= 0 &&
    y >= 0 &&
    x <= view.width &&
    y <= view.height;
  if (free) return null;
  const tx = within(x, left + gap, right - gap);
  const ty = within(y, top + gap, bottom - gap);
  return { dx: tx - x, dy: ty - y, ms: motionMs(glideMs) };
}

/**
 * The screen point a focus puts its node at: the centre of the part of the
 * canvas a person sees, which is the canvas minus what the info box covers.
 * With nothing covered, the canvas's centre.
 */
export function focusTarget(
  canvas: { readonly width: number; readonly height: number },
  view: SheetView | null,
): { readonly x: number; readonly y: number } {
  if (view === null) return { x: canvas.width / 2, y: canvas.height / 2 };
  const share = (v: number): number => clamp(v, 0, 1);
  const left = canvas.width * share(view.covered.left);
  const right = canvas.width * (1 - share(view.covered.right));
  const top = canvas.height * share(view.covered.top);
  const bottom = canvas.height * (1 - share(view.covered.bottom));
  return { x: (left + right) / 2, y: (top + bottom) / 2 };
}

/**
 * The points a fit puts at the left and right edges of its frame: the framed
 * points of least and most x. Their names, drawn centred over them, are the
 * ones the canvas's edge would cut. Empty when no framed point has a position.
 */
export function edgePoints(scene: FitScene): number[] {
  let least = -1;
  let most = -1;
  for (let i = 0; i < scene.pointSizes.length; i += 1) {
    if (!(scene.pointSizes[i] > 0)) continue;
    const x = scene.positions[i * 2];
    if (!Number.isFinite(x) || !Number.isFinite(scene.positions[i * 2 + 1]))
      continue;
    if (least === -1 || x < scene.positions[least * 2]) least = i;
    if (most === -1 || x > scene.positions[most * 2]) most = i;
  }
  if (least === -1) return [];
  return least === most ? [least] : [least, most];
}

/** The most of a canvas's width the room for a name takes on each side, so a
 * long name never shrinks the graph to a sliver. */
export const MAX_LABEL_SIDE_SHARE = 0.25;

/**
 * The margin a fit keeps at the left and right of a canvas `widthPx` wide:
 * `marginPx`, or half the widest of the names drawn centred over the points
 * there and over the selection, plus half the margin, so none of them is cut
 * by the canvas's edge; at most {@link MAX_LABEL_SIDE_SHARE} of the width.
 */
export function labelSideMarginPx(
  marginPx: number,
  labelWidthsPx: readonly number[],
  widthPx: number,
): number {
  let widest = 0;
  for (const width of labelWidthsPx)
    if (Number.isFinite(width) && width > widest) widest = width;
  if (widest === 0) return marginPx;
  const room = widest / 2 + marginPx / 2;
  const most = widthPx > 0 ? widthPx * MAX_LABEL_SIDE_SHARE : room;
  return Math.max(marginPx, Math.min(room, most));
}

/** The zoom a pick from outside (a search hit) brings its node to, on a canvas
 * at least {@link PICK_FULL_WIDTH_REM} wide. */
export const PICK_ZOOM = 3;

/** The canvas width, in rem, from which a pick zooms to {@link PICK_ZOOM}:
 * the least free canvas of the wide band. */
export const PICK_FULL_WIDTH_REM = 30;

/**
 * The zoom of a pick on a canvas `widthPx` wide, with one rem `remPx`
 * pixels: {@link PICK_ZOOM}, less in proportion on a narrower canvas, so a
 * phone shows as much of the graph around the pick as a wider pane
 * ({@link pickZoomForNames} eases it out further where a name near the pick
 * would still be cut); never past `maxZoom`, the zoom ceiling. On the phone's 269 px canvas at 16 px a rem that is 3 x 269 / 480,
 * about 1.7.
 */
export function pickZoom(
  widthPx: number,
  remPx: number,
  maxZoom: number,
): number {
  const full = PICK_FULL_WIDTH_REM * remPx;
  const share =
    full > 0 && widthPx > 0 && Number.isFinite(widthPx)
      ? Math.min(widthPx / full, 1)
      : 1;
  return Math.min(PICK_ZOOM * share, maxZoom);
}

/** A name drawn over a point near a pick: where the point lies from the
 * picked point, in space units, and the name's size in pixels. */
export interface NearName {
  readonly dx: number;
  readonly dy: number;
  readonly widthPx: number;
  /** From the point up to the name's top edge: the name is drawn centred
   * above its point. */
  readonly heightPx: number;
  /** The picked point's own name. */
  readonly own?: boolean;
}

/** The part of the canvas `view` left free, in screen pixels: a covered
 * edge keeps the view's margin; the canvas's own edges keep none. */
function freeBounds(view: SheetView): {
  readonly left: number;
  readonly right: number;
  readonly top: number;
  readonly bottom: number;
} {
  const gap = Math.max(view.marginPx ?? SHEET_MARGIN_PX, 0);
  const share = (v: number): number => clamp(v, 0, 1);
  const margin = (covered: number): number => (covered > 0 ? gap : 0);
  return {
    left: view.width * share(view.covered.left) + margin(view.covered.left),
    right:
      view.width * (1 - share(view.covered.right)) - margin(view.covered.right),
    top: view.height * share(view.covered.top) + margin(view.covered.top),
    bottom:
      view.height * (1 - share(view.covered.bottom)) -
      margin(view.covered.bottom),
  };
}

/**
 * The least share of the pick zoom a pick eases out to, to fit the names
 * near it. At half the pick zoom the picked point's own neighbourhood still
 * fills the free part, so the reader keeps the node they asked for in view;
 * further out a hub's ring of names would win over the node itself. A name
 * still cut at that zoom is read in the info box.
 */
export const PICK_ZOOM_FLOOR_SHARE = 0.5;

/**
 * The least zoom a pick at `atZoom` eases out to: never below the smaller of
 * `before`, the zoom before the pick, and `fitAll`, the zoom that frames
 * the whole drawn graph ({@link fitAllZoom}), so a pick never shows less of
 * its node than the camera already did; never below
 * {@link PICK_ZOOM_FLOOR_SHARE} of `atZoom`; never above `atZoom`. An
 * unknown zoom counts for nothing.
 */
export function pickZoomFloor(
  atZoom: number,
  before: number,
  fitAll: number,
): number {
  const known = [before, fitAll].filter((z) => Number.isFinite(z) && z > 0);
  const least = known.length === 0 ? 0 : Math.min(...known);
  return Math.min(atZoom, Math.max(least, PICK_ZOOM_FLOOR_SHARE * atZoom));
}

/**
 * The zoom at which the drawn points of `scene` span the part of the canvas
 * `view` left free, on the axis that needs the least; `kx` and `ky` are the
 * screen pixels per space unit at zoom 1. Infinite when the drawn points
 * have no extent.
 */
export function fitAllZoom(
  scene: FitScene,
  view: SheetView,
  kx: number,
  ky: number,
): number {
  let minX = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (let i = 0; i < scene.pointSizes.length; i += 1) {
    if (!(scene.pointSizes[i] > 0)) continue;
    const x = scene.positions[i * 2];
    const y = scene.positions[i * 2 + 1];
    if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  const free = freeBounds(view);
  const spanZoom = (room: number, span: number, k: number): number =>
    span > 0 && Math.abs(k) > 0
      ? Math.max(room, 0) / (span * Math.abs(k))
      : Number.POSITIVE_INFINITY;
  return Math.min(
    spanZoom(free.right - free.left, maxX - minX, kx),
    spanZoom(free.bottom - free.top, maxY - minY, ky),
  );
}

/**
 * Where a pick at zoom `scale` moves its point from `target`, in screen
 * pixels, so that the names near it (`names`, as for {@link pickZoomForNames})
 * lie centred in the part of the canvas left free, when at `scale` they do not
 * all lie inside it: a wide lit chain is shown around its middle, not with
 * the picked point at the centre and its names cut on one side. The picked
 * point's own name stays inside. Nothing moves when every name lies inside.
 */
export function pickShift(
  scale: number,
  target: { readonly x: number; readonly y: number },
  names: readonly NearName[],
  view: SheetView,
  kx: number,
  ky: number,
): { readonly x: number; readonly y: number } {
  const free = freeBounds(view);
  const own = names.find((name) => name.own === true);
  // On one axis: the names' box around the picked point, `lo` to `hi`, and
  // the picked name's own edges.
  const axis = (
    at: number,
    low: number,
    high: number,
    edges: (name: NearName) => readonly [number, number],
  ): number => {
    let lo = Number.POSITIVE_INFINITY;
    let hi = Number.NEGATIVE_INFINITY;
    for (const name of names) {
      const [a, b] = edges(name);
      if (a < lo) lo = a;
      if (b > hi) hi = b;
    }
    if (!Number.isFinite(lo) || !Number.isFinite(hi)) return 0;
    if (at + lo >= low && at + hi <= high) return 0;
    const [ownLo, ownHi] = own === undefined ? [0, 0] : edges(own);
    const least = low - ownLo;
    const most = high - ownHi;
    if (least > most) return 0;
    const centred = (low + high) / 2 - (lo + hi) / 2;
    return clamp(centred, least, most) - at;
  };
  return {
    x: axis(target.x, free.left, free.right, (name) => {
      const x = name.dx * kx * scale;
      return [x - name.widthPx / 2, x + name.widthPx / 2];
    }),
    y: axis(target.y, free.top, free.bottom, (name) => {
      const y = name.dy * ky * scale;
      return [y - name.heightPx, y];
    }),
  };
}

/**
 * The zoom a pick takes so that the names of the picked point and of the
 * drawn points one edge from it lie in the part of the canvas left free:
 * `atZoom` when they all do, else less, the camera easing out until they do.
 * The pick puts its point at `target`; `kx` and `ky` are the screen pixels
 * per space unit at zoom 1, signed by each axis's direction. A covered edge
 * keeps the view's margin; the canvas's own edges keep none. A name that no
 * zoom brings inside, one wider than the room on its side, is left out of the
 * reckoning, so it never takes the camera out to nothing. The zoom never
 * goes below `floor` ({@link pickZoomFloor}), so one far name never takes
 * the camera out to the whole graph.
 */
export function pickZoomForNames(
  atZoom: number,
  target: { readonly x: number; readonly y: number },
  names: readonly NearName[],
  view: SheetView,
  kx: number,
  ky: number,
  floor = 0,
): number {
  const { left, right, top, bottom } = freeBounds(view);
  let fitted = atZoom;
  // On one axis the name's edges move with the zoom as `at + c * z`: moving
  // toward `high` they bound the zoom by the room left there; a name that
  // already fails at zoom 0 cannot be helped.
  const bound = (
    at: number,
    c: number,
    low: number,
    high: number,
    lowEdge: number,
    highEdge: number,
  ): void => {
    if (c > 0) {
      const room = high - highEdge - at;
      if (room > 0) fitted = Math.min(fitted, room / c);
    } else if (c < 0) {
      const room = at + lowEdge - low;
      if (room > 0) fitted = Math.min(fitted, room / -c);
    }
  };
  for (const name of names) {
    const half = name.widthPx / 2;
    bound(target.x, name.dx * kx, left, right, -half, half);
    bound(target.y, name.dy * ky, top, bottom, -name.heightPx, 0);
  }
  return Math.max(fitted, Math.min(floor, atZoom));
}

/**
 * Whether the camera frames the whole graph again: the selection was just
 * cleared (the second Escape, Close, or a click on the background), so the
 * view zoomed onto it gives way to the whole graph, in one move.
 */
export function refitsOnClear(was: string | null, now: string | null): boolean {
  return was !== null && now === null;
}
