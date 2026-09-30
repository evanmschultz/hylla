// @vitest-environment jsdom

import { EDGE_PX, TRAVEL_PX, trackBackSwipe } from "@/mobile/backSwipe";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BELOW_EVERY_SCREEN, goBack, nextBackOrder, pushBack } from "./back";

const removers: (() => void)[] = [];
afterEach(() => {
  for (const remove of removers.splice(0)) remove();
});

function step(order: number, run: () => void): void {
  removers.push(pushBack(order, run));
}

describe("the back stack", () => {
  it("runs only the screen on top, and says when there was none", () => {
    expect(goBack()).toBe(false);
    const card = vi.fn();
    const viewer = vi.fn();
    step(nextBackOrder(), card);
    step(nextBackOrder(), viewer);
    expect(goBack()).toBe(true);
    expect(viewer).toHaveBeenCalledTimes(1);
    expect(card).not.toHaveBeenCalled();
  });

  it("orders screens by when they were first drawn, not when they registered", () => {
    // React runs a child's effect before its parent's, so a card and the
    // viewer inside it can register in the reverse of their order on screen.
    const cardOrder = nextBackOrder();
    const viewerOrder = nextBackOrder();
    const card = vi.fn();
    const viewer = vi.fn();
    step(viewerOrder, viewer);
    step(cardOrder, card);
    goBack();
    expect(viewer).toHaveBeenCalledTimes(1);
    expect(card).not.toHaveBeenCalled();
  });

  it("forgets a screen once it is gone", () => {
    const card = vi.fn();
    const viewer = vi.fn();
    step(nextBackOrder(), card);
    const removeViewer = pushBack(nextBackOrder(), viewer);
    removeViewer();
    goBack();
    expect(card).toHaveBeenCalledTimes(1);
    expect(viewer).not.toHaveBeenCalled();
  });

  it("keeps the tab trail under every screen, even one that registered first", () => {
    const card = vi.fn();
    const tabs = vi.fn();
    step(nextBackOrder(), card);
    step(BELOW_EVERY_SCREEN, tabs);
    goBack();
    expect(card).toHaveBeenCalledTimes(1);
    expect(tabs).not.toHaveBeenCalled();
  });
});

type Touch = { clientX: number; clientY: number };

/** Fires one touch event of `type` on `target`. */
function touch(
  target: EventTarget,
  type: string,
  touches: Touch[],
  changed: Touch[] = touches,
): void {
  const e = new Event(type, { bubbles: true });
  Object.assign(e, { touches, changedTouches: changed });
  target.dispatchEvent(e);
}

const at = (x: number, y: number): Touch => ({ clientX: x, clientY: y });

/** One finger from `from` to `to`. */
function swipe(target: EventTarget, from: Touch, to: Touch): void {
  touch(target, "touchstart", [from]);
  touch(target, "touchmove", [to]);
  touch(target, "touchend", [], [to]);
}

function listen(): () => void {
  const back = vi.fn();
  removers.push(trackBackSwipe(document, back));
  return back;
}

describe("a swipe in from the left edge", () => {
  it("goes back, like a browser", () => {
    const back = listen();
    swipe(document.body, at(4, 300), at(4 + TRAVEL_PX + 10, 310));
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("is heard before any screen can stop it", () => {
    // A terminal or a scroller that stops touch events must not eat back.
    const back = listen();
    const stopper = document.createElement("div");
    stopper.addEventListener("touchstart", (e) => e.stopPropagation());
    stopper.addEventListener("touchend", (e) => e.stopPropagation());
    document.body.append(stopper);
    swipe(stopper, at(4, 300), at(200, 300));
    stopper.remove();
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("ignores a swipe that starts away from the edge", () => {
    const back = listen();
    swipe(document.body, at(EDGE_PX + 30, 300), at(300, 300));
    expect(back).not.toHaveBeenCalled();
  });

  it("ignores a short swipe, a mostly vertical one, and a leftward one", () => {
    const back = listen();
    swipe(document.body, at(4, 300), at(4 + TRAVEL_PX - 10, 300));
    swipe(document.body, at(4, 100), at(4 + TRAVEL_PX + 10, 400));
    swipe(document.body, at(EDGE_PX, 300), at(0, 300));
    expect(back).not.toHaveBeenCalled();
  });

  it("ignores two fingers from the start", () => {
    const back = listen();
    touch(document.body, "touchstart", [at(4, 300), at(4, 400)]);
    touch(document.body, "touchend", [at(200, 400)], [at(200, 300)]);
    touch(document.body, "touchend", [], [at(200, 400)]);
    expect(back).not.toHaveBeenCalled();
  });

  it("ignores a swipe a second finger joins part way, which is a pinch", () => {
    const back = listen();
    touch(document.body, "touchstart", [at(4, 300)]);
    touch(document.body, "touchmove", [at(40, 300)]);
    // The second finger lands mid-swipe, then lifts before the first.
    touch(
      document.body,
      "touchstart",
      [at(40, 300), at(150, 500)],
      [at(150, 500)],
    );
    touch(document.body, "touchend", [at(120, 300)], [at(150, 500)]);
    touch(document.body, "touchend", [], [at(200, 300)]);
    expect(back).not.toHaveBeenCalled();
  });

  it("ignores a swipe the system cancels", () => {
    const back = listen();
    touch(document.body, "touchstart", [at(4, 300)]);
    touch(document.body, "touchcancel", [], [at(100, 300)]);
    touch(document.body, "touchend", [], [at(200, 300)]);
    expect(back).not.toHaveBeenCalled();
  });

  it("stops listening when told to", () => {
    const back = vi.fn();
    trackBackSwipe(document, back)();
    swipe(document.body, at(4, 300), at(200, 300));
    expect(back).not.toHaveBeenCalled();
  });
});
