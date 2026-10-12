/**
 * What a graph stage has selected, and how its keys move it. Kept apart from
 * the canvas so the rules a reader relies on (Esc unpins, Right goes to what
 * relies on this, the whole chain lights by default) are the code a test runs.
 */

import { useRef, useState } from "react";
import type { Depth } from "./chain";

interface Spot {
  x: number;
  y: number;
}

/** What the keys need from the picture: each node's level and where it is on screen. */
export interface KeyNav {
  levels: ReadonlyMap<string, number>;
  where: (ids: readonly string[]) => ReadonlyMap<string, Spot>;
}

export interface Preview {
  node: string;
  option: string;
}

export interface Selection {
  cursor: string | null;
  pinned: string | null;
  preview: Preview | null;
}

/** The whole chain lights until the reader asks for less. */
const DEFAULT_DEPTH: Depth = "all";

const KEYS = new Set([
  "ArrowLeft",
  "ArrowRight",
  "ArrowUp",
  "ArrowDown",
  "Enter",
  " ",
  "Escape",
]);

/** One step back: an option preview first, then the pin, then the cursor. */
function escapeStep(sel: Selection): Selection {
  if (sel.preview !== null) return { ...sel, preview: null };
  if (sel.pinned !== null) return { ...sel, pinned: null };
  return { ...sel, cursor: null };
}

/**
 * Nodes by level, built once per levels map: the code graph holds 22,000
 * nodes at one level, too many to regroup on every key.
 */
const levelIndex = new WeakMap<
  ReadonlyMap<string, number>,
  { byLevel: Map<number, string[]>; levelList: number[] }
>();

function indexLevels(levels: ReadonlyMap<string, number>): {
  byLevel: Map<number, string[]>;
  levelList: number[];
} {
  const known = levelIndex.get(levels);
  if (known !== undefined) return known;
  const byLevel = new Map<number, string[]>();
  for (const [id, l] of levels) {
    const at = byLevel.get(l);
    if (at === undefined) byLevel.set(l, [id]);
    else at.push(id);
  }
  const index = {
    byLevel,
    levelList: [...byLevel.keys()].sort((a, b) => a - b),
  };
  levelIndex.set(levels, index);
  return index;
}

/** Nodes at one level, top to bottom on screen, then left to right. */
function sortedAt(
  level: number,
  byLevel: ReadonlyMap<number, string[]>,
  nav: KeyNav,
): string[] {
  const ids = byLevel.get(level) ?? [];
  const where = nav.where(ids);
  return ids
    .map((id) => ({ id, p: where.get(id) ?? { x: 0, y: 0 } }))
    .sort((a, b) => a.p.y - b.p.y || a.p.x - b.p.x)
    .map((a) => a.id);
}

/**
 * The selection after a key, or null when the key is not the graph's.
 * Left goes to the level below (what this relies on), Right to the level above
 * (what relies on it), Up and Down to the neighbour on screen in the same level.
 */
export function stageKey(
  key: string,
  sel: Selection,
  nav: KeyNav,
): Selection | null {
  if (!KEYS.has(key)) return null;
  if (key === "Escape") return escapeStep(sel);
  const here = sel.cursor ?? sel.pinned;
  if (key === "Enter" || key === " ")
    return here === null ? sel : { ...sel, pinned: here };

  const { byLevel, levelList } = indexLevels(nav.levels);
  const go = (id: string | undefined): Selection =>
    id === undefined ? sel : { ...sel, cursor: id };

  if (here === null || !nav.levels.has(here))
    return go(sortedAt(levelList[0] ?? 0, byLevel, nav)[0]);
  const level = nav.levels.get(here) ?? 0;
  if (key === "ArrowUp" || key === "ArrowDown") {
    const ids = sortedAt(level, byLevel, nav);
    const i = ids.indexOf(here) + (key === "ArrowDown" ? 1 : -1);
    return i >= 0 && i < ids.length ? go(ids[i]) : sel;
  }
  const li = levelList.indexOf(level) + (key === "ArrowRight" ? 1 : -1);
  if (li < 0 || li >= levelList.length) return sel;
  // Across levels the cursor lands on the node nearest its own height.
  const from = nav.where([here]).get(here);
  const ids = byLevel.get(levelList[li]) ?? [];
  const where = nav.where(ids);
  let best = ids[0];
  let gap = Number.POSITIVE_INFINITY;
  for (const id of ids) {
    const p = where.get(id);
    const d = p && from ? Math.abs(p.y - from.y) : 0;
    if (d < gap) {
      gap = d;
      best = id;
    }
  }
  return go(best);
}

/** The stage's selection state, its depth, and the one key handler both the graph and the side panel use. */
export function useStage() {
  const [depth, setDepth] = useState<Depth>(DEFAULT_DEPTH);
  const [hover, setHover] = useState<string | null>(null);
  const [sel, setSelState] = useState<Selection>({
    cursor: null,
    pinned: null,
    preview: null,
  });
  // Two keys inside one frame must each start from the other's result.
  const latest = useRef(sel);
  latest.current = sel;
  const setSel = (next: Selection | ((s: Selection) => Selection)) => {
    const value = typeof next === "function" ? next(latest.current) : next;
    latest.current = value;
    setSelState(value);
  };

  /** Applies a key; returns the node the camera should bring on screen, if the cursor moved. */
  const key = (
    k: string,
    nav: KeyNav,
  ): { handled: boolean; moved: string | null } => {
    const was = latest.current;
    const next = stageKey(k, was, nav);
    if (next === null) return { handled: false, moved: null };
    const moved =
      next.cursor !== null && next.cursor !== was.cursor ? next.cursor : null;
    if (moved !== null) setHover(null);
    setSel(next);
    return { handled: true, moved };
  };

  return {
    depth,
    setDepth,
    hover,
    setHover,
    ...sel,
    key,
    /** Esc: one step back, so a keyboard reader keeps their place. */
    escape: () => setSel(escapeStep),
    /**
     * A click: pins the node and puts the cursor on it. A click on nothing
     * clears the selection whole, as the pointer has left the picture.
     */
    pick: (id: string | null) =>
      setSel({ cursor: id, pinned: id, preview: null }),
    /** The panel's close button: done with this node, nothing stays selected. */
    unpin: () => setSel({ cursor: null, pinned: null, preview: null }),
    setPreview: (preview: Preview | null) => setSel((s) => ({ ...s, preview })),
  };
}
