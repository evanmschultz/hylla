// @vitest-environment jsdom
import { useAgentStore } from "@/modules/agents/store/agentStore";
import { PhoneDrawer } from "@/modules/sidebar/PhoneDrawer";
import type {
  HyllaSidebarPanel,
  SidebarPanelContext,
} from "@/modules/sidebar/panels";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { FolderGitTwoIcon, FolderTreeIcon } from "@hugeicons/core-free-icons";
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
import { terminalsPanel } from "./TerminalsList";
import { usePhoneDrawer } from "./usePhoneDrawer";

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

const TABS = [terminal(1, "shell"), feature(2, "kanban"), terminal(3, "build")];

const panel = (
  id: string,
  label: string,
  icon: HyllaSidebarPanel["icon"],
): HyllaSidebarPanel => ({
  id,
  label,
  icon,
  group: "primary",
  render: () => <p>{`${label} panel`}</p>,
});
const FILES = panel("explorer", "Files", FolderTreeIcon);
const GIT = panel("source-control", "Source Control", FolderGitTwoIcon);

/**
 * The app's side, wired as App wires it: one drawer holding the terminal list
 * and the panels, opened by the bar through `usePhoneDrawer`, and a pick that
 * really moves the open tab and shuts the drawer.
 */
function Host(props: {
  start: number;
  openFeature?: (kind: "kanban" | "graph") => void;
  jumped?: (id: number) => void;
  created?: () => void;
}) {
  const [activeId, setActiveId] = useState(props.start);
  const [open, setOpen] = useState(false);
  const drawer = usePhoneDrawer(open, setOpen);
  const after =
    <A extends unknown[]>(fn: (...a: A) => void) =>
    (...a: A) => {
      fn(...a);
      setOpen(false);
    };
  return (
    <>
      {open ? (
        <div data-testid="drawer">
          <PhoneDrawer
            primary={{ panels: [FILES, GIT], activeView: "explorer" }}
            secondary={{ panels: [], activeView: null }}
            lead={[
              terminalsPanel({
                terminals: TABS.filter((t) => t.kind === "terminal"),
                activeId,
                onPick: after((id: number) => {
                  props.jumped?.(id);
                  setActiveId(id);
                }),
                onNew: after(() => props.created?.()),
                desktop: null,
                shells: { of: () => null, subscribe: () => () => {} },
              }),
            ]}
            ctx={{} as SidebarPanelContext}
            pick={drawer.view}
            onPick={drawer.pick}
            onSelectView={() => {}}
          />
        </div>
      ) : null}
      <PhoneNav
        tabs={TABS}
        activeId={activeId}
        openFeature={props.openFeature ?? (() => {})}
        drawer={drawer}
      />
    </>
  );
}

const bar = () => screen.getByRole("navigation", { name: "Main" });
const tap = (name: string) =>
  fireEvent.click(within(bar()).getByRole("button", { name }));
const drawer = () => screen.queryByTestId("drawer");

describe("what the phone's tab bar does in the app", () => {
  it("Board opens the board and Graph the graph", () => {
    const openFeature = vi.fn();
    render(<Host start={1} openFeature={openFeature} />);
    tap("Board");
    tap("Graph");
    expect(openFeature.mock.calls).toEqual([["kanban"], ["graph"]]);
    expect(drawer()).toBeNull();
  });

  it("Terminals opens the sidebar on the list of terminals, and a pick goes to one", () => {
    const jumped = vi.fn();
    render(<Host start={2} jumped={jumped} />);
    tap("Terminals");

    const list = within(drawer() as HTMLElement).getByTestId("terminals-list");
    const here = within(list).getByTestId("terminal-rows");
    expect(
      within(here)
        .getAllByRole("button")
        .map((b) => b.firstElementChild?.textContent),
    ).toEqual(["shell", "build"]);
    // The drawer's own rail says the terminals are what it shows.
    expect(
      within(drawer() as HTMLElement)
        .getByRole("button", { name: "Terminals", pressed: true })
        .getAttribute("aria-pressed"),
    ).toBe("true");
    expect(
      within(bar())
        .getByRole("button", { name: "Terminals" })
        .getAttribute("aria-expanded"),
    ).toBe("true");
    // Opening the list is not a jump: nothing moves until a pick.
    expect(jumped).not.toHaveBeenCalled();

    fireEvent.click(within(here).getByRole("button", { name: /^build/ }));
    expect(jumped).toHaveBeenCalledWith(3);
    expect(drawer()).toBeNull();
    expect(
      within(bar())
        .getByRole("button", { name: "Terminals" })
        .getAttribute("aria-current"),
    ).toBe("page");
  });

  it("+ New in the list starts a terminal and gets out of the way", () => {
    const created = vi.fn();
    render(<Host start={1} created={created} />);
    tap("Terminals");
    fireEvent.click(screen.getByRole("button", { name: "New terminal" }));
    expect(created).toHaveBeenCalledTimes(1);
    expect(drawer()).toBeNull();
  });

  it("Sidebar opens the panels, not the list, and goes back to the panel last picked", () => {
    render(<Host start={1} />);
    tap("Sidebar");
    expect(screen.getByText("Files panel")).toBeTruthy();
    expect(screen.queryByTestId("terminals-list")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    expect(screen.getByText("Source Control panel")).toBeTruthy();

    // Over to the list, then back: the panel, not the list and not Files.
    tap("Terminals");
    expect(screen.getByTestId("terminals-list")).toBeTruthy();
    tap("Sidebar");
    expect(screen.getByText("Source Control panel")).toBeTruthy();
    expect(
      within(bar())
        .getByRole("button", { name: "Sidebar" })
        .getAttribute("aria-expanded"),
    ).toBe("true");
    expect(
      within(bar())
        .getByRole("button", { name: "Terminals" })
        .getAttribute("aria-expanded"),
    ).toBe("false");

    // The list picked from the drawer's own rail is not a panel to go back to.
    fireEvent.click(
      within(screen.getByRole("toolbar", { name: "Sidebar panels" })).getByRole(
        "button",
        { name: "Terminals" },
      ),
    );
    expect(screen.getByTestId("terminals-list")).toBeTruthy();
    tap("Sidebar");
    expect(screen.getByText("Source Control panel")).toBeTruthy();
  });

  it("a second tap on the part already showing shuts the drawer", () => {
    render(<Host start={1} />);
    tap("Terminals");
    tap("Terminals");
    expect(drawer()).toBeNull();
    tap("Sidebar");
    tap("Sidebar");
    expect(drawer()).toBeNull();
  });
});

describe("agent activity on the bar (DL-559 item 2)", () => {
  afterEach(() =>
    useAgentStore.setState({
      sessions: {},
      localAgent: null,
      notifications: [],
    }),
  );

  it("is a count on Terminals: agents waiting plus finished runs not yet seen", () => {
    useAgentStore.setState({
      sessions: {
        10: {
          leafId: 10,
          tabId: 1,
          agent: "claude",
          status: "waiting",
          startedAt: 0,
          lastActivityAt: 0,
          attentionSince: 0,
        },
      },
      notifications: [
        {
          id: "n1",
          source: "terminal",
          leafId: 30,
          tabId: 3,
          agent: "claude",
          kind: "finished",
          at: 0,
          read: false,
        },
      ],
    });
    render(<Host start={1} />);
    const terminals = within(bar()).getByRole("button", {
      name: "Terminals, 2 new",
    });
    expect(terminals.querySelector("[data-count-bubble]")?.textContent).toBe(
      "2",
    );
    // No other item carries it.
    expect(bar().querySelectorAll("[data-count-bubble]")).toHaveLength(1);
  });

  it("shows no count while no agent wants the reader", () => {
    render(<Host start={1} />);
    expect(
      within(bar()).getByRole("button", { name: "Terminals" }),
    ).toBeTruthy();
    expect(bar().querySelector("[data-count-bubble]")).toBeNull();
  });
});
