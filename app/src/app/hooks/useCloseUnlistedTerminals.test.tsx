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

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => []),
  transformCallback: vi.fn(() => 0),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

import { useCloseUnlistedTerminals } from "./useTerminalNames";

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
  it("closes the pane showing it, and no other", () => {
    listed(3, 4);
    const closed: number[] = [];
    renderHook(() =>
      useCloseUnlistedTerminals(true, { current: tabs }, (leaf) =>
        closed.push(leaf),
      ),
    );

    act(() => listed(4));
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
