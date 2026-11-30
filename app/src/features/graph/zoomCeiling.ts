/**
 * The closest the reader may zoom in. cosmos.gl sets no ceiling, and far past
 * any useful view its camera overflows.
 */
export const MAX_ZOOM = 40;

/**
 * Whether a zoom gesture that ended should be taken back to the ceiling: only
 * one that raised the zoom past it. A click or a pan ends a gesture at the
 * level it began, and a zoom out leaves the reader's own choice alone.
 */
export function shouldSnapBack(startLevel: number, endLevel: number): boolean {
  return endLevel > startLevel && endLevel > MAX_ZOOM * 1.001;
}

/** What a wheel needs for its zoom step. */
export interface WheelLike {
  deltaY: number;
  deltaMode: number;
  ctrlKey: boolean;
}

/** d3-zoom's default wheel delta, which cosmos.gl keeps: a wheel takes the zoom to zoom * 2^step. */
export function wheelStep(e: WheelLike): number {
  return (
    -e.deltaY *
    (e.deltaMode === 1 ? 0.05 : e.deltaMode ? 1 : 0.002) *
    (e.ctrlKey ? 10 : 1)
  );
}

export type WheelVerdict =
  | { kind: "pass" }
  | { kind: "swallow" }
  | { kind: "replace"; deltaY: number };

/**
 * A zoom-out always passes. A zoom-in that stays under the ceiling passes. One
 * that would pass it is swallowed at the ceiling, and elsewhere replaced by a
 * pixel-mode wheel whose step lands exactly on the ceiling.
 */
export function judgeWheel(zoom: number, e: WheelLike): WheelVerdict {
  const step = wheelStep(e);
  if (step <= 0 || zoom * 2 ** step <= MAX_ZOOM) return { kind: "pass" };
  if (!(zoom > 0) || zoom >= MAX_ZOOM) return { kind: "swallow" };
  return {
    kind: "replace",
    deltaY: -Math.log2(MAX_ZOOM / zoom) / (0.002 * (e.ctrlKey ? 10 : 1)),
  };
}

/**
 * Guards the host's wheel in the capture phase, ahead of the zoom behaviour on
 * its canvas. The replacement wheel goes to the same target at the same
 * pointer, and is never judged again. Returns the remover.
 */
export function installZoomCeiling(
  host: HTMLElement,
  getZoom: () => number,
): () => void {
  const sent = new WeakSet<Event>();
  const guard = (e: WheelEvent): void => {
    if (sent.has(e)) return;
    const verdict = judgeWheel(getZoom(), e);
    if (verdict.kind === "pass") return;
    e.preventDefault();
    e.stopPropagation();
    if (verdict.kind === "swallow") return;
    const rest = new WheelEvent("wheel", {
      bubbles: true,
      cancelable: true,
      clientX: e.clientX,
      clientY: e.clientY,
      screenX: e.screenX,
      screenY: e.screenY,
      ctrlKey: e.ctrlKey,
      shiftKey: e.shiftKey,
      altKey: e.altKey,
      metaKey: e.metaKey,
      deltaMode: 0,
      deltaY: verdict.deltaY,
    });
    sent.add(rest);
    e.target?.dispatchEvent(rest);
  };
  host.addEventListener("wheel", guard, { capture: true, passive: false });
  return () => host.removeEventListener("wheel", guard, { capture: true });
}
