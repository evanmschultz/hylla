import { LOCAL_KEYS, readLocal } from "@/lib/storageNames";
import { useCallback, useLayoutEffect, useRef } from "react";
import {
  applyDrag,
  applyResize,
  clampGeom,
  type Geom,
  type ResizeDir,
  type Viewport,
} from "./miniWindowGeometry";

const STORE_KEY = LOCAL_KEYS.miniWindowGeometry;

const viewport = (): Viewport => ({
  vw: window.innerWidth,
  vh: window.innerHeight,
});

function loadGeom(): Geom | null {
  try {
    const raw = readLocal(STORE_KEY);
    if (!raw) return null;
    const p = JSON.parse(raw) as Partial<Geom>;
    if (
      typeof p.x === "number" &&
      Number.isFinite(p.x) &&
      typeof p.y === "number" &&
      Number.isFinite(p.y) &&
      typeof p.w === "number" &&
      Number.isFinite(p.w) &&
      p.w > 0 &&
      typeof p.h === "number" &&
      Number.isFinite(p.h) &&
      p.h > 0
    ) {
      return { x: p.x, y: p.y, w: p.w, h: p.h };
    }
  } catch {
    // corrupt entry — fall back to default placement
  }
  return null;
}

function saveGeom(g: Geom) {
  try {
    window.localStorage.setItem(STORE_KEY, JSON.stringify(g));
  } catch {
    // private mode / quota — geometry just won't persist
  }
}

type Compute = (start: Geom, dx: number, dy: number, vp: Viewport) => Geom;

/** DOM-owned gesture geometry keeps chat renders from interrupting pointer input. */
export function useMiniWindowGeometry() {
  const ref = useRef<HTMLDivElement>(null);
  const geom = useRef<Geom | null>(null);
  const frame = useRef(0);
  const pending = useRef<Geom | null>(null);

  const flush = useCallback(() => {
    frame.current = 0;
    const el = ref.current;
    const g = pending.current;
    if (!el || !g) return;
    el.dataset.geometry = "fixed";
    el.style.position = "fixed";
    el.style.left = `${g.x}px`;
    el.style.top = `${g.y}px`;
    el.style.width = `${g.w}px`;
    el.style.height = `${g.h}px`;
  }, []);

  const write = useCallback(
    (g: Geom) => {
      geom.current = g;
      pending.current = g;
      if (frame.current === 0) frame.current = requestAnimationFrame(flush);
    },
    [flush],
  );

  useLayoutEffect(() => {
    const saved = loadGeom();
    if (saved) {
      geom.current = clampGeom(saved, viewport());
      pending.current = geom.current;
      flush();
    }
    const onResize = () => {
      if (geom.current) write(clampGeom(geom.current, viewport()));
    };
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      if (frame.current) cancelAnimationFrame(frame.current);
    };
  }, [flush, write]);

  const beginGesture = useCallback(
    (e: React.PointerEvent, compute: Compute, threshold: number) => {
      const el = e.currentTarget as HTMLElement;
      const pointerId = e.pointerId;
      const startX = e.clientX;
      const startY = e.clientY;
      const windowEl = ref.current;
      if (!windowEl) return;
      // CSS owns placement; pointer arithmetic needs its rendered rectangle,
      // including any entrance transform, rather than a cached layout size.
      const rect = windowEl.getBoundingClientRect();
      const start = { x: rect.x, y: rect.y, w: rect.width, h: rect.height };
      let latest = start;
      let armed = threshold <= 0;
      if (armed) {
        e.preventDefault();
        el.setPointerCapture?.(pointerId);
        document.body.style.userSelect = "none";
      }

      const onMove = (ev: PointerEvent) => {
        const dx = ev.clientX - startX;
        const dy = ev.clientY - startY;
        if (!armed) {
          if (Math.abs(dx) < threshold && Math.abs(dy) < threshold) return;
          armed = true;
          el.setPointerCapture?.(pointerId);
          document.body.style.userSelect = "none";
        }
        latest = compute(start, dx, dy, viewport());
        write(latest);
      };
      const onUp = () => {
        el.removeEventListener("pointermove", onMove);
        el.removeEventListener("pointerup", onUp);
        el.removeEventListener("pointercancel", onUp);
        if (!armed) return;
        el.releasePointerCapture?.(pointerId);
        document.body.style.userSelect = "";
        geom.current = clampGeom(latest, viewport());
        pending.current = geom.current;
        if (frame.current) cancelAnimationFrame(frame.current);
        flush();
        saveGeom(geom.current);
      };
      el.addEventListener("pointermove", onMove);
      el.addEventListener("pointerup", onUp);
      el.addEventListener("pointercancel", onUp);
    },
    [flush, write],
  );

  const onHeaderPointerDown = useCallback(
    (e: React.PointerEvent) => {
      if (e.button !== 0) return;
      const target = e.target as HTMLElement;
      if (
        target.closest(
          "button, input, select, textarea, a, [role], [data-no-drag]",
        )
      )
        return;
      beginGesture(e, applyDrag, 4);
    },
    [beginGesture],
  );

  const startResize = useCallback(
    (dir: ResizeDir) => (e: React.PointerEvent) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      beginGesture(
        e,
        (start, dx, dy, vp) => applyResize(start, dir, dx, dy, vp),
        0,
      );
    },
    [beginGesture],
  );

  return { ref, onHeaderPointerDown, startResize };
}
