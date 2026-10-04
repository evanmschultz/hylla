import type { Terminal } from "@xterm/xterm";
import { type RefObject, useEffect, useState } from "react";
import { atHistoryTop } from "./historyTop";
import { getLiveSlotForLeaf } from "./rendererPool";
import { leafReplayCut, subscribeReplayCut } from "./useTerminalSession";

/**
 * `atHistoryTop` for a mirrored pane, kept current as the reader moves.
 * `surface` is where the finger lands, the cover over the grid included.
 */
export function useHistoryTop(
  leafId: number,
  active: boolean,
  surface: RefObject<HTMLElement | null>,
): boolean {
  const [top, setTop] = useState(false);
  useEffect(() => {
    if (!active) {
      setTop(false);
      return;
    }
    const el = surface.current;
    let frame = 0;
    let bound: Terminal | null = null;
    let sub: { dispose(): void } | null = null;
    const check = () => {
      frame = 0;
      const term = getLiveSlotForLeaf(leafId)?.term ?? null;
      if (term !== bound) {
        sub?.dispose();
        bound = term;
        sub = term ? term.onScroll(schedule) : null;
      }
      setTop(term !== null && atHistoryTop(term, leafReplayCut(leafId)));
    };
    const schedule = () => {
      if (frame === 0) frame = requestAnimationFrame(check);
    };
    const opts = { passive: true } as const;
    // The slot can be bound after this runs; a finger moving is looked at too.
    el?.addEventListener("touchmove", schedule, opts);
    el?.addEventListener("touchend", schedule, opts);
    const uncut = subscribeReplayCut(leafId, schedule);
    check();
    return () => {
      if (frame !== 0) cancelAnimationFrame(frame);
      sub?.dispose();
      el?.removeEventListener("touchmove", schedule);
      el?.removeEventListener("touchend", schedule);
      uncut();
    };
  }, [leafId, active, surface]);
  return top;
}
