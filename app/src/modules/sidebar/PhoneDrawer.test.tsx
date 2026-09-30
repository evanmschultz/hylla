// @vitest-environment jsdom
import {
  FolderTreeIcon,
  HierarchyCircle01Icon,
  KanbanIcon,
  Note01Icon,
} from "@hugeicons/core-free-icons";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneDrawer } from "./PhoneDrawer";
import type { HyllaSidebarPanel, SidebarPanelContext } from "./panels";

afterEach(cleanup);

const panel = (
  id: string,
  label: string,
  icon: HyllaSidebarPanel["icon"],
  group: HyllaSidebarPanel["group"],
): HyllaSidebarPanel => ({
  id,
  label,
  icon,
  group,
  render: () => <p>{`${label} panel`}</p>,
});

const files = panel("explorer", "Files", FolderTreeIcon, "primary");
// A panel a user declared into the secondary sidebar.
const notes = panel("notes", "Notes", Note01Icon, "secondary");
const board = panel("board", "Board", KanbanIcon, "secondary");
const graph = panel("graph", "Graph", HierarchyCircle01Icon, "secondary");
// The panels render nothing from it here.
const ctx = {} as SidebarPanelContext;

describe("the phone's drawer", () => {
  // Each dock keeps its own view, so the docks alone left the drawer on the
  // primary's Files whatever was picked from the secondary group.
  it("shows the panel picked from the other sidebar's group", () => {
    const onSelectView = vi.fn();
    render(
      <PhoneDrawer
        primary={{ panels: [files], activeView: "explorer" }}
        secondary={{ panels: [notes], activeView: "notes" }}
        ctx={ctx}
        onSelectView={onSelectView}
      />,
    );
    expect(screen.getByText("Files panel")).toBeTruthy();
    expect(screen.queryByText("Notes panel")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Notes" }));

    expect(onSelectView).toHaveBeenCalledWith("notes");
    expect(screen.getByText("Notes panel")).toBeTruthy();
    expect(screen.queryByText("Files panel")).toBeNull();
    expect(
      screen
        .getByRole("button", { name: "Notes" })
        .getAttribute("aria-pressed"),
    ).toBe("true");
    expect(
      screen
        .getByRole("button", { name: "Files" })
        .getAttribute("aria-pressed"),
    ).toBe("false");

    fireEvent.click(screen.getByRole("button", { name: "Files" }));
    expect(screen.getByText("Files panel")).toBeTruthy();
  });

  it("lists both groups' panels in one rail, the primary's first", () => {
    render(
      <PhoneDrawer
        primary={{ panels: [files], activeView: null }}
        secondary={{ panels: [notes], activeView: null }}
        ctx={ctx}
        onSelectView={() => {}}
      />,
    );
    const rail = screen.getByRole("toolbar", { name: "Sidebar panels" });
    expect(
      [...rail.querySelectorAll("button")].map((b) =>
        b.getAttribute("aria-label"),
      ),
    ).toEqual(["Files", "Notes"]);
  });

  // The phone's tab bar opens the board and the graph in one tap; a drawer
  // entry for either was a second, slower way to the same screen.
  it("leaves out the board and the graph, and shows a listed panel instead", () => {
    render(
      <PhoneDrawer
        primary={{ panels: [files], activeView: null }}
        secondary={{ panels: [graph, board, notes], activeView: "board" }}
        ctx={ctx}
        onSelectView={() => {}}
      />,
    );
    const rail = screen.getByRole("toolbar", { name: "Sidebar panels" });
    expect(
      [...rail.querySelectorAll("button")].map((b) =>
        b.getAttribute("aria-label"),
      ),
    ).toEqual(["Files", "Notes"]);
    expect(screen.queryByText("Board panel")).toBeNull();
  });
});
