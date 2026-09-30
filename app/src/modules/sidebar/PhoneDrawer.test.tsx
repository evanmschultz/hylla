// @vitest-environment jsdom
import { FolderTreeIcon, KanbanIcon } from "@hugeicons/core-free-icons";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HyllaSidebarPanel, SidebarPanelContext } from "./panels";
import { PhoneDrawer } from "./PhoneDrawer";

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
const board = panel("board", "Board", KanbanIcon, "secondary");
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
        secondary={{ panels: [board], activeView: "board" }}
        ctx={ctx}
        onSelectView={onSelectView}
      />,
    );
    expect(screen.getByText("Files panel")).toBeTruthy();
    expect(screen.queryByText("Board panel")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Board" }));

    expect(onSelectView).toHaveBeenCalledWith("board");
    expect(screen.getByText("Board panel")).toBeTruthy();
    expect(screen.queryByText("Files panel")).toBeNull();
    expect(
      screen
        .getByRole("button", { name: "Board" })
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
        secondary={{ panels: [board], activeView: null }}
        ctx={ctx}
        onSelectView={() => {}}
      />,
    );
    const rail = screen.getByRole("toolbar", { name: "Sidebar panels" });
    expect(
      [...rail.querySelectorAll("button")].map((b) =>
        b.getAttribute("aria-label"),
      ),
    ).toEqual(["Files", "Board"]);
  });
});
