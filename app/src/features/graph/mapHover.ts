/**
 * The map's hover box: which point it shows and when, and the words it
 * shows. No renderer and no DOM; the timing, the pointer rule and the words
 * are the flow's own (flowHover.ts, fromCodeFlow.ts).
 *
 * The renderer finds the point under the pointer itself; the canvas notes
 * the last pointer that moved or pressed on it. A mouse or a pen that rests on a
 * point with no button down shows its box after the flow's rest; a finger,
 * a press, a pan or a zoom never does. Nothing rests while the points still
 * move, since a box beside a moving point would be left behind. The hover
 * box moves nothing: what it changes is told to the caller only.
 */

import { createFlowHover, hoversWith } from "@/features/flow/flowHover";
import { kindWords } from "@/features/flow/fromCodeFlow";
import type { HyllaGraph } from "./toGraphology";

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
