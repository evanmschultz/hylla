import { type Ref, useCallback, useLayoutEffect, useState } from "react";

/**
 * How far a menu or popover stays from the screen's edges.
 *
 * Without it a menu wider than the room beside its button is pushed flush
 * against the edge: on a phone its rounded corner then meets the glass's
 * corner, and it reads as cut off. Every floating surface keeps the same
 * margin, so none sits closer to the edge than another.
 */
export const SCREEN_EDGE_GAP = 8;

export type Align = "start" | "center" | "end";

/** A stretch of the screen, left to right, in viewport px. */
interface Across {
  left: number;
  right: number;
}

/**
 * The alignment a surface `width` wide opens with under or over `trigger`:
 * the one asked for where it fits inside `screen` less `gap` each side, else
 * the first other that does, else the one asked for.
 *
 * A menu that fits no alignment is still moved inside the screen by the
 * positioning library; one that fits some alignment keeps an edge of its
 * button rather than floating free of it. The library cannot choose this
 * itself: it moves a menu along the screen before it tries another alignment,
 * so a menu that overflows is moved and never re-aligned.
 */
export function fittedAlign(
  asked: Align,
  trigger: Across,
  width: number,
  screen: Across,
  gap: number,
): Align {
  const left = screen.left + gap;
  const right = screen.right - gap;
  const middle = (trigger.left + trigger.right) / 2;
  const fits = (a: Align): boolean => {
    const start =
      a === "start"
        ? trigger.left
        : a === "end"
          ? trigger.right - width
          : middle - width / 2;
    return start >= left - 0.5 && start + width <= right + 0.5;
  };
  const order: Align[] =
    asked === "start"
      ? ["start", "end", "center"]
      : asked === "end"
        ? ["end", "start", "center"]
        : ["center", "start", "end"];
  return order.find(fits) ?? asked;
}

/**
 * The margin a surface `width` wide keeps from each edge of a screen `across`
 * wide: `gap`, or what the screen leaves where it is narrower than the surface
 * and both margins. A margin wider than that would push the surface off the
 * screen at one edge to keep it at the other.
 */
export function edgeGap(width: number, across: number, gap: number): number {
  return Math.max(0, Math.min(gap, Math.floor((across - width) / 2)));
}

/** Where a surface opens beside its control, and how far it keeps from the edges. */
export interface Fit {
  align: Align;
  gap: number;
}

/**
 * `asked`, or the alignment that keeps `content` inside the screen beside the
 * control that opened it (`fittedAlign`), and the margin it keeps there
 * (`edgeGap`). Read before the first paint, so the surface is never seen in
 * one place and then another.
 *
 * Read again on every frame while the surface is open: its control can move
 * under it, as Card actions moves to its own row when the phone's keyboard
 * goes, and the screen can narrow. The positioning library follows the
 * control, but with the alignment chosen where it stood, which may no longer
 * fit. No event says a control moved, so each frame is checked; nothing is
 * chosen again unless the control, the surface or the screen changed.
 *
 * Alignment is chosen only for a surface above or below its control: beside
 * it, alignment moves it up and down, which the screen's width says nothing
 * about.
 */
export function useFittedAlign(
  content: HTMLElement | null,
  asked: Align,
  side: "top" | "right" | "bottom" | "left" | undefined,
  gap: number,
): Fit {
  const [fit, setFit] = useState<Fit>({ align: asked, gap });
  useLayoutEffect(() => {
    if (content === null) {
      setFit({ align: asked, gap });
      return;
    }
    // Radix names the content's id on the control that opened it, only while
    // it is open. Held from the opening: as it closes the surface is still
    // drawn, and must not jump to the alignment asked for.
    const control =
      side === "left" || side === "right" || content.id === ""
        ? null
        : document.querySelector(`[aria-controls="${CSS.escape(content.id)}"]`);
    let seen = "";
    const choose = () => {
      const vv = window.visualViewport;
      const left = vv?.offsetLeft ?? 0;
      const across = vv?.width ?? document.documentElement.clientWidth;
      // The laid-out width: an opening surface is drawn scaled down, and its
      // box on screen is smaller than it.
      const width = content.offsetWidth;
      const trigger = control?.getBoundingClientRect();
      const now = [left, across, width, trigger?.left, trigger?.right].join();
      if (now === seen) return;
      seen = now;
      const kept = edgeGap(width, across, gap);
      const align =
        trigger == null
          ? asked
          : fittedAlign(
              asked,
              trigger,
              width,
              { left, right: left + across },
              kept,
            );
      setFit((was) =>
        was.align === align && was.gap === kept ? was : { align, gap: kept },
      );
    };
    choose();
    let frame = requestAnimationFrame(function watch() {
      choose();
      frame = requestAnimationFrame(watch);
    });
    return () => cancelAnimationFrame(frame);
  }, [content, asked, side, gap]);
  return fit;
}

/**
 * The element a component draws, held for itself, with the caller's own ref
 * still given it.
 */
export function useHeldRef<T>(
  outer: Ref<T> | undefined,
): [T | null, (node: T | null) => void] {
  const [held, setHeld] = useState<T | null>(null);
  const give = useCallback(
    (node: T | null) => {
      setHeld(node);
      if (typeof outer === "function") outer(node);
      else if (outer != null) outer.current = node;
    },
    [outer],
  );
  return [held, give];
}
