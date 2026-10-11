import type {
  MouseEvent as ReactMouseEvent,
  PointerEvent as ReactPointerEvent,
  TouchEvent as ReactTouchEvent,
} from "react";
import { useRef } from "react";

/** A finger drifting further than this is a scroll, not a tap. */
export const TAP_SLOP_PX = 10;

/**
 * How long a click may still follow the tap it belongs to. Longer than
 * WebKit's double-tap wait, which can hold a tap's click back.
 */
const CLICK_AFTER_TAP_MS = 1000;

function cancelLift(e: TouchEvent): void {
  if (e.cancelable) e.preventDefault();
}

export type TapHandlers = {
  onPointerDown: (e: ReactPointerEvent<HTMLElement>) => void;
  onPointerMove: (e: ReactPointerEvent<HTMLElement>) => void;
  onPointerUp: (e: ReactPointerEvent<HTMLElement>) => void;
  onPointerCancel: () => void;
  onTouchEnd: (e: ReactTouchEvent<HTMLElement>) => void;
  onClick: (e: ReactMouseEvent<HTMLElement>) => void;
};

/**
 * Runs `act` when a finger completes a tap, and on a click that no finger
 * made: a keyboard's Enter or Space, or a screen reader's activation.
 *
 * iOS WebKit can hold a tap's click back, or never send it: inside a scroll
 * container a page's `touch-action` does not reach, and a held tap can end
 * with no click. The press and the lift always arrive, so the tap is read from
 * them. The click that may still follow is cancelled where WebKit allows it
 * (`touchend`) and ignored where it does not, so one tap acts once, and a
 * control that closes under the finger leaves no click for what is beneath.
 */
export function useTap(act: () => void): TapHandlers {
  const latest = useRef(act);
  latest.current = act;
  const press = useRef<{ id: number; x: number; y: number } | null>(null);
  const tappedAt = useRef<number | null>(null);
  const liftedHere = useRef(false);

  return {
    onPointerDown: (e) => {
      press.current =
        e.pointerType === "touch" || e.pointerType === "pen"
          ? { id: e.pointerId, x: e.clientX, y: e.clientY }
          : null;
    },
    onPointerMove: (e) => {
      const p = press.current;
      if (p === null || p.id !== e.pointerId) return;
      if (Math.hypot(e.clientX - p.x, e.clientY - p.y) > TAP_SLOP_PX)
        press.current = null;
    },
    onPointerUp: (e) => {
      const p = press.current;
      press.current = null;
      if (p === null || p.id !== e.pointerId) return;
      if (Math.hypot(e.clientX - p.x, e.clientY - p.y) > TAP_SLOP_PX) return;
      tappedAt.current = performance.now();
      liftedHere.current = true;
      // The lift's touchend comes after this, at this element. A control the
      // tap takes away has left the page by then, and React hears nothing
      // from an element off the page, so the element is told itself: else
      // WebKit's default moves focus out of the field being typed in, and the
      // keyboard goes with it.
      e.currentTarget.addEventListener("touchend", cancelLift, { once: true });
      latest.current();
    },
    onPointerCancel: () => {
      press.current = null;
    },
    onTouchEnd: (e) => {
      if (!liftedHere.current) return;
      liftedHere.current = false;
      if (e.cancelable) e.preventDefault();
    },
    onClick: () => {
      liftedHere.current = false;
      const at = tappedAt.current;
      tappedAt.current = null;
      if (at !== null && performance.now() - at < CLICK_AFTER_TAP_MS) return;
      latest.current();
    },
  };
}
