// @vitest-environment jsdom

import { ViewRowCrowded } from "@/lib/viewRow";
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

function viewOf(width: () => number, crowded = true) {
  const onMinimize = vi.fn();
  const onDock = vi.fn();
  const out = render(
    <section data-feature-surface="kanban">
      <ViewRowCrowded.Provider value={crowded}>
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
      </ViewRowCrowded.Provider>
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

// The board's search opens in its header row beside these actions (DL-578
// item 1). In a narrow view Minimize and To sidebar stood on a line of their
// own under it, apart from the one menu; folded in, the row keeps its menu.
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

  it("keeps them on the row in a narrow view whose row is not crowded", () => {
    viewOf(() => NARROW_VIEW_REM * REM - 1, false);
    resize();
    expect(screen.getByRole("button", { name: "Minimize board" })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Move board to sidebar" }),
    ).toBeTruthy();
  });
});
