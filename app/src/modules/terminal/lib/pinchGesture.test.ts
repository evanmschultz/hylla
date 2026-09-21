// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { clampZoom, MAGNIFY_MIN, REFIT_MIN, trackPinch } from "./pinchGesture";

let stop: (() => void) | null = null;
let el: HTMLElement | null = null;

afterEach(() => {
  stop?.();
  stop = null;
  el?.remove();
  el = null;
});

function surface(): HTMLElement {
  const node = document.createElement("div");
  document.body.append(node);
  el = node;
  return node;
}

const two = (gap: number) => [
  { clientX: 0, clientY: 0 },
  { clientX: gap, clientY: 0 },
];

describe("trackPinch", () => {
  it("reports scale from the gap it started at, then releases", () => {
    const node = surface();
    const scales: number[] = [];
    const onRelease = vi.fn();
    stop = trackPinch(node, { onScale: (s) => scales.push(s), onRelease });

    fireEvent.touchStart(node, { touches: two(100) });
    fireEvent.touchMove(node, { touches: two(200) });
    fireEvent.touchMove(node, { touches: two(150) });
    expect(scales).toEqual([2, 1.5]);
    expect(onRelease).not.toHaveBeenCalled();

    fireEvent.touchEnd(node, { touches: [{ clientX: 0, clientY: 0 }] });
    expect(onRelease).toHaveBeenCalledTimes(1);
  });

  it("never accumulates: a second pinch starts at 1 again", () => {
    const node = surface();
    const scales: number[] = [];
    stop = trackPinch(node, {
      onScale: (s) => scales.push(s),
      onRelease: () => {},
    });

    fireEvent.touchStart(node, { touches: two(100) });
    fireEvent.touchMove(node, { touches: two(300) });
    fireEvent.touchEnd(node, { touches: [] });
    fireEvent.touchStart(node, { touches: two(100) });
    fireEvent.touchMove(node, { touches: two(200) });

    expect(scales).toEqual([3, 2]);
  });

  it("releases on cancel", () => {
    const node = surface();
    const onRelease = vi.fn();
    stop = trackPinch(node, { onScale: () => {}, onRelease });
    fireEvent.touchStart(node, { touches: two(100) });
    fireEvent.touchCancel(node, { touches: [] });
    expect(onRelease).toHaveBeenCalledTimes(1);
  });

  it("leaves an ignored target's pinch alone", () => {
    const node = surface();
    const inner = document.createElement("div");
    inner.dataset.mirrorScroll = "";
    node.append(inner);
    const onScale = vi.fn();
    stop = trackPinch(node, {
      onScale,
      onRelease: () => {},
      ignore: (t) =>
        t instanceof Element && t.closest("[data-mirror-scroll]") !== null,
    });

    fireEvent.touchStart(inner, { touches: two(100) });
    fireEvent.touchMove(inner, { touches: two(200) });
    expect(onScale).not.toHaveBeenCalled();
  });

  it("unbinds", () => {
    const node = surface();
    const onScale = vi.fn();
    const off = trackPinch(node, { onScale, onRelease: () => {} });
    off();
    fireEvent.touchStart(node, { touches: two(100) });
    fireEvent.touchMove(node, { touches: two(200) });
    expect(onScale).not.toHaveBeenCalled();
  });
});

describe("clampZoom", () => {
  it("magnifying zooms in only and refuses a non-finite scale", () => {
    expect(clampZoom(0.2, MAGNIFY_MIN)).toBe(1);
    expect(clampZoom(2.5, MAGNIFY_MIN)).toBe(2.5);
    expect(clampZoom(Number.NaN, MAGNIFY_MIN)).toBe(1);
  });

  it("refitting pinches out as well as in", () => {
    expect(clampZoom(0.5, REFIT_MIN)).toBe(0.5);
    expect(clampZoom(0.01, REFIT_MIN)).toBe(REFIT_MIN);
    expect(clampZoom(Number.NaN, REFIT_MIN)).toBe(REFIT_MIN);
  });

  it("caps both call sites at one ceiling", () => {
    expect(clampZoom(99, MAGNIFY_MIN)).toBe(4);
    expect(clampZoom(99, REFIT_MIN)).toBe(4);
  });
});
