// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  clampSize,
  type Grows,
  RESIZE_BIG_STEP_PX,
  RESIZE_STEP_PX,
  ResizeHandle,
  sizeForKey,
} from "./resize-handle";

// vitest here does not clean up after itself.
afterEach(cleanup);

function Sized({
  grows,
  start = 200,
  onResize,
}: {
  grows: Grows;
  start?: number;
  onResize?: (px: number) => void;
}) {
  const [px, setPx] = useState(start);
  return (
    <ResizeHandle
      label="Resize box"
      value={px}
      min={100}
      max={400}
      grows={grows}
      onResize={(next) => {
        setPx(next);
        onResize?.(next);
      }}
    />
  );
}

describe("sizeForKey", () => {
  it("grows with the arrow that moves the edge outward, and clamps", () => {
    expect(sizeForKey("ArrowUp", false, 200, 100, 400, "up")).toBe(
      200 + RESIZE_STEP_PX,
    );
    expect(sizeForKey("ArrowDown", false, 200, 100, 400, "up")).toBe(
      200 - RESIZE_STEP_PX,
    );
    expect(sizeForKey("ArrowLeft", true, 200, 100, 400, "left")).toBe(
      200 + RESIZE_BIG_STEP_PX,
    );
    expect(sizeForKey("ArrowRight", false, 110, 100, 400, "left")).toBe(100);
    expect(sizeForKey("Home", false, 200, 100, 400, "down")).toBe(100);
    expect(sizeForKey("End", false, 200, 100, 400, "down")).toBe(400);
    expect(sizeForKey("a", false, 200, 100, 400, "down")).toBeNull();
    // An arrow across the resize axis does nothing.
    expect(sizeForKey("ArrowLeft", false, 200, 100, 400, "up")).toBeNull();
  });

  it("a max below the min is the min, never an inverted range", () => {
    expect(clampSize(500, 100, 50)).toBe(100);
    expect(clampSize(20, 100, 50)).toBe(100);
  });
});

describe("ResizeHandle", () => {
  it("is a named, focusable separator that says its size", () => {
    render(<Sized grows="up" />);
    const handle = screen.getByRole("separator", { name: "Resize box" });
    expect(handle.tabIndex).toBe(0);
    expect(handle.getAttribute("aria-orientation")).toBe("horizontal");
    expect(handle.getAttribute("aria-valuenow")).toBe("200");
    expect(handle.getAttribute("aria-valuemin")).toBe("100");
    expect(handle.getAttribute("aria-valuemax")).toBe("400");
    expect(handle.getAttribute("aria-valuetext")).toBe("200 pixels tall");
  });

  it("moves by keyboard alone", () => {
    const onResize = vi.fn();
    render(<Sized grows="up" onResize={onResize} />);
    const handle = screen.getByRole("separator", { name: "Resize box" });
    handle.focus();
    fireEvent.keyDown(handle, { key: "ArrowUp" });
    fireEvent.keyDown(handle, { key: "ArrowUp", shiftKey: true });
    expect(handle.getAttribute("aria-valuenow")).toBe(
      String(200 + RESIZE_STEP_PX + RESIZE_BIG_STEP_PX),
    );
    fireEvent.keyDown(handle, { key: "End" });
    expect(handle.getAttribute("aria-valuenow")).toBe("400");
    expect(onResize).toHaveBeenLastCalledWith(400);
  });

  it("a width handle on a right-hand panel grows as the pointer drags left", () => {
    render(<Sized grows="left" />);
    const handle = screen.getByRole("separator", { name: "Resize box" });
    expect(handle.getAttribute("aria-orientation")).toBe("vertical");
    fireEvent.pointerDown(handle, { button: 0, clientX: 500, pointerId: 1 });
    fireEvent.pointerMove(handle, { clientX: 440, pointerId: 1 });
    expect(handle.getAttribute("aria-valuenow")).toBe("260");
    // Past the limit it holds at the limit.
    fireEvent.pointerMove(handle, { clientX: 0, pointerId: 1 });
    expect(handle.getAttribute("aria-valuenow")).toBe("400");
    fireEvent.pointerUp(handle, { pointerId: 1 });
    // After release, a move is not a drag.
    fireEvent.pointerMove(handle, { clientX: 500, pointerId: 1 });
    expect(handle.getAttribute("aria-valuenow")).toBe("400");
  });

  it("a box with its handle on top grows as the pointer drags up", () => {
    render(<Sized grows="up" />);
    const handle = screen.getByRole("separator", { name: "Resize box" });
    fireEvent.pointerDown(handle, { button: 0, clientY: 300, pointerId: 1 });
    fireEvent.pointerMove(handle, { clientY: 250, pointerId: 1 });
    expect(handle.getAttribute("aria-valuenow")).toBe("250");
    fireEvent.pointerUp(handle, { pointerId: 1 });
  });
});
