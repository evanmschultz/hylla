// @vitest-environment jsdom
import { useBoardHome } from "@/lib/boardHome";
import type {
  AgentNotification,
  AgentSession,
} from "@/modules/agents/lib/types";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import { PhoneDrawer } from "@/modules/sidebar/PhoneDrawer";
import type {
  HyllaSidebarPanel,
  SidebarPanelContext,
} from "@/modules/sidebar/panels";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { FolderGitTwoIcon, FolderTreeIcon } from "@hugeicons/core-free-icons";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneNav } from "./PhoneNav";
import { forgetTerminalVisits } from "./terminalNews";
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
  boardNews?: number;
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
  const jump = (id: number) => {
    props.jumped?.(id);
    setActiveId(id);
  };
  const terminals = {
    terminals: TABS.filter((t) => t.kind === "terminal"),
    activeId,
    onPick: jump,
    onNew: () => props.created?.(),
    desktop: null,
    // Each tab's shell has started, numbered as its tab: a tab with none is
    // no terminal, so no row.
    shells: { of: (leaf: number) => leaf / 10, subscribe: () => () => {} },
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
                ...terminals,
                onPick: after(jump),
                onNew: after(() => props.created?.()),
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
        terminals={terminals}
        boardNews={props.boardNews}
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

  // The developer, 2026-10-09: the board icon always goes to the board home.
  it("Board asks for the board's home on every tap, wherever the board was; Graph never does", () => {
    const openFeature = vi.fn();
    const home = vi.fn();
    function Board() {
      useBoardHome(home);
      return null;
    }
    render(
      <>
        <Board />
        <Host start={2} openFeature={openFeature} />
      </>,
    );
    tap("Board");
    tap("Board");
    expect(home).toHaveBeenCalledTimes(2);
    expect(openFeature.mock.calls).toEqual([["kanban"], ["kanban"]]);
    tap("Graph");
    expect(home).toHaveBeenCalledTimes(2);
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

const waitingIn = (tabId: number, leafId: number): AgentSession => ({
  leafId,
  tabId,
  agent: "claude",
  status: "waiting",
  startedAt: 0,
  lastActivityAt: 0,
  attentionSince: 0,
});
const doneIn = (
  id: string,
  tabId: number,
  kind: AgentNotification["kind"] = "finished",
): AgentNotification => ({
  id,
  source: "terminal",
  leafId: tabId * 10,
  tabId,
  agent: "claude",
  kind,
  at: 0,
  read: false,
});

describe("what is new shows as a dot on its place, never a count (DL-612)", () => {
  afterEach(() => {
    useAgentStore.setState({
      sessions: {},
      localAgent: null,
      notifications: [],
    });
    forgetTerminalVisits();
  });

  const item = (name: RegExp) => within(bar()).getByRole("button", { name });
  const dot = (name: RegExp) => item(name).querySelector("[data-new-dot]");

  it("puts a dot, with no number, on Terminals and Board, and says 'new' in each name", () => {
    useAgentStore.setState({
      sessions: { 30: waitingIn(3, 30) },
      // A board notice is the board's, never the terminals'.
      notifications: [doneIn("n1", 3), doneIn("n2", 3, "question")],
    });
    render(<Host start={2} boardNews={4} />);
    expect(item(/^Terminals/).getAttribute("aria-label")).toBe(
      "Terminals, new",
    );
    expect(item(/^Board/).getAttribute("aria-label")).toBe("Board, new");
    expect(dot(/^Terminals/)).not.toBeNull();
    expect(dot(/^Board/)).not.toBeNull();
    expect(dot(/^Sidebar/)).toBeNull();
    expect(dot(/^Graph/)).toBeNull();
    // No count anywhere on the bar: no bubble, and no digit drawn or said.
    expect(bar().querySelector("[data-count-bubble]")).toBeNull();
    expect(bar().textContent).not.toMatch(/\d/);
    for (const b of within(bar()).getAllByRole("button")) {
      expect(b.getAttribute("aria-label") ?? "").not.toMatch(/\d/);
    }
    // Drawn only: the item's name says it.
    expect(dot(/^Board/)?.getAttribute("aria-hidden")).toBe("true");
  });

  it("draws the dot in the theme's own accent token, never a fixed red", () => {
    useAgentStore.setState({ notifications: [doneIn("red-1", 3)] });
    render(<Host start={2} boardNews={1} />);
    const classes = (dot(/^Terminals/)?.getAttribute("class") ?? "").split(
      /\s+/,
    );
    expect(classes).toContain("bg-new-dot");
    // Nothing on the bar paints red or the destructive colour.
    for (const el of bar().querySelectorAll("*")) {
      const cls = el.getAttribute("class") ?? "";
      expect(cls).not.toMatch(
        /(^|[\s:])(bg|text|fill|ring|border)-(red|rose|destructive)\b/,
      );
      expect((el as HTMLElement).style?.background ?? "").toBe("");
    }
  });

  it("shows no dot while nothing is new", () => {
    render(<Host start={1} />);
    expect(bar().querySelector("[data-new-dot]")).toBeNull();
    expect(
      within(bar()).getByRole("button", { name: "Terminals" }),
    ).toBeTruthy();
  });

  it("the Terminals dot goes once the person opens the list, stays gone, and comes back for something newer", () => {
    useAgentStore.setState({ notifications: [doneIn("visit-1", 3)] });
    render(<Host start={2} />);
    expect(dot(/^Terminals/)).not.toBeNull();
    tap("Terminals, new");
    expect(dot(/^Terminals/)).toBeNull();
    expect(item(/^Terminals/).getAttribute("aria-label")).toBe("Terminals");
    // Shut again, what was there is still not new.
    tap("Terminals");
    expect(drawer()).toBeNull();
    expect(dot(/^Terminals/)).toBeNull();
    // Something that arrives later is new.
    act(() =>
      useAgentStore.setState({
        notifications: [doneIn("visit-1", 3), doneIn("visit-2", 1)],
      }),
    );
    expect(dot(/^Terminals/)).not.toBeNull();
  });

  it("news in the terminal on screen is not new: the person is there", () => {
    useAgentStore.setState({ notifications: [doneIn("here-1", 1)] });
    render(<Host start={1} />);
    expect(dot(/^Terminals/)).toBeNull();
  });

  it("a wait that ends and comes again is new again", () => {
    useAgentStore.setState({ sessions: { 30: waitingIn(3, 30) } });
    render(<Host start={2} />);
    tap("Terminals, new");
    tap("Terminals");
    expect(dot(/^Terminals/)).toBeNull();
    act(() =>
      useAgentStore.setState({
        sessions: { 30: { ...waitingIn(3, 30), status: "working" } },
      }),
    );
    act(() =>
      useAgentStore.setState({
        sessions: { 30: { ...waitingIn(3, 30), attentionSince: 5 } },
      }),
    );
    expect(dot(/^Terminals/)).not.toBeNull();
  });

  // DL-578 item 3 (D1): news in two terminals or more asks which one, in a
  // bottom sheet with Cancel, on every size.
  it("asks which terminal when two hold news, lists only those with their counts, and a pick opens it", () => {
    useAgentStore.setState({
      sessions: { 10: waitingIn(1, 10) },
      notifications: [doneIn("n1", 3), doneIn("n2", 3)],
    });
    const jumped = vi.fn();
    render(<Host start={2} jumped={jumped} />);
    tap("Terminals, new");
    const sheet = screen.getByRole("dialog", { name: "Which terminal?" });
    // The sheet shows every terminal with news: that is going there. (The
    // modal sheet hides the bar from the accessibility tree meanwhile.)
    expect(
      screen
        .getByTestId("phone-tab-bar")
        .querySelector('[data-bar-item="terminals"] [data-new-dot]'),
    ).toBeNull();
    // The sheet, not the drawer.
    expect(drawer()).toBeNull();
    const rows = within(sheet).getAllByRole("button", { name: /, \d+ new/ });
    expect(rows.map((r) => r.firstElementChild?.textContent)).toEqual([
      "shell, 1 new",
      "build, 2 new",
    ]);
    expect(
      rows.map(
        (r) =>
          r.parentElement?.querySelector("[data-count-bubble]")?.textContent,
      ),
    ).toEqual(["1", "2"]);

    // Cancel leaves the screen as it was.
    fireEvent.click(within(sheet).getByRole("button", { name: "Cancel" }));
    expect(
      screen.queryByRole("dialog", { name: "Which terminal?" }),
    ).toBeNull();
    expect(jumped).not.toHaveBeenCalled();

    // Still two terminals with news, so it still asks which.
    tap("Terminals");
    fireEvent.click(
      within(screen.getByRole("dialog", { name: "Which terminal?" })).getByRole(
        "button",
        { name: /^build/ },
      ),
    );
    expect(jumped).toHaveBeenCalledWith(3);
    expect(
      screen.queryByRole("dialog", { name: "Which terminal?" }),
    ).toBeNull();
  });

  it("opens the list as before when only one terminal holds news, with its count on its row", () => {
    useAgentStore.setState({ notifications: [doneIn("n1", 3)] });
    render(<Host start={2} />);
    tap("Terminals, new");
    expect(
      screen.queryByRole("dialog", { name: "Which terminal?" }),
    ).toBeNull();
    const list = within(drawer() as HTMLElement).getByTestId("terminal-rows");
    const build = within(list).getByRole("button", { name: /^build, 1 new/ });
    expect(
      build.parentElement?.querySelector("[data-count-bubble]")?.textContent,
    ).toBe("1");
  });
});
