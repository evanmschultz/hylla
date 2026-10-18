// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { EDGE_PX, TRAVEL_PX, trackBackSwipe } from "./backSwipe";

/** One finger event on `on`, as a browser fills it. */
function touch(on: EventTarget, type: string, x: number, y = 300): void {
  const e = new Event(type, { bubbles: true });
  const at = [{ clientX: x, clientY: y }];
  Object.assign(e, {
    touches: type === "touchend" || type === "touchcancel" ? [] : at,
    changedTouches: at,
  });
  on.dispatchEvent(e);
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("the back swipe from the left edge", () => {
  it("goes back for a swipe in from the edge, and not for one that starts inside", () => {
    const back = vi.fn();
    const stop = trackBackSwipe(document, back);
    const line = document.body.appendChild(document.createElement("div"));
    touch(line, "touchstart", EDGE_PX - 4);
    touch(line, "touchend", EDGE_PX - 4 + TRAVEL_PX + 10);
    expect(back).toHaveBeenCalledTimes(1);
    touch(line, "touchstart", EDGE_PX + 40);
    touch(line, "touchend", EDGE_PX + 40 + TRAVEL_PX + 10);
    expect(back).toHaveBeenCalledTimes(1);
    stop();
  });

  // A view that redraws what is under the finger (an editor's lines) takes
  // the node the touch landed on off the page; the browser still ends the
  // touch there, where the page's own listener never hears it.
  it("still goes back when the node the finger landed on leaves the page mid-swipe", () => {
    const back = vi.fn();
    const stop = trackBackSwipe(document, back);
    const line = document.body.appendChild(document.createElement("div"));
    touch(line, "touchstart", 4);
    line.remove();
    touch(line, "touchend", 4 + TRAVEL_PX + 10);
    expect(back).toHaveBeenCalledTimes(1);
    stop();
  });

  it("counts a touch once when its node stays on the page", () => {
    const back = vi.fn();
    const stop = trackBackSwipe(document, back);
    const line = document.body.appendChild(document.createElement("div"));
    touch(line, "touchstart", 4);
    touch(line, "touchend", 4 + TRAVEL_PX + 10);
    expect(back).toHaveBeenCalledTimes(1);
    // A cancelled swipe, its node gone meanwhile, is no back.
    touch(line, "touchstart", 4);
    line.remove();
    touch(line, "touchcancel", 4 + TRAVEL_PX + 10);
    expect(back).toHaveBeenCalledTimes(1);
    stop();
  });
});
