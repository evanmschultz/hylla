// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import {
  type TerminalSession,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import {
  claimEndedShell,
  endedNotice,
  markPtyLost,
} from "@/modules/terminal/lib/useTerminalSession";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** What the service's record of shells says when asked: set per test. */
let shellsRead: () => Promise<unknown> = async () => ({
  live: [],
  closed: [],
  ended: "stopped",
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) =>
    cmd === "pty_shells_read" ? shellsRead() : [],
  ),
  transformCallback: vi.fn(() => 0),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));
const info = vi.fn();
vi.mock("sonner", () => ({
  toast: Object.assign(vi.fn(), {
    info: (...a: unknown[]) => info(...a),
    error: vi.fn(),
    warning: vi.fn(),
    dismiss: vi.fn(),
  }),
}));

import { closedWords } from "@/modules/terminal/lib/closedHere";
import {
  closeClosedTerminal,
  useCloseUnlistedTerminals,
} from "./useTerminalNames";

/** One tab on one restored pane, `leaf`, naming terminal `pty`. */
const oneTab = (leaf: number, pty: number, spaceId = "default"): Tab =>
  ({
    id: leaf,
    kind: "terminal",
    spaceId,
    title: "workspace",
    customTitle: "deploy",
    paneTree: { kind: "leaf", id: leaf, pty },
    activeLeafId: leaf,
  }) as unknown as Tab;

/** Lets the service's answer land and be acted on. */
const settled = () => act(async () => {});

const session = (id: number): TerminalSession => ({
  id,
  shellPid: 500 + id,
  name: null,
  command: "zsh",
  folder: "/Users/me/workspace",
  startedMs: 0,
  outputMs: 0,
  ended: null,
  service: "/data/sessions.sock",
  computer: "3f1c9a52-7d10-4c1e-9a7b-0d5e2f6a8b41",
});

/** The terminal service's listing, as a read of it lands. */
function listed(...ids: number[]): void {
  useTerminalNames.setState({
    sessions: ids.map(session),
    names: new Map(),
    error: null,
    loaded: true,
  });
}

/**
 * Tab 1 is split over terminals 3 and 4, restored and never shown; tab 2's
 * shell has not started yet.
 */
const tabs = [
  {
    id: 1,
    kind: "terminal",
    spaceId: "default",
    title: "workspace · zsh",
    paneTree: {
      kind: "split",
      id: 9,
      dir: "row",
      children: [
        { kind: "leaf", id: 10, pty: 3 },
        { kind: "leaf", id: 11, pty: 4 },
      ],
    },
    activeLeafId: 10,
  },
  {
    id: 2,
    kind: "terminal",
    spaceId: "default",
    title: "workspace",
    paneTree: { kind: "leaf", id: 12 },
    activeLeafId: 12,
  },
] as unknown as Tab[];

beforeEach(() => {
  useTerminalNames.setState({
    sessions: [],
    names: new Map(),
    error: null,
    loaded: false,
  });
});

afterEach(cleanup);

describe("a terminal closed anywhere", () => {
  // DL-660 item 2: closed from the phone, it is closed here too, shown or not.
  it("closes the pane showing it, and no other", async () => {
    shellsRead = async () => ({ live: [4], closed: [3], ended: "stopped" });
    listed(3, 4);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: tabs }, (leaf) =>
        closed.push(leaf),
      ),
    );

    act(() => listed(4));
    await settled();
    expect(closed).toEqual([10]);

    // A read that failed lists nothing new: nothing more closes.
    act(() => useTerminalNames.setState({ error: "the service is away" }));
    expect(closed).toEqual([10]);
  });

  // DL-661: the service stopped under the running app, which started a new
  // one. That one lists none of the old terminals, yet nobody closed them:
  // each tab stays, ended, saying why.
  it("never closes a pane whose shell ended with nobody closing it", () => {
    listed(3, 4);
    claimEndedShell(10, { kind: "ended", why: "stopped" }, 3);
    claimEndedShell(11, { kind: "ended", why: "stopped" }, 4);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: tabs }, (leaf) =>
        closed.push(leaf),
      ),
    );
    act(() => listed());
    expect(closed).toEqual([]);
  });

  // The same for a tab restored and never shown: no pane is bound to its
  // shell, so only the window's word that its service stopped keeps it.
  it("keeps a never-shown tab ended when its service stopped", () => {
    listed(5);
    const unshown = [
      {
        id: 3,
        kind: "terminal",
        spaceId: "default",
        title: "workspace",
        paneTree: { kind: "leaf", id: 20, pty: 5 },
        activeLeafId: 20,
      },
    ] as unknown as Tab[];
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: unshown }, (leaf) =>
        closed.push(leaf),
      ),
    );
    markPtyLost(
      5,
      "The terminal service stopped, so this shell has ended.",
      true,
    );
    act(() => listed());
    expect([closed, endedNotice(20)]).toEqual([
      [],
      { kind: "ended", why: "stopped" },
    ]);
  });

  // The race: a list read lands after the service died but before the window
  // hears so. The terminal is missing from it, yet no person closed it: the
  // tab stays, ended, and nothing says "Closed".
  it("keeps ended, never closes, a terminal gone with no person's close", async () => {
    shellsRead = async () => ({ live: [], closed: [], ended: "stopped" });
    listed(30);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: [oneTab(31, 30)] }, (leaf) =>
        closed.push(leaf),
      ),
    );
    act(() => listed());
    await settled();
    expect([closed, endedNotice(31)]).toEqual([
      [],
      { kind: "ended", why: "stopped" },
    ]);
  });

  // A paused service (SIGSTOP) answers nothing: whether the shell lives is
  // unknown, so the tab says it could not be checked, never that it ended.
  it("keeps a tab as could-not-check when the service cannot say", async () => {
    shellsRead = async () => {
      throw new Error("the terminal service did not answer");
    };
    listed(32);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: [oneTab(33, 32)] }, (leaf) =>
        closed.push(leaf),
      ),
    );
    act(() => listed());
    await settled();
    expect([closed, endedNotice(33)]).toEqual([
      [],
      { kind: "unread", error: "Error: the terminal service did not answer" },
    ]);
  });

  // Still held by this window: what became of it reaches the window itself.
  it("leaves a terminal the window still holds as it is", async () => {
    shellsRead = async () => ({ live: [34], closed: [], ended: "stopped" });
    listed(34);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: [oneTab(35, 34)] }, (leaf) =>
        closed.push(leaf),
      ),
    );
    act(() => listed());
    await settled();
    expect([closed, endedNotice(35)]).toEqual([[], null]);
  });

  it("never closes a terminal opened after the last listing", () => {
    listed(4);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: tabs }, (leaf) =>
        closed.push(leaf),
      ),
    );
    // 3 was never listed here: a listing read before it opened.
    act(() => listed(4));
    expect(closed).toEqual([]);
  });
});

describe("a pane whose terminal a person closed", () => {
  // DL-660: "Closed" is said, as plain information, only of a person's close.
  it("goes, and the desktop says it was closed, by its shown name", () => {
    info.mockClear();
    const closedLeaves: number[] = [];
    const boards: string[] = [];
    const tabsNow = [oneTab(40, 41), oneTab(42, 43)];
    closeClosedTerminal(
      tabsNow,
      40,
      (leaf) => closedLeaves.push(leaf),
      () => boards.push("board"),
    );
    expect([closedLeaves, boards, info.mock.calls]).toEqual([
      [40],
      [],
      [[closedWords("deploy"), { id: "closed-leaf:40" }]],
    ]);
  });

  it("opens the board when it was the space's last pane", () => {
    const boards: string[] = [];
    closeClosedTerminal(
      [oneTab(44, 45, "solo")],
      44,
      () => {},
      () => boards.push("board"),
    );
    expect(boards).toEqual(["board"]);
  });
});
