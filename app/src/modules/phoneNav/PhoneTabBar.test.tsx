// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneTabBar } from "./PhoneTabBar";
import { phoneAreaOf, terminalToShow } from "./route";

afterEach(cleanup);

const handlers = () => ({
  onBoard: vi.fn(),
  onTerminals: vi.fn(),
  onGraph: vi.fn(),
  onSidebar: vi.fn(),
});

describe("the phone's tab bar", () => {
  it("names every main area in words, in one navigation landmark", () => {
    render(<PhoneTabBar current={null} sidebarOpen={false} {...handlers()} />);
    const nav = screen.getByRole("navigation", { name: "Main" });
    expect(
      [...nav.querySelectorAll("button")].map((b) => b.textContent),
    ).toEqual(["Board", "Terminals", "Graph", "Sidebar"]);
  });

  it("each area is one tap", () => {
    const h = handlers();
    render(<PhoneTabBar current={null} sidebarOpen={false} {...h} />);
    fireEvent.click(screen.getByRole("button", { name: "Board" }));
    fireEvent.click(screen.getByRole("button", { name: "Terminals" }));
    fireEvent.click(screen.getByRole("button", { name: "Graph" }));
    fireEvent.click(screen.getByRole("button", { name: "Sidebar" }));
    expect(h.onBoard).toHaveBeenCalledTimes(1);
    expect(h.onTerminals).toHaveBeenCalledTimes(1);
    expect(h.onGraph).toHaveBeenCalledTimes(1);
    expect(h.onSidebar).toHaveBeenCalledTimes(1);
  });

  it("marks where you are, and says whether the sidebar is open", () => {
    const { rerender } = render(
      <PhoneTabBar current="board" sidebarOpen={false} {...handlers()} />,
    );
    const board = screen.getByRole("button", { name: "Board" });
    expect(board.getAttribute("aria-current")).toBe("page");
    expect(
      screen
        .getByRole("button", { name: "Graph" })
        .getAttribute("aria-current"),
    ).toBeNull();
    const sidebar = screen.getByRole("button", { name: "Sidebar" });
    expect(sidebar.getAttribute("aria-expanded")).toBe("false");
    // A panel is not a page: the sidebar never claims to be where you are.
    expect(sidebar.getAttribute("aria-current")).toBeNull();

    rerender(<PhoneTabBar current="terminals" sidebarOpen {...handlers()} />);
    expect(
      screen
        .getByRole("button", { name: "Sidebar" })
        .getAttribute("aria-expanded"),
    ).toBe("true");
    const terminals = screen.getByRole("button", { name: "Terminals" });
    expect(terminals.getAttribute("aria-current")).toBe("page");
    // What a second tap does is said, not left to be found by accident.
    expect(
      document.getElementById(terminals.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe("Lists every terminal.");
  });
});

describe("where a tab bar tap goes", () => {
  const tabs = [
    { id: 1, kind: "terminal" },
    { id: 2, kind: "kanban" },
    { id: 3, kind: "terminal" },
    { id: 4, kind: "graph" },
    { id: 5, kind: "editor" },
  ];

  it("names the area of the open tab", () => {
    expect(tabs.map((t) => phoneAreaOf(t))).toEqual([
      "terminals",
      "board",
      "terminals",
      "graph",
      null,
    ]);
    expect(phoneAreaOf(undefined)).toBeNull();
  });

  it("Terminals goes back to the terminal used last", () => {
    expect(terminalToShow(tabs, 2, 3)).toEqual({ kind: "tab", id: 3 });
  });

  it("with no terminal used yet, the first one", () => {
    expect(terminalToShow(tabs, 2, null)).toEqual({ kind: "tab", id: 1 });
    // A closed terminal is not one to go back to.
    expect(terminalToShow(tabs, 2, 99)).toEqual({ kind: "tab", id: 1 });
  });

  it("on a terminal, or with none open, lists them all", () => {
    expect(terminalToShow(tabs, 3, 3)).toEqual({ kind: "list" });
    expect(terminalToShow([{ id: 2, kind: "kanban" }], 2, null)).toEqual({
      kind: "list",
    });
  });
});
