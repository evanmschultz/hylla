// @vitest-environment jsdom
import { Note01Icon } from "@hugeicons/core-free-icons";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PHONE_BARS, type PhoneBarItem } from "./bar";
import { PHONE_TAB_BAR, PhoneTabBar } from "./PhoneTabBar";
import { barStateOf, type DrawerShowing } from "./route";

afterEach(cleanup);

const WORKSPACE = PHONE_BARS.workspace;
const byId = (id: string) => {
  const item = WORKSPACE.find((i) => i.id === id);
  if (!item) throw new Error(`no ${id} in the workspace bar`);
  return item;
};

function drawBar(
  items: readonly PhoneBarItem[],
  active: { id: number; kind: string } | undefined,
  drawer: DrawerShowing,
  onTap = vi.fn(),
) {
  render(
    <PhoneTabBar
      items={items.map((item) => ({
        item,
        state: barStateOf(item, active, drawer),
      }))}
      onTap={onTap}
    />,
  );
  return onTap;
}

const names = () =>
  [
    ...screen
      .getByRole("navigation", { name: "Main" })
      .querySelectorAll("button"),
  ].map((b) => b.textContent);

describe("the phone's tab bar", () => {
  // The developer's order: the sidebar at the left end, where its drawer
  // slides in from, and the board at the right end.
  it("puts Sidebar at the left end and Board at the right", () => {
    drawBar(WORKSPACE, undefined, null);
    expect(names()).toEqual(["Sidebar", "Terminals", "Graph", "Board"]);
  });

  it("has no update description or dot when news is not supplied", () => {
    drawBar(WORKSPACE, undefined, null);
    for (const item of WORKSPACE) {
      const button = screen.getByRole("button", {
        name: item.label,
        description: "",
      });
      expect(button.getAttribute("aria-describedby")).toBeNull();
      expect(button.querySelector("[data-new-dot]")).toBeNull();
    }
    expect(document.querySelector(PHONE_TAB_BAR)).toBe(
      screen.getByRole("navigation", { name: "Main" }),
    );
  });

  it.each([
    { current: false, expanded: undefined, lit: false },
    { current: false, expanded: false, lit: false },
    { current: false, expanded: true, lit: true },
    { current: true, expanded: undefined, lit: true },
    { current: true, expanded: false, lit: true },
    { current: true, expanded: true, lit: true },
  ])("shows current=$current expanded=$expanded with lit=$lit", (state) => {
    render(
      <PhoneTabBar
        items={[{ item: byId("terminals"), state }]}
        onTap={vi.fn()}
      />,
    );
    const button = screen.getByRole("button", { name: "Terminals" });
    expect(button.classList.contains("text-primary")).toBe(state.lit);
    expect(button.classList.contains("text-muted-foreground")).toBe(!state.lit);
    expect(button.querySelector("svg")?.getAttribute("stroke-width")).toBe(
      state.lit ? "2" : "1.75",
    );
  });

  it("draws the list it is given, not a fixed four", () => {
    const notes: PhoneBarItem = {
      id: "notes",
      label: "Notes",
      icon: Note01Icon,
      action: { kind: "feature", feature: "kanban" },
      marks: null,
    };
    const onTap = drawBar([notes, byId("board")], undefined, null);
    expect(names()).toEqual(["Notes", "Board"]);
    fireEvent.click(screen.getByRole("button", { name: "Notes" }));
    expect(onTap).toHaveBeenCalledWith(notes);
  });

  it("marks the open screen, and says which part of the drawer is open", () => {
    drawBar(WORKSPACE, { id: 1, kind: "kanban" }, "terminals");
    const attr = (name: string, a: string) =>
      screen.getByRole("button", { name }).getAttribute(a);
    expect(attr("Board", "aria-current")).toBe("page");
    expect(attr("Graph", "aria-current")).toBeNull();
    expect(attr("Terminals", "aria-expanded")).toBe("true");
    expect(attr("Sidebar", "aria-expanded")).toBe("false");
    // A panel is not a page: the sidebar never claims to be where you are.
    expect(attr("Sidebar", "aria-current")).toBeNull();
    // A screen is not a panel: nothing says Board is open or shut.
    expect(attr("Board", "aria-expanded")).toBeNull();
  });

  it.each([
    false,
    true,
  ])("keeps Board's exact name and navigation with news=%s", (news) => {
    const item = byId("board");
    const onTap = vi.fn();
    render(
      <PhoneTabBar
        items={[
          {
            item,
            state: barStateOf(item, { id: 1, kind: "kanban" }, null),
            news,
          },
        ]}
        onTap={onTap}
      />,
    );
    const board = screen.getByRole("button", {
      name: "Board",
      description: news ? "New updates" : "",
    });
    expect(board.getAttribute("aria-current")).toBe("page");
    expect(board.getAttribute("aria-expanded")).toBeNull();
    expect(board.tabIndex).toBe(0);
    board.focus();
    expect(document.activeElement).toBe(board);
    expect(board.className).toContain("focus-visible:ring-2");
    expect(board.querySelector("[data-new-dot]") !== null).toBe(news);
    fireEvent.click(board);
    expect(onTap).toHaveBeenCalledExactlyOnceWith(item);
  });

  it.each([
    false,
    true,
  ])("keeps Terminals' exact name and drawer controls with news=%s", (news) => {
    const item = byId("terminals");
    const onTap = vi.fn();
    render(
      <PhoneTabBar
        items={[
          {
            item,
            state: barStateOf(item, { id: 1, kind: "terminal" }, "terminals"),
            news,
          },
        ]}
        onTap={onTap}
      />,
    );
    const terminals = screen.getByRole("button", {
      name: "Terminals",
      description: news ? "New updates" : "",
    });
    expect(terminals.getAttribute("aria-current")).toBe("page");
    expect(terminals.getAttribute("aria-expanded")).toBe("true");
    expect(terminals.tabIndex).toBe(0);
    terminals.focus();
    expect(document.activeElement).toBe(terminals);
    expect(terminals.className).toContain("focus-visible:ring-2");
    expect(terminals.querySelector("[data-new-dot]") !== null).toBe(news);
    fireEvent.click(terminals);
    expect(onTap).toHaveBeenCalledExactlyOnceWith(item);
  });

  // What is drawn along the bottom edge stands above the bar by this
  // (`phoneInputs.css`), so nothing covers the way around.
  it("says how tall it is to the page, and that it takes nothing once gone", () => {
    let report: (() => void) | null = null;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          report = cb;
        }
        observe() {}
        disconnect() {}
      },
    );
    const height = vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockReturnValue(53);
    const root = document.documentElement;
    try {
      const onTap = vi.fn();
      const { unmount } = render(
        <PhoneTabBar
          items={WORKSPACE.map((item) => ({
            item,
            state: barStateOf(item, undefined, null),
          }))}
          onTap={onTap}
        />,
      );
      expect(root.style.getPropertyValue("--phone-tab-bar-height")).toBe(
        "53px",
      );
      // Hidden with the keyboard up: no height of its own.
      height.mockReturnValue(0);
      (report as (() => void) | null)?.();
      expect(root.style.getPropertyValue("--phone-tab-bar-height")).toBe("0px");
      unmount();
      expect(root.style.getPropertyValue("--phone-tab-bar-height")).toBe("");
    } finally {
      height.mockRestore();
      vi.unstubAllGlobals();
    }
  });
});

describe("how a bar item reads", () => {
  it("is where you are when the open tab is its kind", () => {
    const terminals = byId("terminals");
    expect(barStateOf(terminals, { id: 1, kind: "terminal" }, null)).toEqual({
      current: true,
      expanded: false,
    });
    expect(
      barStateOf(byId("graph"), { id: 1, kind: "terminal" }, null),
    ).toEqual({ current: false, expanded: undefined });
    expect(barStateOf(byId("sidebar"), undefined, "panels")).toEqual({
      current: false,
      expanded: true,
    });
  });
});
