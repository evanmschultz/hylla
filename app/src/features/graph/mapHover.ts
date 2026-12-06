/**
 * The map's hover box: which point it shows and when, where it stands, and
 * the words it shows. No renderer and no DOM; the timing, the pointer rule and the words
 * are the flow's own (flowHover.ts, fromCodeFlow.ts).
 *
 * The renderer finds the point under the pointer itself; the canvas notes
 * the last pointer that moved or pressed on it. A mouse or a pen that rests on a
 * point with no button down shows its box after the flow's rest; a finger,
 * a press, a pan or a zoom never does. Nothing rests while the points still
 * move, since a box beside a moving point would be left behind. The hover
 * box moves nothing: what it changes is told to the caller only.
 */

import {
  createFlowHover,
  hoverPlace,
  hoversWith,
} from "@/features/flow/flowHover";
import { kindWords } from "@/features/flow/fromCodeFlow";
import type { HyllaGraph } from "./toGraphology";

/** A box on screen, in the canvas's own pixels. */
export type Rect = {
  readonly left: number;
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
};

/** A point the renderer found under the pointer. */
export interface MapHoverPoint {
  readonly id: string;
  /** Its index in the renderer's arrays. */
  readonly index: number;
  /** Where it is, in the renderer's space. */
  readonly position: readonly [number, number];
}

/**
 * The type of the pointer behind `event` when it may rest: a mouse or a pen
 * with no button down. A finger, a pressed pointer or a camera's event is
 * null.
 */
export function restingPointer(event: unknown): string | null {
  if (typeof event !== "object" || event === null) return null;
  const { pointerType, buttons } = event as {
    pointerType?: unknown;
    buttons?: unknown;
  };
  if (typeof pointerType !== "string" || !hoversWith(pointerType)) return null;
  return buttons === 0 ? pointerType : null;
}

/**
 * The move to send the renderer when a pointer comes onto the canvas with
 * no move of its own, as the init of a `pointermove` at the spot `event`
 * (a `pointerover`) gives; null for a pointer that may not rest, a second
 * pointer, or an event with no place. The renderer learns where the pointer
 * is from moves alone. An engine that tells of a pointer already resting
 * where the map appears tells it by `pointerover` with its place and no
 * move (WebKit does); an engine that gives no place until a move (Chromium
 * does) sends no `pointerover` before it, and the box waits for that move.
 */
export function moveFromOver(event: unknown): PointerEventInit | null {
  const type = restingPointer(event);
  if (type === null) return null;
  const { isPrimary, clientX, clientY } = event as {
    isPrimary?: unknown;
    clientX?: unknown;
    clientY?: unknown;
  };
  if (isPrimary !== true) return null;
  if (typeof clientX !== "number" || typeof clientY !== "number") return null;
  return {
    bubbles: true,
    cancelable: false,
    isPrimary: true,
    pointerType: type,
    buttons: 0,
    clientX,
    clientY,
  };
}

export interface MapHover {
  /** The renderer found `point` under the pointer `event` last told of. */
  over(point: MapHoverPoint, event: unknown): void;
  /** Ends the rest and hides the box shown, if any. */
  clear(): void;
  /** The point whose box shows, or null. */
  shown(): MapHoverPoint | null;
}

/**
 * A hover that calls `onChange` with the point once a pointer has rested on
 * it, and with null when a shown box goes. `still` says whether the points
 * have stopped moving.
 */
export function createMapHover(
  onChange: (point: MapHoverPoint | null) => void,
  still: () => boolean,
): MapHover {
  let resting: MapHoverPoint | null = null;
  let shown: MapHoverPoint | null = null;
  const hover = createFlowHover((id) => {
    shown = id !== null && resting?.id === id ? resting : null;
    onChange(shown);
  });
  return {
    over(point, event) {
      const type = restingPointer(event);
      if (type === null || !still()) return;
      if (point.id !== hover.over()) resting = point;
      hover.rest(point.id, type);
    },
    clear() {
      hover.clear();
      resting = null;
    },
    shown: () => shown,
  };
}

/**
 * Where the map's hover box of `size` stands beside its point's square
 * `target` in the canvas `room`: as the flow places it
 * ({@link hoverPlace}), but inside the part of the canvas the info box
 * `cover` leaves free beside the point, so it never lies under that box.
 * Of the free parts that hold the point, the first where the box fits whole
 * off its point wins, the largest first. When none holds it off its point,
 * the box keeps clear of the point even if it then crosses the info box: of
 * the places off the point (in each free part, then over the whole canvas),
 * the one the info box covers least wins, the earlier on a tie. The point is
 * what the pointer is on.
 */
export function mapHoverPlace(
  target: Rect,
  size: { readonly w: number; readonly h: number },
  room: { readonly w: number; readonly h: number },
  gap: number,
  cover: Rect | null,
): { left: number; top: number } {
  const c =
    cover === null
      ? null
      : {
          left: Math.max(0, cover.left),
          top: Math.max(0, cover.top),
          right: Math.min(room.w, cover.right),
          bottom: Math.min(room.h, cover.bottom),
        };
  if (c === null || c.left >= c.right || c.top >= c.bottom)
    return hoverPlace(target, size, room, gap);
  const offPoint = (p: { left: number; top: number }) =>
    p.left >= target.right ||
    p.left + size.w <= target.left ||
    p.top >= target.bottom ||
    p.top + size.h <= target.top;
  const x = (target.left + target.right) / 2;
  const y = (target.top + target.bottom) / 2;
  const frees: Rect[] = [
    { left: 0, top: 0, right: c.left, bottom: room.h },
    { left: c.right, top: 0, right: room.w, bottom: room.h },
    { left: 0, top: 0, right: room.w, bottom: c.top },
    { left: 0, top: c.bottom, right: room.w, bottom: room.h },
  ]
    .filter((f) => x >= f.left && x <= f.right && y >= f.top && y <= f.bottom)
    .sort(
      (a, b) =>
        (b.right - b.left) * (b.bottom - b.top) -
        (a.right - a.left) * (a.bottom - a.top),
    );
  const placed = frees.map((f) => {
    const w = f.right - f.left;
    const h = f.bottom - f.top;
    const at = hoverPlace(
      {
        left: target.left - f.left,
        top: target.top - f.top,
        right: target.right - f.left,
        bottom: target.bottom - f.top,
      },
      size,
      { w, h },
      gap,
    );
    const p = { left: at.left + f.left, top: at.top + f.top };
    return {
      ...p,
      fits: size.w + 2 * gap <= w && size.h + 2 * gap <= h && offPoint(p),
    };
  });
  const best = placed.find((p) => p.fits);
  if (best !== undefined) return { left: best.left, top: best.top };
  const whole = hoverPlace(target, size, room, gap);
  const covered = (p: { left: number; top: number }) =>
    Math.max(0, Math.min(p.left + size.w, c.right) - Math.max(p.left, c.left)) *
    Math.max(0, Math.min(p.top + size.h, c.bottom) - Math.max(p.top, c.top));
  let least: { left: number; top: number } | undefined;
  for (const p of [...placed, whole]) {
    if (!offPoint(p)) continue;
    if (least === undefined || covered(p) < covered(least)) least = p;
  }
  if (least !== undefined) return { left: least.left, top: least.top };
  const first = placed[0];
  return first === undefined ? whole : { left: first.left, top: first.top };
}

/**
 * What the map's hover box says of node `id`: its whole name, or its id
 * when the name is blank, and its kind in the flow's words, with a note when
 * the node has no summary yet (the map draws such a node faded). Null for a
 * node the graph does not hold.
 */
export function mapHoverWords(
  graph: HyllaGraph,
  id: string,
): { title: string; detail: string } | null {
  if (!graph.hasNode(id)) return null;
  const { label, kind, enriched } = graph.getNodeAttributes(id);
  const kindLine = kindWords(kind);
  return {
    title: label.trim() === "" ? id : label,
    detail: enriched ? kindLine : `${kindLine} · no summary yet`,
  };
}
