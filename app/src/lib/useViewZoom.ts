/**
 * Zoom for a view that scrolls what it zooms: a PDF's pages, a picture.
 *
 * Zoom changes the size of what is laid out, never a CSS transform, so the
 * browser scrolls and tiles it as any page: only what is on screen is drawn,
 * and a pan is the platform's own scroll.
 *
 * Every way in changes one number and keeps the point under the fingers, or
 * the pointer, where it was: a two-finger pinch, a trackpad pinch (Ctrl-scroll
 * in most engines, gesture events in WebKit), the caller's buttons and keys.
 */

import {
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

/** A point in the view's own box, in CSS px. */
export interface ZoomPoint {
  x: number;
  y: number;
}

/** A point in the view, and where in the whole content it sits. */
interface Anchor extends ZoomPoint {
  fx: number;
  fy: number;
}

/** WebKit's pinch event; only its scale and centre are read. */
interface WebKitGesture extends Event {
  scale: number;
  clientX?: number;
  clientY?: number;
}

export interface ViewZoom {
  /** The zoom level shown now. */
  level: number;
  /** Changes zoom, keeping the point at `at` (default the middle) in place. */
  zoomTo: (next: number, at?: ZoomPoint) => void;
  /** Spread on the element whose touches pinch. */
  gestures: {
    onPointerDown: (e: ReactPointerEvent) => void;
    onPointerMove: (e: ReactPointerEvent) => void;
    onPointerUp: (e: ReactPointerEvent) => void;
    onPointerCancel: (e: ReactPointerEvent) => void;
  };
}

/**
 * @param view the scrolling element; `null` until it is mounted
 * @param clamp bounds a level; read fresh on every change, so a bound that
 *   depends on the view's size may change with it
 */
export function useViewZoom(
  view: HTMLElement | null,
  clamp: (level: number) => number,
): ViewZoom {
  const [zoom, setZoom] = useState(1);
  /** Zoom as last asked for, ahead of the render that shows it. */
  const asked = useRef(1);
  const anchor = useRef<Anchor | null>(null);
  const bound = useRef(clamp);
  bound.current = clamp;

  const zoomTo = useCallback(
    (next: number, at?: ZoomPoint) => {
      const to = bound.current(next);
      asked.current = to;
      if (view) {
        const x = at?.x ?? view.clientWidth / 2;
        const y = at?.y ?? view.clientHeight / 2;
        anchor.current = {
          x,
          y,
          fx: (view.scrollLeft + x) / Math.max(1, view.scrollWidth),
          fy: (view.scrollTop + y) / Math.max(1, view.scrollHeight),
        };
      }
      setZoom(to);
    },
    [view],
  );

  // After the content takes its new size, put the anchored point back.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs for each zoom, which is what moves the point
  useLayoutEffect(() => {
    const a = anchor.current;
    anchor.current = null;
    if (!view || !a) return;
    view.scrollLeft = a.fx * view.scrollWidth - a.x;
    view.scrollTop = a.fy * view.scrollHeight - a.y;
  }, [zoom, view]);

  const fingers = useRef(new Map<number, ZoomPoint>());
  /** The fingers' spread, and the zoom level, when a pinch began. */
  const pinch = useRef<{ distance: number; level: number } | null>(null);

  // A trackpad pinch. Not passive: left alone, it would zoom the whole
  // window instead of the view.
  useEffect(() => {
    if (!view) return;
    const at = (x: number, y: number): ZoomPoint => {
      const box = view.getBoundingClientRect();
      return { x: x - box.left, y: y - box.top };
    };
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      zoomTo(
        asked.current * Math.exp(-e.deltaY * 0.01),
        at(e.clientX, e.clientY),
      );
    };
    let gestureFrom = 1;
    const onGestureStart = (e: Event) => {
      e.preventDefault();
      gestureFrom = asked.current;
    };
    const onGestureChange = (e: Event) => {
      e.preventDefault();
      // Two fingers on a touch screen are already the pointer pinch's.
      if (pinch.current !== null) return;
      const g = e as WebKitGesture;
      if (!Number.isFinite(g.scale) || g.scale <= 0) return;
      const point =
        typeof g.clientX === "number" && typeof g.clientY === "number"
          ? at(g.clientX, g.clientY)
          : undefined;
      zoomTo(gestureFrom * g.scale, point);
    };
    view.addEventListener("wheel", onWheel, { passive: false });
    view.addEventListener("gesturestart", onGestureStart, { passive: false });
    view.addEventListener("gesturechange", onGestureChange, { passive: false });
    view.addEventListener("gestureend", onGestureStart, { passive: false });
    return () => {
      view.removeEventListener("wheel", onWheel);
      view.removeEventListener("gesturestart", onGestureStart);
      view.removeEventListener("gesturechange", onGestureChange);
      view.removeEventListener("gestureend", onGestureStart);
    };
  }, [view, zoomTo]);

  const spread = (): { distance: number; x: number; y: number } | null => {
    const [a, b] = [...fingers.current.values()];
    if (!a || !b) return null;
    const box = view?.getBoundingClientRect();
    return {
      distance: Math.hypot(a.x - b.x, a.y - b.y),
      x: (a.x + b.x) / 2 - (box?.left ?? 0),
      y: (a.y + b.y) / 2 - (box?.top ?? 0),
    };
  };

  const onPointerDown = (e: ReactPointerEvent) => {
    if (e.pointerType !== "touch") return;
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const now = fingers.current.size === 2 ? spread() : null;
    pinch.current = now
      ? { distance: now.distance, level: asked.current }
      : null;
  };
  const onPointerMove = (e: ReactPointerEvent) => {
    if (!fingers.current.has(e.pointerId)) return;
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const began = pinch.current;
    const now = began ? spread() : null;
    if (!began || !now || began.distance === 0) return;
    zoomTo(began.level * (now.distance / began.distance), now);
  };
  const onPointerEnd = (e: ReactPointerEvent) => {
    fingers.current.delete(e.pointerId);
    pinch.current = null;
  };

  return {
    level: zoom,
    zoomTo,
    gestures: {
      onPointerDown,
      onPointerMove,
      onPointerUp: onPointerEnd,
      onPointerCancel: onPointerEnd,
    },
  };
}
