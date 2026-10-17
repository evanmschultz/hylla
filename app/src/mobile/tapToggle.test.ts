// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { DOUBLE_TAP_MS, TAP_HOLD_MS, TAP_MOVE_PX, trackTap } from "./tapToggle";

/** A pointer event as the page sees it, at a time of the test's choosing. */
function send(
  on: Element,
  type: string,
  at: { x: number; y: number; id?: number; t?: number },
): void {
  const e = new Event(type, { bubbles: true });
  Object.assign(e, { pointerId: at.id ?? 1, clientX: at.x, clientY: at.y });
  if (at.t !== undefined)
    Object.defineProperty(e, "timeStamp", { value: at.t });
  on.dispatchEvent(e);
}

function setup() {
  vi.useFakeTimers();
  const root = document.createElement("div");
  const file = document.createElement("p");
  const button = document.createElement("button");
  root.append(file, button);
  document.body.append(root);
  const onTap = vi.fn();
  const stop = trackTap(root, onTap);
  return { root, file, button, onTap, stop };
}

afterEach(() => {
  vi.useRealTimers();
  document.body.replaceChildren();
});

describe("the tap that shows and hides a file's controls (DL-677 item 1)", () => {
  it("answers one plain tap, once the time for a second has passed", () => {
    const { file, onTap } = setup();
    send(file, "pointerdown", { x: 10, y: 10, t: 0 });
    send(file, "pointerup", { x: 12, y: 11, t: 80 });
    expect(onTap).not.toHaveBeenCalled();
    vi.advanceTimersByTime(DOUBLE_TAP_MS);
    expect(onTap).toHaveBeenCalledTimes(1);
  });

  it("leaves a double tap to the zoom", () => {
    const { file, onTap } = setup();
    for (const t of [0, 150]) {
      send(file, "pointerdown", { x: 10, y: 10, t });
      send(file, "pointerup", { x: 10, y: 10, t: t + 50 });
    }
    vi.advanceTimersByTime(DOUBLE_TAP_MS * 2);
    expect(onTap).not.toHaveBeenCalled();
  });

  it("is not a swipe, a hold, a pinch, or a press on a control", () => {
    const { file, button, onTap } = setup();
    // Moved past the bound: a pan or a swipe.
    send(file, "pointerdown", { x: 10, y: 10, t: 0 });
    send(file, "pointermove", { x: 10 + TAP_MOVE_PX + 1, y: 10 });
    send(file, "pointerup", { x: 10, y: 10, t: 50 });
    // Held past the bound: a hold, which selects.
    send(file, "pointerdown", { x: 10, y: 10, t: 1000 });
    send(file, "pointerup", { x: 10, y: 10, t: 1000 + TAP_HOLD_MS + 1 });
    // Two fingers: a pinch.
    send(file, "pointerdown", { x: 10, y: 10, id: 1, t: 2000 });
    send(file, "pointerdown", { x: 90, y: 90, id: 2, t: 2001 });
    send(file, "pointerup", { x: 10, y: 10, id: 1, t: 2050 });
    send(file, "pointerup", { x: 90, y: 90, id: 2, t: 2051 });
    // A control's own press.
    send(button, "pointerdown", { x: 10, y: 10, t: 3000 });
    send(button, "pointerup", { x: 10, y: 10, t: 3050 });
    vi.advanceTimersByTime(DOUBLE_TAP_MS * 2);
    expect(onTap).not.toHaveBeenCalled();
    // And a plain tap still counts after all of them.
    send(file, "pointerdown", { x: 10, y: 10, t: 4000 });
    send(file, "pointerup", { x: 10, y: 10, t: 4050 });
    vi.advanceTimersByTime(DOUBLE_TAP_MS);
    expect(onTap).toHaveBeenCalledTimes(1);
  });

  it("stops listening, and answers no tap left waiting, once removed", () => {
    const { file, onTap, stop } = setup();
    send(file, "pointerdown", { x: 10, y: 10, t: 0 });
    send(file, "pointerup", { x: 10, y: 10, t: 50 });
    stop();
    vi.advanceTimersByTime(DOUBLE_TAP_MS);
    send(file, "pointerdown", { x: 10, y: 10, t: 1000 });
    send(file, "pointerup", { x: 10, y: 10, t: 1050 });
    vi.advanceTimersByTime(DOUBLE_TAP_MS);
    expect(onTap).not.toHaveBeenCalled();
  });
});
