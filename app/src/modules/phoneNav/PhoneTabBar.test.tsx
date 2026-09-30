// @vitest-environment jsdom
import { Note01Icon } from "@hugeicons/core-free-icons";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PHONE_BARS, type PhoneBarItem } from "./bar";
import { PhoneTabBar } from "./PhoneTabBar";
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
