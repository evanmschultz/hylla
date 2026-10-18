// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { EDGE_PX, TRAVEL_PX } from "./backSwipe";
import { atEdge, swipeStep, trackFileSwipe } from "./fileSwipe";

afterEach(() => {
  document.body.replaceChildren();
});

describe("which file a sideways swipe moves to (DL-662 item 1)", () => {
  const mid = { x: 200, y: 300 };

  it("a finger moving left is the next file, moving right the previous", () => {
    expect(swipeStep(mid, { x: mid.x - TRAVEL_PX, y: mid.y })).toBe(1);
    expect(swipeStep(mid, { x: mid.x + TRAVEL_PX, y: mid.y })).toBe(-1);
  });

  it("a short slide, or one more down than across, moves nowhere", () => {
    expect(swipeStep(mid, { x: mid.x - TRAVEL_PX + 1, y: mid.y })).toBe(0);
    expect(swipeStep(mid, { x: mid.x - 80, y: mid.y + 90 })).toBe(0);
  });

  it("leaves a swipe from the left edge to back, which the app answers once", () => {
    expect(swipeStep({ x: EDGE_PX, y: 300 }, { x: 250, y: 300 })).toBe(0);
  });
});

/** An element that scrolls sideways by `room` px, scrolled to `left`. */
function scroller(room: number, left: number, overflowX = "auto"): HTMLElement {
  const el = document.createElement("section");
  el.style.overflowX = overflowX;
  Object.defineProperty(el, "clientWidth", { value: 300 });
  Object.defineProperty(el, "scrollWidth", { value: 300 + room });
  el.scrollLeft = left;
  return el;
}

describe("a zoomed file pans before it changes file (DL-662 item 3)", () => {
  it("is at its edge only where nothing under the finger can still pan that way", () => {
    const root = document.createElement("div");
    const view = scroller(500, 200);
    const finger = document.createElement("img");
    view.append(finger);
    root.append(view);
    document.body.append(root);
    expect([atEdge(finger, root, 1), atEdge(finger, root, -1)]).toEqual([
      false,
      false,
    ]);
    view.scrollLeft = 500;
    expect([atEdge(finger, root, 1), atEdge(finger, root, -1)]).toEqual([
      true,
      false,
    ]);
    view.scrollLeft = 0;
    expect([atEdge(finger, root, 1), atEdge(finger, root, -1)]).toEqual([
      false,
      true,
    ]);
  });

  it("counts only views that scroll: content spilling past a plain box does not hold a swipe", () => {
    const root = document.createElement("div");
    const spill = scroller(500, 0, "visible");
    const finger = document.createElement("span");
    spill.append(finger);
    root.append(spill);
    document.body.append(root);
    expect(atEdge(finger, root, 1)).toBe(true);
  });

  it("looks no higher than the viewer", () => {
    const page = scroller(500, 200);
    const root = document.createElement("div");
    const finger = document.createElement("span");
    root.append(finger);
    page.append(root);
    document.body.append(page);
    expect(atEdge(finger, root, 1)).toBe(true);
  });
});

/** One finger from `from` to `to` on `on`, as the page's touch events. */
function slide(
  on: Element,
  from: { x: number; y: number },
  to: { x: number; y: number },
): void {
  const send = (type: string, touches: object[], changed: object[]) => {
    const e = new Event(type, { bubbles: true });
    Object.assign(e, { touches, changedTouches: changed });
    on.dispatchEvent(e);
  };
  const start = { clientX: from.x, clientY: from.y };
  const end = { clientX: to.x, clientY: to.y };
  send("touchstart", [start], [start]);
  send("touchend", [], [end]);
}

describe("following a swipe on the viewer", () => {
  it("reads the edge where the finger lands, so the pan that reaches it never also turns the page", () => {
    const root = document.createElement("div");
    const view = scroller(500, 200);
    const finger = document.createElement("img");
    view.append(finger);
    root.append(view);
    document.body.append(root);
    const onStep = vi.fn();
    const stop = trackFileSwipe(root, onStep);

    // Lands mid-pan; the pan carries the view to its edge before the lift.
    const e = new Event("touchstart", { bubbles: true });
    Object.assign(e, {
      touches: [{ clientX: 300, clientY: 300 }],
      changedTouches: [{ clientX: 300, clientY: 300 }],
    });
    finger.dispatchEvent(e);
    view.scrollLeft = 500;
    const up = new Event("touchend", { bubbles: true });
    Object.assign(up, {
      touches: [],
      changedTouches: [{ clientX: 150, clientY: 300 }],
    });
    finger.dispatchEvent(up);
    expect(onStep).not.toHaveBeenCalled();

    // At the edge now, the next swipe turns it.
    slide(finger, { x: 300, y: 300 }, { x: 150, y: 300 });
    expect(onStep).toHaveBeenCalledWith(1);
    stop();
    slide(finger, { x: 300, y: 300 }, { x: 150, y: 300 });
    expect(onStep).toHaveBeenCalledTimes(1);
  });

  it("leaves a finger that selects text to the selection", () => {
    const root = document.createElement("div");
    const words = document.createElement("p");
    words.textContent = "a line of the file, held and dragged to select";
    root.append(words);
    document.body.append(root);
    const onStep = vi.fn();
    trackFileSwipe(root, onStep);
    const send = (type: string, x: number) => {
      const e = new Event(type, { bubbles: true });
      const t = [{ clientX: x, clientY: 300 }];
      Object.assign(e, {
        touches: type === "touchend" ? [] : t,
        changedTouches: t,
      });
      words.dispatchEvent(e);
    };
    send("touchstart", 300);
    // A held finger starts a selection, and the drag widens it.
    window.getSelection()?.selectAllChildren(words);
    send("touchend", 100);
    expect(onStep).not.toHaveBeenCalled();
    window.getSelection()?.removeAllRanges();
  });

  it("still turns when what the finger landed on is replaced mid-swipe, as a file's Loading… is by the file", () => {
    const root = document.createElement("div");
    const loading = document.createElement("p");
    loading.textContent = "Loading…";
    root.append(loading);
    document.body.append(root);
    const onStep = vi.fn();
    trackFileSwipe(root, onStep);
    const send = (type: string, x: number) => {
      const e = new Event(type, { bubbles: true });
      const t = [{ clientX: x, clientY: 300 }];
      Object.assign(e, {
        touches: type === "touchend" ? [] : t,
        changedTouches: t,
      });
      // The browser sends every event of a touch to where it landed.
      loading.dispatchEvent(e);
    };
    send("touchstart", 300);
    loading.replaceWith(document.createElement("img"));
    send("touchend", 100);
    expect(onStep).toHaveBeenCalledWith(1);
  });

  it("leaves a pinch to the zoom", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onStep = vi.fn();
    trackFileSwipe(root, onStep);
    // One finger, then a second; they lift one at a time, far apart.
    const send = (type: string, touches: object[], changed: object[]) => {
      const e = new Event(type, { bubbles: true });
      Object.assign(e, { touches, changedTouches: changed });
      root.dispatchEvent(e);
    };
    const a = { clientX: 300, clientY: 300 };
    const b = { clientX: 320, clientY: 320 };
    send("touchstart", [a], [a]);
    send("touchstart", [a, b], [b]);
    send("touchend", [b], [{ clientX: 100, clientY: 300 }]);
    send("touchend", [], [{ clientX: 100, clientY: 320 }]);
    expect(onStep).not.toHaveBeenCalled();
    // The next one-finger swipe counts again.
    slide(root, { x: 300, y: 300 }, { x: 100, y: 300 });
    expect(onStep).toHaveBeenCalledWith(1);
  });
});
