import type { Terminal } from "@xterm/xterm";
import { type RefObject, useEffect, useState } from "react";
import { atHistoryTop } from "./historyTop";
import { getLiveSlotForLeaf, onLeafSlot } from "./rendererPool";
import { leafReplayCut, subscribeReplayCut } from "./useTerminalSession";

/** Where a phone pane's reader is in the terminal's history. */
export type HistoryView = {
  /** At the oldest row this phone holds, with older ones on the computer. */
  top: boolean;
  /** Above the live bottom, reading back. */
  back: boolean;
  /** The grid shows the oldest row it holds: nothing above it to scroll to. */
  oldest: boolean;
};

const AT_BOTTOM: HistoryView = { top: false, back: false, oldest: false };

/** Whether the view is above the newest rows of the normal screen. */
export function readingBack(term: Terminal): boolean {
  const buffer = term.buffer.active;
  // A full-screen program keeps its own history; its grid is always now.
  return buffer.type === "normal" && buffer.viewportY < buffer.baseY;
}

/**
 * Where the reader is in a phone pane's history, kept current as they move
 * and as the grid is resized: taking control resizes it, and a resize moves
 * the history without any scroll of the reader's. `surface` is where the
 * finger lands, the cover over the grid included.
 */
export function useHistoryView(
  leafId: number,
  active: boolean,
  surface: RefObject<HTMLElement | null>,
): HistoryView {
  const [view, setView] = useState<HistoryView>(AT_BOTTOM);
  useEffect(() => {
    if (!active) {
      setView(AT_BOTTOM);
      return;
    }
    const el = surface.current;
    let frame = 0;
    let bound: Terminal | null = null;
    let subs: { dispose(): void }[] = [];
    const check = () => {
      frame = 0;
      const term = getLiveSlotForLeaf(leafId)?.term ?? null;
      if (term !== bound) {
        for (const sub of subs) sub.dispose();
        bound = term;
        subs = term ? [term.onScroll(schedule), term.onResize(schedule)] : [];
      }
      const top = term !== null && atHistoryTop(term, leafReplayCut(leafId));
      const back = term !== null && readingBack(term);
      const oldest = term !== null && term.buffer.active.viewportY === 0;
      setView((was) =>
        was.top === top && was.back === back && was.oldest === oldest
          ? was
          : { top, back, oldest },
      );
    };
    const schedule = () => {
      if (frame === 0) frame = requestAnimationFrame(check);
    };
    const opts = { passive: true } as const;
    // A finger moving is looked at too: the gesture may outrun the scroll.
    el?.addEventListener("touchmove", schedule, opts);
    el?.addEventListener("touchend", schedule, opts);
    const uncut = subscribeReplayCut(leafId, schedule);
    // The slot is bound after this runs, and may come back as another
    // terminal: a history moved by wheel or keys is only heard once bound.
    const unslot = onLeafSlot(leafId, schedule);
    check();
    return () => {
      if (frame !== 0) cancelAnimationFrame(frame);
      for (const sub of subs) sub.dispose();
      el?.removeEventListener("touchmove", schedule);
      el?.removeEventListener("touchend", schedule);
      uncut();
      unslot();
    };
  }, [leafId, active, surface]);
  return view;
}
