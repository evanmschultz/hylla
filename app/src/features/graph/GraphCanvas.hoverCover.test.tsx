// @vitest-environment jsdom

/**
 * The info box the map's hover box keeps clear of is measured again while
 * the hover box shows: a sheet whose detail loads grows over the canvas.
 */

import { renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useCoverWhile } from "./GraphCanvas";
import type { Rect } from "./mapHover";

/** A ResizeObserver whose size changes the test calls by hand. */
class HandObserver {
  static live: HandObserver[] = [];
  readonly seen = new Set<Element>();
  constructor(readonly call: () => void) {
    HandObserver.live.push(this);
  }
  observe(el: Element) {
    this.seen.add(el);
  }
  unobserve(el: Element) {
    this.seen.delete(el);
  }
  disconnect() {
    this.seen.clear();
  }
}

/** Calls every observer that watches `el`. */
const resized = (el: Element) => {
  for (const o of HandObserver.live) if (o.seen.has(el)) o.call();
};

/** An element in the page whose box on screen is whatever `box` holds now. */
const placed = (box: { now: Rect }) => {
  const el = document.createElement("div");
  document.body.append(el);
  el.getBoundingClientRect = () =>
    ({ ...box.now, x: box.now.left, y: box.now.top }) as DOMRect;
  return el;
};

afterEach(() => {
  HandObserver.live = [];
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

describe("useCoverWhile", () => {
  it("measures the info box again when it grows, only while on", () => {
    vi.stubGlobal("ResizeObserver", HandObserver);
    const host = placed({
      now: { left: 10, top: 20, right: 410, bottom: 820 },
    });
    const sheetBox = { now: { left: 10, top: 600, right: 410, bottom: 820 } };
    const sheet = placed(sheetBox);
    const hostRef = { current: host };
    const sheetRef = { current: { current: sheet } };
    const nextBox = { now: { left: 10, top: 500, right: 410, bottom: 820 } };
    const next = placed(nextBox);
    const told: (Rect | null)[] = [];
    const onCover = (cover: Rect | null) => told.push(cover);
    const view = renderHook(
      ({ on }) => useCoverWhile(on, hostRef, sheetRef, onCover),
      { initialProps: { on: false } },
    );
    const steps: [string, () => void, (Rect | null)[]][] = [
      ["off: a resize is not heard", () => resized(sheet), []],
      [
        "on: nothing told before a resize",
        () => view.rerender({ on: true }),
        [],
      ],
      [
        "on: the sheet grows as its detail loads",
        () => {
          sheetBox.now = { left: 10, top: 300, right: 410, bottom: 820 };
          resized(sheet);
        },
        [{ left: 0, top: 280, right: 400, bottom: 800 }],
      ],
      [
        "on: a new sheet takes the old one's place: the new one is followed",
        () => {
          sheet.remove();
          sheetRef.current.current = next;
          // The old sheet leaves the page, which its observer hears.
          resized(sheet);
        },
        [{ left: 0, top: 480, right: 400, bottom: 800 }],
      ],
      [
        "on: the new sheet grows",
        () => {
          nextBox.now = { left: 10, top: 200, right: 410, bottom: 820 };
          resized(next);
        },
        [{ left: 0, top: 180, right: 400, bottom: 800 }],
      ],
      [
        "on: the sheet leaves the page with no new one: no cover",
        () => {
          next.remove();
          resized(next);
        },
        [null],
      ],
      [
        "off again: a resize is not heard",
        () => {
          view.rerender({ on: false });
          resized(next);
        },
        [],
      ],
    ];
    for (const [name, step, tells] of steps) {
      told.length = 0;
      step();
      expect(told, name).toEqual(tells);
    }
    view.unmount();
  });
});
