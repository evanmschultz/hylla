// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MainViewActions, NARROW_VIEW_REM } from "./ViewActions";

/** One stand-in observer per view, so the test can say the view was resized. */
let resized: (() => void)[] = [];

beforeEach(() => {
  resized = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(fn: () => void) {
        resized.push(fn);
      }
      observe() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function viewOf(width: () => number) {
  const onMinimize = vi.fn();
  const onDock = vi.fn();
  const out = render(
    <section data-feature-surface="kanban">
      <MainViewActions
        name="Board"
        canMoveLeft={false}
        canMoveRight
        swapWith={[]}
        onMinimize={onMinimize}
        onMove={vi.fn()}
        onSwap={vi.fn()}
        onDock={onDock}
      />
    </section>,
  );
  const view = out.container.querySelector("section") as HTMLElement;
  Object.defineProperty(view, "clientWidth", { get: width });
  return { onMinimize, onDock };
}

const rem = 16;

describe("a view's own actions", () => {
  it("fold Minimize and To sidebar into the one menu when the view is narrow, and bring them back when it widens", () => {
    let width = NARROW_VIEW_REM * rem + 1;
    viewOf(() => width);
    act(() => {
      for (const fn of resized) fn();
    });
    expect(screen.getByRole("button", { name: "Minimize board" })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Move board to sidebar" }),
    ).toBeTruthy();

    width = NARROW_VIEW_REM * rem - 1;
    act(() => {
      for (const fn of resized) fn();
    });
    expect(screen.queryByRole("button", { name: "Minimize board" })).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Move board to sidebar" }),
    ).toBeNull();
    // The one menu is all that stays on the row.
    expect(screen.getByRole("button", { name: "More for board" })).toBeTruthy();

    width = NARROW_VIEW_REM * rem + 1;
    act(() => {
      for (const fn of resized) fn();
    });
    expect(screen.getByRole("button", { name: "Minimize board" })).toBeTruthy();
  });
});
