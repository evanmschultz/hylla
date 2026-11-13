import type { Terminal } from "@xterm/xterm";
import {
  activeTouchSelection,
  type Cell,
  cellAt,
  type Follower,
  followPointer,
  gridOf,
  type TouchSelection,
  touchSelectionFor,
} from "./touchSelection";

/**
 * A mouse or trackpad in a phone terminal whose program took the mouse, as
 * Claude Code does. xterm would send every drag to that program and select
 * nothing; on a Mac a person holds Option to select, and an iPad has no such
 * key. So a drag with the primary button selects in the app's own selection
 * (`touchSelection.ts`), under the pointer, and Cmd+C or the bar's Copy
 * copies it. A click without a drag, any other button and the wheel are still
 * the program's. With the mouse not taken, xterm selects as it always does.
 *
 * Bound by the phone build only: the Mac keeps xterm's own mouse, Option and all.
 */

/** A pointer moving further than this with its button down is a drag. */
export const MOUSE_SLOP_PX = 4;

export type PointerTarget = {
  term: () => Terminal | null | undefined;
};

type Press = {
  down: MouseEvent;
  term: Terminal;
  anchor: Cell | null;
};

type Drag = { sel: TouchSelection; follower: Follower };

/**
 * The phone terminal's primary-button presses on `el`, while its program has
 * the mouse. A press is held back from xterm, in the capture phase, until it
 * is known: a drag past `MOUSE_SLOP_PX` selects and sends nothing; a release
 * without one is a click, and the press is sent on to xterm then, so the
 * program gets the press and this release in order. Returns the unbind.
 */
export function trackTerminalPointer(
  el: HTMLElement,
  target: PointerTarget,
): () => void {
  const win = el.ownerDocument.defaultView ?? window;
  /** Presses this sent on itself: xterm's to take. */
  const sentOn = new WeakSet<Event>();
  let press: Press | null = null;
  let drag: Drag | null = null;

  // On the window, in the capture phase: before xterm, which listens on its
  // element and on the document, and wherever the pointer goes.
  const listen = (on: boolean) => {
    if (on) {
      win.addEventListener("mousemove", onMove, true);
      win.addEventListener("mouseup", onUp, true);
    } else {
      win.removeEventListener("mousemove", onMove, true);
      win.removeEventListener("mouseup", onUp, true);
    }
  };

  const endDrag = (at: { x: number; y: number } | null) => {
    const d = drag;
    drag = null;
    if (!d) return;
    if (at) {
      d.follower.to(at.x, at.y);
      d.follower.flush();
    }
    d.follower.stop();
    d.sel.setDragging(false, "pointer");
  };

  /** The press ends with no release heard, as one let go outside the page. */
  const drop = () => {
    press = null;
    listen(false);
    endDrag(null);
  };

  const onDown = (e: MouseEvent) => {
    if (sentOn.has(e) || e.button !== 0) return;
    if (press) drop();
    const term = target.term();
    if (!term || term.modes.mouseTrackingMode === "none") return;
    if (!(e.target instanceof Node) || !term.element?.contains(e.target)) {
      return;
    }
    // Held back: no press report, and no focus or text selection by WebKit.
    e.stopPropagation();
    e.preventDefault();
    const grid = gridOf(term);
    press = {
      down: e,
      term,
      anchor: grid ? cellAt(grid, e.clientX, e.clientY) : null,
    };
    listen(true);
  };

  const onMove = (e: MouseEvent) => {
    const p = press;
    if (!p) return;
    // A program that asked for every motion would hear it otherwise.
    e.stopPropagation();
    // The button went up outside the page, where no release is heard.
    if ((e.buttons & 1) === 0) {
      drop();
      return;
    }
    if (!drag) {
      const dx = e.clientX - p.down.clientX;
      const dy = e.clientY - p.down.clientY;
      if (Math.hypot(dx, dy) <= MOUSE_SLOP_PX) return;
      drag = startDrag(p);
    }
    drag.follower.to(e.clientX, e.clientY);
  };

  const startDrag = (p: Press): Drag => {
    const sel = touchSelectionFor(p.term);
    // A new drag is a new selection, as on any screen with a mouse.
    sel.clear();
    sel.setDragging(true, "pointer");
    const follower = followPointer(sel, (grid, x, y) => {
      p.anchor ??= cellAt(grid, p.down.clientX, p.down.clientY);
      const cell = cellAt(grid, x, y);
      if (sel.holding) sel.move("b", cell);
      else sel.set(p.anchor, cell);
    });
    return { sel, follower };
  };

  const onUp = (e: MouseEvent) => {
    const p = press;
    if (!p || e.button !== 0) return;
    press = null;
    listen(false);
    if (drag) {
      e.stopPropagation();
      e.preventDefault();
      endDrag({ x: e.clientX, y: e.clientY });
      return;
    }
    // A click while a selection is held ends it, and goes nowhere else: the
    // same rule as a finger's tap.
    const held = activeTouchSelection();
    if (held?.term === p.term) {
      e.stopPropagation();
      e.preventDefault();
      held.clear();
      return;
    }
    // A click: xterm takes the press now and, as it does for any press,
    // listens on the document for the release, which is this event, going
    // on from the window to the document after this listener returns.
    sendOn(p);
  };

  const sendOn = (p: Press) => {
    const d = p.down;
    const again = new MouseEvent("mousedown", {
      bubbles: true,
      cancelable: true,
      composed: true,
      detail: d.detail,
      screenX: d.screenX,
      screenY: d.screenY,
      clientX: d.clientX,
      clientY: d.clientY,
      ctrlKey: d.ctrlKey,
      shiftKey: d.shiftKey,
      altKey: d.altKey,
      metaKey: d.metaKey,
      button: d.button,
      buttons: d.buttons,
    });
    sentOn.add(again);
    // The pressed cell may have been drawn again since: its element gone.
    const at =
      d.target instanceof Node &&
      d.target.isConnected &&
      p.term.element?.contains(d.target)
        ? d.target
        : p.term.element;
    at?.dispatchEvent(again);
  };

  el.addEventListener("mousedown", onDown, true);
  return () => {
    el.removeEventListener("mousedown", onDown, true);
    drop();
  };
}
