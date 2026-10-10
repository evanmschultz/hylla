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
import type { PanelImperativeHandle } from "react-resizable-panels";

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

/** The row's width, from any panel the layout has sized. */
function rowOf(panels: readonly PanelImperativeHandle[]): number {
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
