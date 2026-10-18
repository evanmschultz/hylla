/**
 * What a card's file, open full screen on the phone (DL-677), offers the
 * view of the file inside it.
 *
 * The file fills the screen with no frame of its own, and its own controls
 * (a PDF's page count, Markdown's Raw and Rendered) go into the controls the
 * person shows with a tap, so they never take room from the file. A file
 * that holds words also says how to search it, so the controls can offer
 * Find.
 *
 * Absent everywhere else: the desktop and any other file keep their frames.
 */

import {
  clearHits,
  paintHits,
  rangesIn,
  revealRange,
  stepHit,
} from "@/lib/findInDom";
import { createContext, useContext, useEffect } from "react";

/** Where a search stands: the hit shown, counted from 1, of `count`. */
export interface FindState {
  count: number;
  /** 0 when nothing matches. */
  at: number;
}

/** How one open file is searched for text. */
export interface FileFinder {
  /** Finds `query` anew and shows the first hit; an empty query clears. */
  find(query: string): Promise<FindState>;
  /** Shows the next hit, after the last the first. */
  next(): Promise<FindState>;
  /** Shows the hit before, before the first the last. */
  previous(): Promise<FindState>;
  /** Takes every mark of the search off the file. */
  clear(): void;
}

export interface CardFileView {
  /** Where the file's own controls go: shown and hidden with the rest. */
  slot: HTMLElement | null;
  /** The file says how it is searched; `null` when it no longer can be. */
  setFinder: (finder: FileFinder | null) => void;
  /**
   * Whether the person turned on editing. A file opens to be read: an
   * editable text takes every tap as a place to type and raises the
   * keyboard, so the tap that shows the controls and the swipe to the next
   * file would never reach the viewer.
   */
  editing: boolean;
  /** The file says whether it can be edited at all, so Edit is offered. */
  setEditable: (editable: boolean) => void;
}

export const CardFileFull = createContext<CardFileView | null>(null);

export { FIND_ROOM_VAR, findRoomOf } from "@/lib/findInDom";

/** The smallest and largest a pinch makes words in a card's text file. */
export const TEXT_ZOOM_MIN = 0.75;
export const TEXT_ZOOM_MAX = 4;

/** A pinch's zoom of words, bounded. */
export function clampTextZoom(level: number): number {
  return Number.isFinite(level)
    ? Math.min(TEXT_ZOOM_MAX, Math.max(TEXT_ZOOM_MIN, level))
    : 1;
}

/** The text roles every size is drawn at (`globals.css`, DL-598). */
const TEXT_ROLES = ["small", "body", "label", "section", "panel", "page"];

/**
 * Draws every text role inside `el` at `level` times the size around it, so
 * a pinch grows the words and they wrap again in the same width, as a reader
 * view does. Roles, never the CSS zoom property: the page's own zoom is the
 * one thing that scales everything. Each size is read off a probe
 * as the page draws it, so it holds whatever the settings declare.
 */
export function scaleTextRoles(el: HTMLElement, level: number): void {
  for (const role of TEXT_ROLES) {
    el.style.removeProperty(`--fs-${role}`);
    el.style.removeProperty(`--lh-${role}`);
  }
  if (level === 1) return;
  const probe = document.createElement("span");
  probe.setAttribute("aria-hidden", "true");
  probe.style.position = "absolute";
  probe.style.visibility = "hidden";
  el.append(probe);
  try {
    const sizes = TEXT_ROLES.map((role) => {
      probe.className = `text-${role}`;
      const drawn = getComputedStyle(probe);
      return {
        role,
        size: Number.parseFloat(drawn.fontSize),
        line: Number.parseFloat(drawn.lineHeight),
      };
    });
    for (const { role, size, line } of sizes) {
      if (Number.isFinite(size)) {
        el.style.setProperty(`--fs-${role}`, `${size * level}px`);
      }
      if (Number.isFinite(line)) {
        el.style.setProperty(`--lh-${role}`, `${line * level}px`);
      }
    }
  } finally {
    probe.remove();
  }
}

/** The full-screen card file around this view; `null` anywhere else. */
export function useCardFileFull(): CardFileView | null {
  return useContext(CardFileFull);
}

/**
 * A finder over the words `root` has laid out, such as rendered Markdown:
 * every hit is marked, the current one more strongly, and brought to the
 * middle of the view.
 */
export function domFinder(root: () => Element | null): FileFinder {
  let hits: Range[] = [];
  let at = 0;
  const show = (): FindState => {
    const current = at === 0 ? null : (hits[at - 1] ?? null);
    paintHits(hits, current);
    if (current !== null) revealRange(current);
    return { count: hits.length, at };
  };
  return {
    async find(query) {
      const el = root();
      hits = el === null ? [] : rangesIn(el, query);
      at = hits.length === 0 ? 0 : 1;
      if (query === "") {
        clearHits();
        return { count: 0, at: 0 };
      }
      return show();
    },
    async next() {
      at = stepHit(at, hits.length, 1);
      return show();
    },
    async previous() {
      at = stepHit(at, hits.length, -1);
      return show();
    },
    clear() {
      hits = [];
      at = 0;
      clearHits();
    },
  };
}

/**
 * Offers `finder` to the full-screen card file around this view while it is
 * mounted. A new finder replaces the last; `null` offers none.
 */
export function useOfferFinder(finder: FileFinder | null): void {
  const full = useCardFileFull();
  const setFinder = full?.setFinder;
  useEffect(() => {
    if (setFinder === undefined || finder === null) return;
    setFinder(finder);
    return () => setFinder(null);
  }, [setFinder, finder]);
}

/**
 * Offers Edit in the full-screen card file around this view while it is
 * mounted and `editable`; returns whether the person turned editing on.
 * Anywhere else a view is edited as it always is, so `true`.
 */
export function useOfferEdit(editable: boolean): boolean {
  const full = useCardFileFull();
  const setEditable = full?.setEditable;
  useEffect(() => {
    if (setEditable === undefined || !editable) return;
    setEditable(true);
    return () => setEditable(false);
  }, [setEditable, editable]);
  return full === null || full.editing;
}
