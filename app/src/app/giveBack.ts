/**
 * Gives panels back the size the person gave them (DL-606) once a window that
 * squeezed them has room again: a sidebar or a view beside the tabs comes
 * back at its own width, and a panel the window folded opens again, unless
 * the person folded it.
 *
 * Decided by fit, not by counting asks: a row with room for every wanted
 * width gets them, however fast the window moved through other widths on the
 * way, and a row without room is left as the layout drew it. An ask the
 * layout does not take (a constraint it holds) is not asked again until the
 * row or the wanted widths change, so nothing loops.
 */

import { useCallback, useEffect, useRef } from "react";
import type { PanelImperativeHandle, PanelSize } from "react-resizable-panels";

/** One panel the row may give back. */
export interface Wanted {
  panel: PanelImperativeHandle;
  /** The width the person last set, px. */
  wantPx: number;
  /** The person wants it open; `false` for one they folded or minimized. */
  open: boolean;
}

/** What one panel needs, given its state now. */
export type Step = "none" | "resize" | "expand";

/** A panel's state as the row is judged. */
export interface Now {
  wantPx: number;
  nowPx: number;
  collapsed: boolean;
  open: boolean;
}

/**
 * Within this many px, a panel is at its wanted width: less than the one
 * whole pixel a person sees once the width is drawn rounded.
 */
const SLACK_PX = 0.5;

/**
 * Frames one give-back may take: an unfold, then the width, then a check.
 * A layout that answers each ask with another drawing never runs on.
 */
const MAX_TRIES = 4;

/**
 * What each panel needs. Nothing at all where the wanted widths, with the
 * share the rest of the row must keep, do not fit the row: the layout's own
 * drawing stands until room comes back.
 *
 * @param restShare the least share of the row the other panels keep, 0..1
 */
export function planGiveBack(
  rowPx: number,
  panels: readonly Now[],
  restShare: number,
): Step[] {
  const none = panels.map((): Step => "none");
  if (!(rowPx > 0)) return none;
  // A panel drawn open holds its room whoever opened it: one the person
  // opened past what the window started folded is never folded again here
  // by another taking its width back.
  const wanted = panels.reduce(
    (sum, p) => sum + (p.open ? p.wantPx : p.collapsed ? 0 : p.nowPx),
    0,
  );
  if (wanted + rowPx * restShare > rowPx) return none;
  return panels.map((p): Step => {
    if (!p.open) return "none";
    if (p.collapsed) return "expand";
    return Math.abs(p.nowPx - p.wantPx) > SLACK_PX ? "resize" : "none";
  });
}

/** A sidebar as a window too narrow for it is judged. */
export interface Foldable {
  /** The least it can be dragged to before it folds, px. */
  minPx: number;
  /** What it keeps folded, px: a clickable edge, or nothing. */
  collapsedPx: number;
  collapsed: boolean;
}

/**
 * Which open sidebars a window too narrow for them folds, in screen order,
 * until those left open at their least, with the share the rest of the row
 * keeps, fit. Decided from the row and the declared least widths, never from
 * a width drawn mid-change. Where they cannot all fit, the layout draws every
 * one under its least, too narrow to use, rather than fold one. The fold is
 * the window's, never the person's: given back with room (`planGiveBack`).
 *
 * @param restShare the least share of the row the other panels keep, 0..1
 * @returns the indices to fold
 */
export function planWindowFolds(
  rowPx: number,
  panels: readonly Foldable[],
  restShare: number,
): number[] {
  if (!(rowPx > 0)) return [];
  let need = panels.reduce(
    (sum, p) => sum + (p.collapsed ? p.collapsedPx : p.minPx),
    0,
  );
  const folds: number[] = [];
  for (const [i, p] of panels.entries()) {
    if (need + rowPx * restShare <= rowPx) break;
    if (p.collapsed) continue;
    folds.push(i);
    need -= p.minPx - p.collapsedPx;
  }
  return folds;
}

/** One sidebar as `foldLayout` lays the row out. */
export interface FoldTarget extends Foldable {
  id: string;
  /** This one folds. */
  fold: boolean;
}

/**
 * The whole row with the sidebars `planWindowFolds` chose folded, every other
 * open sidebar at least at its least width, and the rest to `restId`. Asked
 * of the layout as one complete row: a sidebar the window has already
 * squeezed under its least leaves the row's shares invalid, and the layout
 * refuses a fold asked of one panel from there.
 *
 * @param layout the row now, panel id to percent
 */
export function foldLayout(
  layout: Readonly<Record<string, number>>,
  rowPx: number,
  sidebars: readonly FoldTarget[],
  restId: string,
): Record<string, number> {
  const next: Record<string, number> = { ...layout };
  const pct = (px: number) => (px / rowPx) * 100;
  let taken = 0;
  for (const s of sidebars) {
    const now = layout[s.id] ?? 0;
    next[s.id] =
      s.fold || s.collapsed ? pct(s.collapsedPx) : Math.max(now, pct(s.minPx));
    taken += next[s.id];
  }
  for (const id of Object.keys(next))
    if (id !== restId && !sidebars.some((s) => s.id === id)) taken += next[id];
  next[restId] = 100 - taken;
  return next;
}

/**
 * The row the panels share, px: the sum of the panels' drawn widths, as the
 * layout counts it. A press moves width between panels, never the sum.
 */
function groupPx(group: HTMLElement | null): number {
  if (group === null) return 0;
  let px = 0;
  for (const child of group.children)
    if (child instanceof HTMLElement && child.hasAttribute("data-panel"))
      px += child.offsetWidth;
  return px;
}

/**
 * The size the person just set a panel to, from the layout's own share of
 * the row: a panel's drawn width lags a press of a key, so the last press
 * would be saved one step behind. The row itself does not change under the
 * person's hand.
 *
 * @param layout the layout the group reported, panel id to percent
 * @param group the group's element, whose panels make the row
 */
export function sizeSetByPerson(
  layout: Readonly<Record<string, number>>,
  group: HTMLElement | null,
  id: string,
  panel: PanelImperativeHandle,
): PanelSize {
  const rowPx = groupPx(group);
  const share = layout[id];
  return rowPx > 0 && typeof share === "number"
    ? { asPercentage: share, inPixels: (share / 100) * rowPx }
    : panel.getSize();
}

/** The row's width, from any panel the layout has sized. */
export function rowOf(panels: readonly PanelImperativeHandle[]): number {
  for (const p of panels) {
    const { inPixels, asPercentage } = p.getSize();
    if (asPercentage > 0) return (inPixels * 100) / asPercentage;
  }
  return 0;
}

/**
 * Returns `ask(read, restShare)`: on the next frame, outside the layout's own
 * report (a resize asked inside it is reported again inside it), gives each
 * panel `read` lists back its wanted width where the row has room.
 */
export function useGiveBack(): (
  read: () => readonly Wanted[],
  restShare: number,
) => void {
  const frame = useRef(0);
  // The row, the wanted widths and the widths drawn after the last ask: the
  // same three again mean the ask was not taken, so it is not made again.
  const last = useRef<string | null>(null);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);
  return useCallback((read, restShare) => {
    let tries = 0;
    const attempt = () => {
      if (++tries > MAX_TRIES) return;
      const panels = read();
      const row = rowOf(panels.map((p) => p.panel));
      const state = () =>
        `${Math.round(row)}|${panels
          .map(
            (p) =>
              `${p.open}:${Math.round(p.wantPx)}:${p.panel.isCollapsed()}:${Math.round(p.panel.getSize().inPixels)}`,
          )
          .join(",")}`;
      const steps = planGiveBack(
        row,
        panels.map((p) => ({
          wantPx: p.wantPx,
          nowPx: p.panel.getSize().inPixels,
          collapsed: p.panel.isCollapsed(),
          open: p.open,
        })),
        restShare,
      );
      if (steps.every((s) => s === "none")) {
        last.current = null;
        return;
      }
      if (last.current === state()) return;
      panels.forEach((p, i) => {
        if (steps[i] === "expand") p.panel.expand();
      });
      panels.forEach((p, i) => {
        if (steps[i] !== "none") p.panel.resize(`${p.wantPx}px`);
      });
      last.current = state();
      // An unfold lays the row out again before a width can be asked of it:
      // the next frame asks again, and stops once an ask changes nothing.
      frame.current = requestAnimationFrame(attempt);
    };
    // Asked on the next frame, outside the layout's own report: a resize
    // asked inside it is reported again inside it.
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(attempt);
  }, []);
}
