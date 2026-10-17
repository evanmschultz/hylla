// @vitest-environment jsdom

/**
 * The launch mirror and the notice activator through the real hooks, the real
 * question and terminal links, the real spaces store and a real toaster. Only
 * the desktop is stood in, across Tauri's IPC.
 */

import { settleToasts } from "@/components/ui/sonner.test-support";
import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import type { Tab } from "@/modules/tabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import {
  DesktopIpc,
  type IpcAnswer,
} from "@/modules/terminal/terminalBoundary.test-support";
import { act, cleanup, render, screen } from "@testing-library/react";
import type { RefObject } from "react";
import { Toaster, toast } from "sonner";
import {
  afterAll,
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

vi.mock(
  "@xterm/addon-webgl",
  () => import("@/modules/terminal/terminalBoundary.test-support"),
);

/** What the desktop holds and answers; each test sets what it needs. */
const desktop = {
  sessions: [] as DesktopSessionInfo[],
  lists: 0,
  /** Held open until a test releases it, so a listing is in flight. */
  gate: null as Promise<void> | null,
  /** Listings answered before the desktop goes quiet, so a loop that never
   * stops ends as a failed count instead of starving the test of memory. */
  cap: Number.POSITIVE_INFINITY,
  stored: new Map<string, unknown>(),
};

const answer: IpcAnswer = (cmd, raw) => {
  const args = (raw ?? {}) as { store?: string; key?: string; value?: unknown };
  const at = `${args.store}/${args.key}`;
  switch (cmd) {
    case "remote_sessions": {
      desktop.lists += 1;
      if (desktop.lists > desktop.cap) return new Promise<never>(() => {});
      const gate = desktop.gate;
      return gate === null
        ? desktop.sessions
        : gate.then(() => desktop.sessions);
    }
    case "pty_sessions":
      return [];
    case "hylla_app_store_get":
      return desktop.stored.get(at) ?? null;
    case "hylla_app_store_set":
      desktop.stored.set(at, args.value);
      return null;
    case "hylla_app_store_delete":
      return desktop.stored.delete(at);
    case "hylla_app_store_entries":
      return [];
  }
  throw new Error(`unanswered IPC command: ${cmd}`);
};

// Installed before the modules load: they subscribe as they import.
const ipc = new DesktopIpc().install();
ipc.reset(answer);

const { pendingTerminal, requestTerminal, settleTerminal } = await import(
  "@/lib/terminalLink"
);
const { useSpaces } = await import("@/modules/spaces/lib/useSpaces");
const { TERMINAL_GONE } = await import("@/modules/notices/open");
const { useActivateTerminalTarget, usePhoneLaunchMirror } = await import(
  "./useTerminalTargets"
);
const { setLinkStatus, linkNotices, clearLinkNotices } = await import(
  "@/lib/remote/linkStatus"
);
const { SESSIONS_UNREADABLE } = await import(
  "@/modules/sidebar/lib/desktopSession"
);
const { useTerminalNames } = await import(
  "@/modules/terminal/lib/terminalNames"
);
type DesktopTab = import("@/modules/spaces/lib/mirrorDesktop").DesktopTab;

const terminal = (id: number, leaf: number, extra: object = {}): Tab =>
  ({
    id,
    kind: "terminal",
    title: "api",
    paneTree: { kind: "leaf", id: leaf },
    activeLeafId: leaf,
    ...extra,
  }) as unknown as Tab;

beforeEach(() => {
  desktop.sessions = [
    { id: 9, cols: 80, rows: 24, shell_pid: 900 },
    { id: 11, cols: 80, rows: 24, shell_pid: 1100 },
  ];
  desktop.lists = 0;
  desktop.gate = null;
  desktop.cap = Number.POSITIVE_INFINITY;
  useSpaces.setState({ activeId: "a" });
});

afterEach(() => {
  act(() => {
    toast.dismiss();
  });
  cleanup();
  ipc.reset(answer);
  const left = pendingTerminal();
  if (left !== null) settleTerminal(left);
});
afterAll(settleToasts);

type Activate = (tabId: number, leafId: number) => boolean;

function Activator(props: {
  tabsRef: RefObject<Tab[]>;
  setActiveId: (id: number) => void;
  focusPane: (tabId: number, leafId: number) => void;
  out: { current: Activate | null };
}) {
  props.out.current = useActivateTerminalTarget(
    props.tabsRef,
    props.setActiveId,
    props.focusPane,
  );
  return null;
}

function mountActivator(tabs: Tab[]) {
  const tabsRef = { current: tabs };
  const setActiveId = vi.fn();
  const focusPane = vi.fn();
  const out: { current: Activate | null } = { current: null };
  render(
    <>
      <Toaster />
      <Activator
        tabsRef={tabsRef}
        setActiveId={setActiveId}
        focusPane={focusPane}
        out={out}
      />
    </>,
  );
  const activate = out.current;
  if (activate === null) throw new Error("the hook returned nothing");
  return { tabsRef, setActiveId, focusPane, activate };
}

describe("going to a notice's terminal", () => {
  it("switches to its space, then its tab and pane", async () => {
    const m = mountActivator([terminal(42, 43, { spaceId: "b" })]);

    let went = false;
    act(() => {
      went = m.activate(42, 43);
    });
    await settled();

    expect({
      went,
      space: useSpaces.getState().activeId,
      stored: desktop.stored.get("spaces/activeId"),
      tab: m.setActiveId.mock.calls,
      pane: m.focusPane.mock.calls,
      said: screen.queryByText(TERMINAL_GONE),
    }).toEqual({
      went: true,
      space: "b",
      stored: "b",
      tab: [[42]],
      pane: [[42, 43]],
      said: null,
    });
  });

  // The notice was raised while the terminal was open; the tabs it is checked
  // against are the ones open at the click.
  it("stays put and says so when the terminal closed after the notice", async () => {
    const m = mountActivator([terminal(42, 43, { spaceId: "b" })]);
    m.tabsRef.current = [terminal(7, 8)];

    let went = true;
    act(() => {
      went = m.activate(42, 43);
    });

    expect(await screen.findByText(TERMINAL_GONE)).toBeTruthy();
    expect({
      went,
      space: useSpaces.getState().activeId,
      tab: m.setActiveId.mock.calls,
      pane: m.focusPane.mock.calls,
    }).toEqual({ went: false, space: "a", tab: [], pane: [] });
  });

  it("stays put when only the terminal's pane was closed", async () => {
    const m = mountActivator([terminal(42, 44)]);

    let went = true;
    act(() => {
      went = m.activate(42, 43);
    });

    expect(await screen.findByText(TERMINAL_GONE)).toBeTruthy();
    expect({ went, tab: m.setActiveId.mock.calls }).toEqual({
      went: false,
      tab: [],
    });
  });
});

function Mirror(props: {
  enabled: boolean;
  tabsRef: RefObject<Tab[]>;
  attach: (remote: RemoteTarget) => void;
  drop?: (gone: DesktopTab) => void;
  mirror?: (leafId: number, to: RemoteTarget) => void;
}) {
  usePhoneLaunchMirror(
    props.enabled,
    props.tabsRef,
    props.attach,
    props.drop ?? (() => {}),
    props.mirror ?? (() => {}),
  );
  return null;
}

/** Holds the desktop's next listings in flight until the returned release. */
function holdListing(): () => void {
  let release: () => void = () => {};
  desktop.gate = new Promise<void>((r) => {
    release = r;
  });
  return release;
}

async function settled(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("the phone's launch mirror", () => {
  it("attaches the desktop's newest terminal, once", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    const view = render(
      <Mirror enabled={true} tabsRef={tabsRef} attach={attach} />,
    );
    await settled();

    expect(attach).toHaveBeenCalledTimes(1);
    const remote = attach.mock.calls[0][0] as RemoteTarget;
    expect(remote.sessionId).toBe(11);
    expect(remote.connection.state).toBe("authenticated");

    // A new attach callback is a new render of the App, not a new launch.
    const later = vi.fn();
    view.rerender(<Mirror enabled={true} tabsRef={tabsRef} attach={later} />);
    await settled();
    expect(attach).toHaveBeenCalledTimes(1);
    expect(later).not.toHaveBeenCalled();
  });

  it("waits until it is enabled", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    const view = render(
      <Mirror enabled={false} tabsRef={tabsRef} attach={attach} />,
    );
    await settled();
    expect(desktop.lists).toBe(0);
    expect(attach).not.toHaveBeenCalled();

    view.rerender(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();
    expect(attach).toHaveBeenCalledTimes(1);
  });

  it("leaves launch alone when a tab already mirrors a desktop terminal", async () => {
    const attach = vi.fn();
    const tabsRef = {
      current: [terminal(1, 2), terminal(3, 4, { remote: { sessionId: 9 } })],
    };
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();

    expect(attach).not.toHaveBeenCalled();
  });

  it("leaves launch alone while a tapped push waits to open its own terminal", async () => {
    requestTerminal(9, 900);
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();

    expect(attach).not.toHaveBeenCalled();
  });

  /**
   * A fresh module graph per test: a question tap is remembered for the whole
   * launch, so it must not leak into the launches the other tests model.
   */
  async function freshLaunch() {
    vi.resetModules();
    const link = await import("@/lib/questionLink");
    const { usePhoneLaunchMirror: mirror } = await import(
      "./useTerminalTargets"
    );
    function FreshMirror(props: {
      tabsRef: RefObject<Tab[]>;
      attach: (remote: RemoteTarget) => void;
    }) {
      mirror(
        true,
        props.tabsRef,
        props.attach,
        () => {},
        () => {},
      );
      return null;
    }
    return { link, FreshMirror };
  }

  // A cold start from a tapped question: the board opens the card and settles
  // the tap before the desktop's listing comes back. The card stays in front.
  it("leaves launch alone once a question tap was seen, even after the board opened it", async () => {
    const { link, FreshMirror } = await freshLaunch();
    link.requestQuestion("hylla.work@main/question/q1");
    const asked = link.pendingQuestion();
    if (asked === null) throw new Error("the tap was not held");
    link.settleQuestion(asked);
    const attach = vi.fn();
    render(
      <FreshMirror tabsRef={{ current: [terminal(1, 2)] }} attach={attach} />,
    );
    await settled();

    expect({ listed: desktop.lists, attach: attach.mock.calls }).toEqual({
      listed: 1,
      attach: [],
    });
  });

  // The tap lands while the listing is in flight, and the board settles it
  // before the listing returns.
  it("leaves launch alone when a question tap lands while the listing is in flight", async () => {
    const { link, FreshMirror } = await freshLaunch();
    const release = holdListing();
    const attach = vi.fn();
    render(
      <FreshMirror tabsRef={{ current: [terminal(1, 2)] }} attach={attach} />,
    );
    await settled();
    link.requestQuestion("hylla.work@main/question/q1");
    const asked = link.pendingQuestion();
    if (asked !== null) link.settleQuestion(asked);
    release();
    await settled();

    expect({ listed: desktop.lists, attach: attach.mock.calls }).toEqual({
      listed: 1,
      attach: [],
    });
  });

  // The opposite: a launch with no question tap still opens on the desktop's
  // newest terminal, in the same fresh module graph.
  it("still mirrors the newest on a launch that saw no question tap", async () => {
    const { FreshMirror } = await freshLaunch();
    const attach = vi.fn();
    render(
      <FreshMirror tabsRef={{ current: [terminal(1, 2)] }} attach={attach} />,
    );
    await settled();

    expect(
      attach.mock.calls.map((c) => (c[0] as RemoteTarget).sessionId),
    ).toEqual([11]);
  });

  // F4: the desktop restarts, and the link comes back. The person had moved
  // off the mirrored terminal (to the board, say): nothing is opened over
  // where they are.
  it("opens nothing over where the person is when the link comes back", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();
    expect(attach).toHaveBeenCalledTimes(1);

    act(() => setLinkStatus("lost"));
    act(() => setLinkStatus("live"));
    await settled();
    expect({
      listed: desktop.lists,
      attached: attach.mock.calls.length,
    }).toEqual({ listed: 2, attached: 1 });
  });

  // The listing awaits; a tab the boot restores meanwhile is read at the end.
  it("reads the tabs again after listing the desktop's terminals", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    const release = holdListing();
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    tabsRef.current = [terminal(3, 4, { remote: { sessionId: 9 } })];
    release();
    await settled();

    expect(attach).not.toHaveBeenCalled();
  });

  // DL-660 item 2: closed from any device, a terminal's tab here goes at once,
  // not at the next launch or reconnect, and the words name it as the phone
  // last named it.
  it("closes a tab whose terminal the desktop stops listing, by the name it showed", async () => {
    const drop = vi.fn();
    const tabsRef = {
      current: [
        terminal(3, 4, {
          remote: { sessionId: 9, shellPid: 900 },
          title: "Terminal 1",
          sessionTitle: "workspace · zsh 2",
        }),
      ],
    };
    render(
      <Mirror enabled={true} tabsRef={tabsRef} attach={vi.fn()} drop={drop} />,
    );
    await settled();
    expect(drop).not.toHaveBeenCalled();

    // Closed from Settings: the desktop lists it no more, and tells the phone.
    desktop.sessions = desktop.sessions.filter((s) => s.id !== 9);
    act(() => useTerminalNames.setState({ sessions: [], loaded: true }));
    await settled();

    expect(drop.mock.calls.map((c) => c[0])).toEqual([
      { tabId: 3, sessionId: 9, shellPid: 900, name: "workspace · zsh 2" },
    ]);
  });

  // DL-661: a new shell started in the desktop's own kept tab takes that
  // tab's place there; the phone's tab on it follows, and is never closed as
  // a terminal "no longer on your computer".
  it("follows a kept tab to the new shell started in its place", async () => {
    const drop = vi.fn();
    const tabsRef = {
      current: [terminal(3, 4, { remote: { sessionId: 9, shellPid: 0 } })],
    };
    // As the tabs' own mirror does: the tab now shows the new shell, in a
    // fresh pane, so the next listing has nothing more to follow.
    const mirror = vi.fn((_leaf: number, to: RemoteTarget) => {
      tabsRef.current = [
        terminal(3, 5, {
          remote: { sessionId: to.sessionId, shellPid: to.shellPid },
        }),
      ];
    });
    desktop.sessions = [
      {
        id: 9,
        cols: 0,
        rows: 0,
        shell_pid: 0,
        kept: { name: "a", why: "restart" },
      },
    ];
    render(
      <Mirror
        enabled={true}
        tabsRef={tabsRef}
        attach={vi.fn()}
        drop={drop}
        mirror={mirror}
      />,
    );
    await settled();
    desktop.sessions = [
      { id: 12, cols: 80, rows: 24, shell_pid: 1200, replaces: 9 },
    ];
    act(() => useTerminalNames.setState({ sessions: [], loaded: true }));
    await settled();
    // By the tab's own pane: that tab, and no new one, shows the new shell.
    expect({
      dropped: drop.mock.calls.length,
      mirrored: mirror.mock.calls.map(([leaf, to]) => [
        leaf,
        to.sessionId,
        to.shellPid,
      ]),
    }).toEqual({ dropped: 0, mirrored: [[4, 12, 1200]] });
  });

  // A tab of several panes gets the new shell in a tab of its own and stays on
  // the old terminal, so every listing names it again. Reading the names
  // lists again; following each time would never stop.
  it("follows a tab to one new shell once, however often it is listed", async () => {
    const mirror = vi.fn();
    const tabsRef = {
      current: [terminal(3, 4, { remote: { sessionId: 9, shellPid: 0 } })],
    };
    desktop.sessions = [
      { id: 12, cols: 80, rows: 24, shell_pid: 1200, replaces: 9 },
    ];
    desktop.cap = 50;
    render(
      <Mirror
        enabled={true}
        tabsRef={tabsRef}
        attach={vi.fn()}
        mirror={mirror}
      />,
    );
    await settled();
    act(() => useTerminalNames.setState({ sessions: [], loaded: true }));
    await settled();
    expect({
      mirrored: mirror.mock.calls.length,
      settles: desktop.lists < 10,
    }).toEqual({ mirrored: 1, settles: true });
  });

  // A bad answer at launch is said where the phone says what the link cost
  // (its role=alert band), in plain words, never only in the console; a list
  // that reads later takes it down, because it is no longer true.
  it("says a terminal list it cannot read in the notice band, and takes it down once one reads", async () => {
    const good = desktop.sessions;
    desktop.sessions = { not: "a list" } as unknown as DesktopSessionInfo[];
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const attach = vi.fn();
    render(
      <Mirror
        enabled={true}
        tabsRef={{ current: [terminal(1, 2)] }}
        attach={attach}
      />,
    );
    await settled();
    const said = [...linkNotices()];

    desktop.sessions = good;
    act(() => setLinkStatus("lost"));
    act(() => setLinkStatus("live"));
    await settled();
    logged.mockRestore();
    const after = [...linkNotices()];
    clearLinkNotices();

    expect({ said, after, attached: attach.mock.calls.length }).toEqual({
      said: [SESSIONS_UNREADABLE],
      after: [],
      // The first listing that read is the launch's: it still mirrors.
      attached: 1,
    });
  });
});
