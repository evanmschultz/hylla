// @vitest-environment jsdom
import type { Tab } from "@/modules/tabs/lib/useTabs";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneNav } from "./PhoneNav";

afterEach(cleanup);

const terminal = (id: number, title: string): Tab =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title,
    customTitle: title,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  }) as Tab;
const feature = (id: number, kind: "kanban" | "graph"): Tab =>
  ({ id, kind, spaceId: "s", title: kind }) as Tab;

const TABS = [
  terminal(1, "shell"),
  feature(2, "kanban"),
  terminal(3, "desktop 1"),
];

/**
 * The app's side of the wiring, as the app hands it over: a jump really
 * moves the open tab, so a second tap sees where the first one went.
 */
function Host(props: {
  start: number;
  openFeature: (kind: "kanban" | "graph") => void;
  jumped: (id: number) => void;
}) {
  const [activeId, setActiveId] = useState(props.start);
  return (
    <PhoneNav
      tabs={TABS}
      activeId={activeId}
      sidebarOpen={false}
      openFeature={props.openFeature}
      jumpToTab={(id) => {
        props.jumped(id);
        setActiveId(id);
      }}
      openNewTab={() => {}}
      toggleSidebar={() => {}}
      desktop={null}
    />
  );
}

const bar = () => screen.getByRole("navigation", { name: "Main" });
const tap = (name: string) =>
  fireEvent.click(within(bar()).getByRole("button", { name }));

describe("what the phone's tab bar does in the app", () => {
  it("Board opens the board and Graph the graph", () => {
    const openFeature = vi.fn();
    render(<Host start={1} openFeature={openFeature} jumped={() => {}} />);
    tap("Board");
    tap("Graph");
    expect(openFeature.mock.calls).toEqual([["kanban"], ["graph"]]);
  });

  it("from the board with no terminal used yet, Terminals opens the first", () => {
    const jumped = vi.fn();
    render(<Host start={2} openFeature={() => {}} jumped={jumped} />);
    tap("Terminals");
    expect(jumped.mock.calls).toEqual([[1]]);
    expect(screen.queryByTestId("terminals-sheet")).toBeNull();
  });

  it("on a terminal, Terminals lists them all, and a pick opens one", () => {
    const jumped = vi.fn();
    render(<Host start={3} openFeature={() => {}} jumped={jumped} />);
    tap("Terminals");
    expect(jumped).not.toHaveBeenCalled();
    const sheet = screen.getByTestId("terminals-sheet");
    const here = within(sheet).getByRole("region", {
      name: "Open on this phone",
    });
    expect(
      within(here)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["shell", "desktop 1"]);
    fireEvent.click(within(here).getByRole("button", { name: "shell" }));
    expect(jumped).toHaveBeenCalledWith(1);
  });

  it("remembers the terminal left for another screen", () => {
    const jumped = vi.fn();
    function Leaves() {
      const [activeId, setActiveId] = useState(3);
      return (
        <>
          <button type="button" onClick={() => setActiveId(2)}>
            to the board
          </button>
          <PhoneNav
            tabs={TABS}
            activeId={activeId}
            sidebarOpen={false}
            openFeature={() => {}}
            jumpToTab={(id) => {
              jumped(id);
              setActiveId(id);
            }}
            openNewTab={() => {}}
            toggleSidebar={() => {}}
            desktop={null}
          />
        </>
      );
    }
    render(<Leaves />);
    fireEvent.click(screen.getByRole("button", { name: "to the board" }));
    tap("Terminals");
    expect(jumped).toHaveBeenCalledWith(3);
  });
});
