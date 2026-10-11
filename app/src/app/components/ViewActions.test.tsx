// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MainViewActions, NARROW_VIEW_REM } from "./ViewActions";

/** Every observer made, so the test can say the view was resized. */
let resized: (() => void)[] = [];

beforeEach(() => {
  resized = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(fn: (entries: unknown[]) => void) {
        // Told with no entries: the view's own hook reads the width itself.
        resized.push(() => fn([]));
      }
      observe() {}
      unobserve() {}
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

const REM = 16;
const resize = () =>
  act(() => {
    for (const fn of resized) fn();
  });

// In a narrow view Minimize and To sidebar stood on lines of their own under
// the header row, apart from the one menu; folded in, the row keeps its menu,
// whether or not the board's search shares that row (DL-578 item 1).
describe("a narrow view's own actions", () => {
  it("fold Minimize and To sidebar into the one menu, and bring them back when it widens", () => {
    let width = NARROW_VIEW_REM * REM + 1;
    const { onMinimize, onDock } = viewOf(() => width);
    resize();
    expect(screen.getByRole("button", { name: "Minimize board" })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Move board to sidebar" }),
    ).toBeTruthy();

    width = NARROW_VIEW_REM * REM - 1;
    resize();
    expect(screen.queryByRole("button", { name: "Minimize board" })).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Move board to sidebar" }),
    ).toBeNull();
    // The one menu stays on the row, and holds them first.
    const more = screen.getByRole("button", { name: "More for board" });
    act(() => {
      fireEvent.keyDown(more, { key: "Enter" });
    });
    const menu = screen.getByRole("menu");
    const items = within(menu)
      .getAllByRole("menuitem")
      .map((i) => i.textContent?.trim());
    expect(items.slice(0, 2)).toEqual(["Minimize", "To sidebar"]);
    act(() => {
      fireEvent.click(within(menu).getByRole("menuitem", { name: "Minimize" }));
    });
    expect(onMinimize).toHaveBeenCalledTimes(1);
    expect(onDock).not.toHaveBeenCalled();

    width = NARROW_VIEW_REM * REM + 1;
    resize();
    expect(screen.getByRole("button", { name: "Minimize board" })).toBeTruthy();
  });

  // A board in an 800 px window drew its title row, then Minimize and the
  // menu, then To sidebar alone: three rows of header with no search open.
  it("folds them in a narrow view whose search is closed too", () => {
    viewOf(() => NARROW_VIEW_REM * REM - 1);
    resize();
    expect(screen.queryByRole("button", { name: "Minimize board" })).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Move board to sidebar" }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "More for board" })).toBeTruthy();
  });
});
