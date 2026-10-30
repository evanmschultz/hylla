// @vitest-environment jsdom
import FolderTreeIcon from "@hugeicons/core-free-icons/FolderTreeIcon";
import HierarchyCircle01Icon from "@hugeicons/core-free-icons/HierarchyCircle01Icon";
import KanbanIcon from "@hugeicons/core-free-icons/KanbanIcon";
import Note01Icon from "@hugeicons/core-free-icons/Note01Icon";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { type ComponentProps, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneDrawer } from "./PhoneDrawer";
import type { HyllaSidebarPanel, SidebarPanelContext } from "./panels";
import { TERMINALS_VIEW } from "./types";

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

/** The drawer with its pick held as the app holds it. */
function Drawer(
  props: Omit<ComponentProps<typeof PhoneDrawer>, "pick" | "onPick" | "ctx">,
) {
  const [pick, setPick] = useState<string | null>(null);
  return <PhoneDrawer {...props} ctx={ctx} pick={pick} onPick={setPick} />;
}

describe("the phone's drawer", () => {
  // Each dock keeps its own view, so the docks alone left the drawer on the
  // primary's Files whatever was picked from the secondary group.
  it("shows the panel picked from the other sidebar's group", () => {
    const onSelectView = vi.fn();
    render(
      <Drawer
        primary={{ panels: [files], activeView: "explorer" }}
        secondary={{ panels: [notes], activeView: "notes" }}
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
      <Drawer
        primary={{ panels: [files], activeView: null }}
        secondary={{ panels: [notes], activeView: null }}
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
      <Drawer
        primary={{ panels: [files], activeView: null }}
        secondary={{ panels: [graph, board, notes], activeView: "board" }}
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

  // The phone's terminal list is the drawer's own view: first in its rail,
  // and never handed to the docks, which have no such panel.
  it("lists a lead view first and keeps it from the docks", () => {
    const onSelectView = vi.fn();
    const terms = panel(TERMINALS_VIEW, "Terminals", Note01Icon, "primary");
    // The sidebar's own terminal list, as the desktop draws it: the phone's
    // stands in for it, so the rail names Terminals once.
    const docked = {
      ...panel(TERMINALS_VIEW, "Terminals", Note01Icon, "primary"),
      render: () => <p>The desktop's list</p>,
    };
    render(
      <Drawer
        primary={{ panels: [files, docked], activeView: "explorer" }}
        secondary={{ panels: [], activeView: null }}
        lead={[terms]}
        onSelectView={onSelectView}
      />,
    );
    const rail = screen.getByRole("toolbar", { name: "Sidebar panels" });
    expect(
      [...rail.querySelectorAll("button")].map((b) =>
        b.getAttribute("aria-label"),
      ),
    ).toEqual(["Terminals", "Files"]);
    fireEvent.click(screen.getByRole("button", { name: "Terminals" }));
    expect(screen.getByText("Terminals panel")).toBeTruthy();
    expect(screen.queryByText("The desktop's list")).toBeNull();
    expect(onSelectView).not.toHaveBeenCalled();
    // A wrapping rail on the phone: words, never icons alone.
    expect(rail.getAttribute("data-labels")).toBe("shown");
  });
});
