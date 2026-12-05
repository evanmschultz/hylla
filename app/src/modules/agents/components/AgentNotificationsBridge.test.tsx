// @vitest-environment jsdom

/**
 * The agent bridge through the real route, the real notice send, the real
 * agent toast, the real system notice, the real window-focus hook, the real
 * managed-review check and real terminal sessions. Stood in: the desktop
 * across Tauri's IPC, the notification permission the webview's host
 * injects, and whether the document has focus.
 */

import { settleToasts } from "@/components/ui/sonner.test-support";
import type { NoticeOutcome } from "@/modules/notices/api";
import type { Tab } from "@/modules/tabs";
import {
  DesktopIpc,
  DesktopMirror,
  type IpcAnswer,
  installTerminalHost,
  layOutCells,
  renderPane,
} from "@/modules/terminal/terminalBoundary.test-support";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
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

/** What the desktop answers; each test sets what it needs. */
const held = {
  outcome: {
    desktop: "system",
    desktopError: null,
    phone: "sent",
    phoneError: null,
    boardUnchecked: false,
  } as NoticeOutcome,
  /** The pty each next terminal the page opens is given. */
  ptys: [] as number[],
};

const desktop: IpcAnswer = (cmd) => {
  switch (cmd) {
    case "hylla_notice_post":
      return held.outcome;
    case "hylla_system_notice":
      return null;
    case "pty_open": {
      const id = held.ptys.shift();
      if (id === undefined) throw new Error("no pty was expected");
      return id;
    }
  }
  // The terminal's own plumbing (fonts, resize, focus), none of it judged here.
  return null;
};

// The webview's host grants notices before the page runs; jsdom has none.
Object.defineProperty(window, "Notification", {
  configurable: true,
  value: { permission: "granted" },
});
// The window starts behind another app; the desktop says when that changes.
vi.spyOn(document, "hasFocus").mockReturnValue(false);

// Installed before the modules load: the terminal sessions subscribe as they
// import.
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();
layOutCells({ width: 8, height: 20 });

const { PRIVATE_TITLE } = await import("@/modules/notices/text");
const { BOARD_UNCHECKED } = await import("@/modules/notices/send");
const { usePreferencesStore } = await import("@/modules/settings/preferences");
const session = await import("@/modules/terminal/lib/useTerminalSession");
const { useAgentStore } = await import("../store/agentStore");
const { attentionByTab } = await import("../store/attention");
const { AgentNotificationsBridge } = await import("./AgentNotificationsBridge");

const SIGNAL = "hylla:agent-signal";
/** The pty the desktop gives the agent's terminal, and its pane. */
const PTY = 1;
const LEAF = 5;
/** The space the agent's tab sits in. */
const SPACE = "default";

afterEach(async () => {
  cleanup();
  act(() => {
    toast.dismiss();
  });
  for (const s of session.terminalDebugStats().sessions) {
    session.disposeSession(s.leafId);
  }
  useAgentStore.setState({ sessions: {}, notifications: [] });
  sessionStorage.clear();
  await new Promise((r) => setTimeout(r, 0));
  held.outcome = {
    desktop: "system",
    desktopError: null,
    phone: "sent",
    phoneError: null,
    boardUnchecked: false,
  };
  held.ptys = [];
  ipc.reset(desktop);
});
afterAll(settleToasts);

/** Every notice request the page handed the desktop. */
function posted(): Record<string, unknown>[] {
  return ipc
    .argsOf("hylla_notice_post")
    .map((a) => (a as { request: Record<string, unknown> }).request);
}

/** The latest notice request handed the desktop. */
function lastPosted(): Record<string, unknown> | undefined {
  const all = posted();
  return all[all.length - 1];
}

/** Every system notice the page asked the desktop to show. */
function banners(): unknown[] {
  return ipc.argsOf("hylla_system_notice");
}

/** The latest system notice asked for. */
function lastBanner(): unknown {
  const all = banners();
  return all[all.length - 1];
}

function tabs(extra: Record<string, unknown> = {}): Tab[] {
  return [
    {
      id: 2,
      kind: "terminal",
      title: "api",
      paneTree: { kind: "leaf", id: LEAF },
      activeLeafId: LEAF,
      spaceId: SPACE,
      ...extra,
    },
  ] as unknown as Tab[];
}

/**
 * A real terminal in the agent's pane, the bridge listening, and Codex
 * started in it. Returns how the desktop hands the page one more signal.
 */
async function started(
  t: Tab[],
  shown: { activeId: number; activeSpaceId: string } = {
    activeId: 9,
    activeSpaceId: SPACE,
  },
): Promise<(payload: Record<string, unknown>) => void> {
  held.ptys.push(PTY);
  await renderPane({ leafId: LEAF });
  await waitFor(() => expect(session.ptyIdForLeaf(LEAF)).toBe(PTY));
  // The terminal's own modules listen too; the bridge adds one more.
  const before = ipc.listening(SIGNAL);
  render(
    <>
      <Toaster />
      <AgentNotificationsBridge
        tabs={t}
        activeId={shown.activeId}
        activeSpaceId={shown.activeSpaceId}
        onActivate={vi.fn()}
      />
    </>,
  );
  await waitFor(() => expect(ipc.listening(SIGNAL)).toBe(before + 1));
  const signal = (payload: Record<string, unknown>) =>
    act(() => ipc.emit(SIGNAL, payload));
  signal({ id: PTY, kind: "started", agent: "codex" });
  return signal;
}

/**
 * Takes down the bridge, the terminal, the agent store and what this
 * browsing session told, for a next case.
 */
function startAfresh(): void {
  cleanup();
  for (const s of session.terminalDebugStats().sessions) {
    session.disposeSession(s.leafId);
  }
  useAgentStore.setState({ sessions: {}, notifications: [] });
  sessionStorage.clear();
}

describe("terminal attention as a notice", () => {
  it("a burst of attention marks for one waiting terminal is one notice, not one per mark", async () => {
    const signal = await started(tabs());

    // What `printf` of the hook's mark five times in a row produced in the
    // real lane app: five macOS notices and five phone pushes in 5 ms.
    for (let i = 0; i < 5; i++) signal({ id: PTY, kind: "attention" });

    expect(posted()).toHaveLength(1);
  });

  // The hook marks a tool that ran as working, and a turn that ended as
  // finished: either ends the wait, so the next one is told again.
  it("asks again once the agent worked or finished its turn", async () => {
    const cases = [
      ["working, as after a tool ran", "working"],
      ["finished", "finished"],
    ] as const;
    const told: Record<string, number> = {};
    for (const [name, between] of cases) {
      const before = posted().length;
      const signal = await started(tabs());
      signal({ id: PTY, kind: "attention" });
      signal({ id: PTY, kind: between });
      signal({ id: PTY, kind: "attention" });
      told[name] = posted().length - before;
      startAfresh();
    }

    expect(told).toEqual(Object.fromEntries(cases.map(([name]) => [name, 2])));
  });

  // A wait rebuilt from the terminal's replay as the page attached may have
  // been told by the app's earlier run: it is one bell row, however often it
  // is replayed. It stays untold, so the agent's first live ask for the same
  // wait (Claude's idle prompt after Hylla relaunched) is told, once.
  it("a replayed wait is one bell row, and the first live ask for it is told once", async () => {
    const signal = await started(tabs());
    const replay = {
      id: PTY,
      kind: "now",
      agent: "codex",
      state: "attention",
      idle: false,
      replayed: true,
    };

    signal(replay);
    signal(replay);
    await new Promise((r) => setTimeout(r, 0));
    const replayed = {
      posted: posted().length,
      banners: banners().length,
      toast: screen.queryByText("Codex needs your input"),
      bell: useAgentStore.getState().notifications.map((n) => n.kind),
      status: useAgentStore.getState().sessions[LEAF]?.status,
    };
    signal({ id: PTY, kind: "attention", idle: true });
    signal({ id: PTY, kind: "attention", idle: true });
    signal(replay);
    await new Promise((r) => setTimeout(r, 0));

    expect({
      replayed,
      live: posted().map((r) => [r.kind, r.idle]),
      // The replayed row, and the told notice's own.
      bell: useAgentStore.getState().notifications.length,
    }).toEqual({
      replayed: {
        posted: 0,
        banners: 0,
        toast: null,
        bell: ["attention"],
        status: "waiting",
      },
      live: [["attention", true]],
      bell: 2,
    });
  });

  // The desktop says where every terminal stands when the bridge asks, after
  // it listens: a standing it emitted before anyone listened, or before the
  // page reloaded, is not lost. A replayed wait is one bell row; a live wait
  // no page of this browsing session told is told; and an answer of no
  // agent never ends a session the store holds.
  it("asks the desktop where each terminal stands once it listens", async () => {
    const standing = (replayed: boolean) => ({
      id: PTY,
      kind: "now",
      agent: "codex",
      state: "attention",
      idle: false,
      replayed,
    });
    const none = { ...standing(false), agent: null, state: null };
    const cases = [
      [
        "a replayed wait",
        [standing(true)],
        false,
        { posted: 0, bell: 1, status: "waiting" },
      ],
      // A notice told lands in the bell too.
      [
        "a live wait no page told",
        [standing(false)],
        false,
        { posted: 1, bell: 1, status: "waiting" },
      ],
      [
        "no agent, for a session the store holds",
        [none],
        true,
        { posted: 0, bell: 0, status: "working" },
      ],
      ["no terminal", [], false, { posted: 0, bell: 0, status: undefined }],
    ] as const;
    const seen: Record<string, unknown> = {};
    for (const [name, standings, holds] of cases) {
      let listeningWhenAsked = -1;
      ipc.answer = (cmd, args) => {
        if (cmd !== "pty_agent_standings") return desktop(cmd, args);
        listeningWhenAsked = ipc.listening(SIGNAL);
        return standings;
      };
      held.ptys.push(PTY);
      await renderPane({ leafId: LEAF });
      await waitFor(() => expect(session.ptyIdForLeaf(LEAF)).toBe(PTY));
      if (holds) useAgentStore.getState().start(LEAF, 2, "codex");
      const before = ipc.listening(SIGNAL);
      render(
        <AgentNotificationsBridge
          tabs={tabs()}
          activeId={9}
          activeSpaceId={SPACE}
          onActivate={vi.fn()}
        />,
      );
      await waitFor(() =>
        expect(ipc.argsOf("pty_agent_standings")).toHaveLength(1),
      );
      await new Promise((r) => setTimeout(r, 0));
      seen[name] = {
        listenedFirst: listeningWhenAsked === before + 1,
        posted: posted().length,
        bell: useAgentStore.getState().notifications.length,
        status: useAgentStore.getState().sessions[LEAF]?.status,
      };
      startAfresh();
      ipc.reset(desktop);
    }

    expect(seen).toEqual(
      Object.fromEntries(
        cases.map(([name, , , want]) => [
          name,
          { listenedFirst: true, ...want },
        ]),
      ),
    );
  });

  // A live signal heard while the ask is out is newer than the answer and
  // was told itself: the answer tells nothing more and never rolls the pane
  // back. It only names the agent the live signals do not, so the agent's
  // next ask is told; a live wait no session could take is told once then.
  it("an answer older than a live signal tells nothing a live signal told", async () => {
    // Each told wait is one bell row too.
    const cases = [
      [
        "a live wait the page told",
        "agent",
        ["attention"],
        [],
        1,
        "waiting",
        1,
      ],
      ["a live wait no session took", null, ["attention"], [], 1, "waiting", 1],
      [
        "live working, then a wait",
        null,
        ["working"],
        ["attention"],
        0,
        "working",
        0,
      ],
    ] as const;
    const seen: Record<string, unknown> = {};
    for (const [name, holds, before, after] of cases) {
      let answer: (standings: unknown) => void = () => {};
      ipc.answer = (cmd, args) =>
        cmd === "pty_agent_standings"
          ? new Promise((r) => {
              answer = r;
            })
          : desktop(cmd, args);
      held.ptys.push(PTY);
      await renderPane({ leafId: LEAF });
      await waitFor(() => expect(session.ptyIdForLeaf(LEAF)).toBe(PTY));
      if (holds) useAgentStore.getState().start(LEAF, 2, holds);
      render(
        <AgentNotificationsBridge
          tabs={tabs()}
          activeId={9}
          activeSpaceId={SPACE}
          onActivate={vi.fn()}
        />,
      );
      await waitFor(() =>
        expect(ipc.argsOf("pty_agent_standings")).toHaveLength(1),
      );
      const signal = (kind: string) =>
        act(() =>
          ipc.emit(SIGNAL, { id: PTY, kind, agent: null, idle: false }),
        );

      for (const kind of before) signal(kind);
      await act(async () => {
        answer([
          {
            id: PTY,
            kind: "now",
            agent: "codex",
            state: "attention",
            idle: false,
            replayed: false,
          },
        ]);
        await new Promise((r) => setTimeout(r, 0));
      });
      const answered = {
        status: useAgentStore.getState().sessions[LEAF]?.status,
        agent: useAgentStore.getState().sessions[LEAF]?.agent,
        posted: posted().length,
        bell: useAgentStore.getState().notifications.length,
      };
      for (const kind of after) signal(kind);
      seen[name] = { answered, posted: posted().length };
      startAfresh();
      ipc.reset(desktop);
    }

    expect(seen).toEqual(
      Object.fromEntries(
        cases.map(([name, , , , answeredPosted, status, bell]) => [
          name,
          {
            answered: { status, agent: "codex", posted: answeredPosted, bell },
            posted: 1,
          },
        ]),
      ),
    );
  });

  // A reload loses the page, not what this browsing session told: a wait
  // told before it is one bell row after it, and a wait that began after
  // the agent worked or finished is told. A wait whose send failed showed
  // nothing, so it is told after the reload.
  it("a wait told before a reload is a bell row after it, and a later wait is told", async () => {
    const cases = [
      ["told, then the reload", ["attention"], false, { posted: 1, bell: 2 }],
      [
        "told, worked, then the reload",
        ["attention", "working"],
        false,
        { posted: 2, bell: 2 },
      ],
      [
        "told, finished, then the reload",
        ["attention", "finished"],
        false,
        { posted: 2, bell: 2 },
      ],
      [
        "the send failed, then the reload",
        ["attention"],
        true,
        { posted: 2, bell: 1 },
      ],
    ] as const;
    const seen: Record<string, unknown> = {};
    const bridge = () => (
      <AgentNotificationsBridge
        tabs={tabs()}
        activeId={9}
        activeSpaceId={SPACE}
        onActivate={vi.fn()}
      />
    );
    for (const [name, signals, fails] of cases) {
      if (fails) {
        ipc.answer = (cmd, args) => {
          if (cmd === "hylla_notice_post") throw new Error("the desktop broke");
          return desktop(cmd, args);
        };
      }
      held.ptys.push(PTY);
      await renderPane({ leafId: LEAF });
      await waitFor(() => expect(session.ptyIdForLeaf(LEAF)).toBe(PTY));
      const before = ipc.listening(SIGNAL);
      const page = render(bridge());
      await waitFor(() => expect(ipc.listening(SIGNAL)).toBe(before + 1));
      const signal = (kind: string, agent: string | null = null) =>
        act(() => ipc.emit(SIGNAL, { id: PTY, kind, agent, idle: false }));
      signal("started", "codex");
      for (const kind of signals) signal(kind);
      // The send settles before the reload.
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      page.unmount();
      useAgentStore.setState({ sessions: {} });
      ipc.answer = (cmd, args) =>
        cmd === "pty_agent_standings"
          ? [
              {
                id: PTY,
                kind: "now",
                agent: "codex",
                state: "attention",
                idle: false,
              },
            ]
          : desktop(cmd, args);
      render(bridge());
      await waitFor(() =>
        expect(ipc.argsOf("pty_agent_standings")).toHaveLength(2),
      );
      await new Promise((r) => setTimeout(r, 0));
      seen[name] = {
        posted: posted().filter((r) => r.kind === "attention").length,
        bell: useAgentStore
          .getState()
          .notifications.filter((n) => n.kind === "attention").length,
      };
      startAfresh();
      ipc.reset(desktop);
    }

    expect(seen).toEqual(
      Object.fromEntries(cases.map(([name, , , want]) => [name, want])),
    );
  });

  // Every tool an agent runs is a live signal: the page keeps what it told in
  // memory and touches storage only when that changes.
  it("reads storage once a page mounts, and writes it only when a told wait changes", async () => {
    const signal = await started(tabs());
    // The page's own storage class, which need not be the global `Storage`.
    const kind: Storage = Object.getPrototypeOf(sessionStorage);
    const reads = vi.spyOn(kind, "getItem");
    const writes = vi.spyOn(kind, "setItem");
    const removes = vi.spyOn(kind, "removeItem");
    // Other stores keep their own keys; only the told waits' is counted.
    const told = (calls: unknown[][]) =>
      calls.filter(([key]) => key === "hylla:agent-waits-told").length;
    const touched = () => ({
      reads: told(reads.mock.calls),
      writes: told(writes.mock.calls) + told(removes.mock.calls),
    });
    try {
      for (let i = 0; i < 5; i++) signal({ id: PTY, kind: "working" });
      const idle = touched();
      signal({ id: PTY, kind: "attention" });
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      signal({ id: PTY, kind: "working" });
      signal({ id: PTY, kind: "working" });

      expect({ idle, after: touched() }).toEqual({
        idle: { reads: 0, writes: 0 },
        after: { reads: 0, writes: 2 },
      });
    } finally {
      reads.mockRestore();
      writes.mockRestore();
      removes.mockRestore();
    }
  });

  it("in a private tab carries the fixed words and is marked private", async () => {
    const signal = await started(tabs({ private: true, title: "private" }));

    signal({ id: PTY, kind: "attention" });

    expect(posted()[0]).toMatchObject({
      kind: "attention",
      title: PRIVATE_TITLE.attention,
      body: "",
      private: true,
      target: { kind: "terminal", tabId: 2, leafId: LEAF, session: PTY },
    });
  });

  // The desktop skips the phone for an idle prompt a board question from the
  // same terminal already covered, so the page must say which wait it is.
  it("tells the desktop whether the wait is the agent's idle prompt", async () => {
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention", idle: true });
    signal({ id: PTY, kind: "working", idle: false });
    signal({ id: PTY, kind: "attention", idle: false });

    expect(posted().map((r) => [r.kind, r.idle])).toEqual([
      ["attention", true],
      ["attention", false],
    ]);
  });

  it("says the window's focus as the desktop last reported it", async () => {
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });
    act(() => ipc.emit("tauri://focus", null));
    signal({ id: PTY, kind: "working" });
    signal({ id: PTY, kind: "attention" });

    expect(posted().map((r) => r.windowFocused)).toEqual([false, true]);
  });

  // A switch to an empty space leaves the old space's tab as the active one,
  // and a split shows its other panes beside the focused one: the person sees
  // neither wait.
  it("a waiting terminal is looked at only in the space he is in and its focused pane", async () => {
    const split = tabs({
      paneTree: {
        kind: "split",
        id: 4,
        dir: "row",
        children: [
          { kind: "leaf", id: LEAF },
          { kind: "leaf", id: 6 },
        ],
      },
      activeLeafId: 6,
    });
    const cases = [
      ["its pane, in his space", tabs(), SPACE, true],
      ["its pane, in another space", tabs(), "b", false],
      ["a split's other pane, in his space", split, SPACE, false],
    ] as const;
    const looking: Record<string, unknown> = {};
    for (const [name, t, activeSpaceId] of cases) {
      const signal = await started(t, { activeId: 2, activeSpaceId });
      signal({ id: PTY, kind: "attention" });
      looking[name] = lastPosted()?.looking;
      startAfresh();
    }

    expect(looking).toEqual(
      Object.fromEntries(cases.map(([name, , , want]) => [name, want])),
    );
  });

  it("shows the agent's own toast when the desktop keeps it in the app", async () => {
    held.outcome = { ...held.outcome, desktop: "in_app" };
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });

    expect(await screen.findByText("Codex needs your input")).toBeTruthy();
  });

  // The desktop could not read the board and pushed anyway: one plain line,
  // never the technical reason.
  it("says plainly when the phone was told without checking the board", async () => {
    held.outcome = { ...held.outcome, boardUnchecked: true };
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention", idle: true });

    const said = await screen.findByText(BOARD_UNCHECKED);
    expect(
      said.closest("[data-sonner-toast]")?.querySelector("[data-description]"),
    ).toBeNull();
  });
});

/** The bridge listening, with a real terminal in the agent's pane or not. */
async function listening(
  t: Tab[],
  { pane }: { pane: boolean },
): Promise<(payload: Record<string, unknown>) => void> {
  if (pane) await bindPane();
  const before = ipc.listening(SIGNAL);
  render(
    <AgentNotificationsBridge
      tabs={t}
      activeId={9}
      activeSpaceId={SPACE}
      onActivate={vi.fn()}
    />,
  );
  await waitFor(() => expect(ipc.listening(SIGNAL)).toBe(before + 1));
  return (payload) => act(() => ipc.emit(SIGNAL, payload));
}

/**
 * The agent's pane on the phone: a mirror of the desktop's terminal, since no
 * phone owns a terminal.
 */
async function bindPane(): Promise<void> {
  const mirror = new DesktopMirror(ipc, desktop);
  const connection = await mirror.connection();
  await renderPane({ leafId: LEAF, remote: { connection, sessionId: PTY } });
  await waitFor(() => expect(session.ptyIdForLeaf(LEAF)).toBe(PTY));
}

/** What the phone's Terminals item and its rows count, by tab. */
function waitingByTab(): [number, number][] {
  return [...attentionByTab(useAgentStore.getState())];
}

/** Where the desktop says the agent in `PTY` stands now. */
function now(agent: string | null, state: string | null, idle = false) {
  return { id: PTY, kind: "now", agent, state, idle };
}

describe("a desktop agent's wait on the phone", () => {
  beforeEach(() => vi.stubEnv("MODE", "mobile"));
  afterEach(() => vi.unstubAllEnvs());

  // The phone listens after the agent began, as after a relaunch or a link
  // that dropped: it is told where the agent stands, and the live signals
  // that follow are no longer dropped for a start it never heard.
  it("takes up a wait it was away for, follows it as it clears, and sends no notice of its own", async () => {
    const signal = await listening(tabs(), { pane: true });

    signal(now("claude", "attention"));
    const waited = waitingByTab();
    signal({ id: PTY, kind: "working", agent: null, idle: false });
    const cleared = waitingByTab();
    signal({ id: PTY, kind: "attention", agent: null, idle: true });
    const again = waitingByTab();
    signal(now(null, null));
    await new Promise((r) => setTimeout(r, 0));

    expect({
      waited,
      cleared,
      again,
      gone: waitingByTab(),
      sessions: useAgentStore.getState().sessions,
      posted: posted(),
      banners: banners(),
    }).toEqual({
      waited: [[2, 1]],
      cleared: [],
      again: [[2, 1]],
      gone: [],
      sessions: {},
      posted: [],
      banners: [],
    });
  });

  it("takes up a live wait whose start it never heard", async () => {
    const signal = await listening(tabs(), { pane: true });

    signal(now("claude", "working"));
    signal({ id: PTY, kind: "attention", agent: null, idle: false });

    expect(waitingByTab()).toEqual([[2, 1]]);
  });

  // The phone's link refuses the desktop's list of standings, so the phone
  // never asks for it.
  it("never asks the desktop where every terminal stands", async () => {
    await listening(tabs(), { pane: true });
    await new Promise((r) => setTimeout(r, 0));

    expect(ipc.argsOf("pty_agent_standings")).toEqual([]);
  });

  // The agent store is shared: a session let go of there while the desktop's
  // agent runs on is taken up again by the next live signal, never dropped.
  it("takes up a live wait for an agent whose session the store let go of", async () => {
    const signal = await listening(tabs(), { pane: true });

    signal(now("claude", "working"));
    act(() => useAgentStore.getState().finish(LEAF));
    const letGo = { ...useAgentStore.getState().sessions };
    signal({ id: PTY, kind: "attention", agent: null, idle: false });

    expect({
      letGo,
      waiting: waitingByTab(),
      session: useAgentStore.getState().sessions[LEAF],
    }).toEqual({
      letGo: {},
      waiting: [[2, 1]],
      session: expect.objectContaining({
        agent: "claude",
        status: "waiting",
        tabId: 2,
      }),
    });
  });

  // After a relaunch the phone's tabs come back before any of their panes is
  // drawn: a tab mirroring the waiting terminal counts at once, and one that
  // arrives after the desktop spoke counts too.
  it("counts a wait in a restored tab whose pane is not drawn yet", async () => {
    const restored = tabs({ remote: { sessionId: PTY } });
    const signal = await listening(restored, { pane: false });
    signal(now("claude", "attention"));
    const shown = waitingByTab();
    cleanup();
    useAgentStore.setState({ sessions: {} });

    const before = ipc.listening(SIGNAL);
    const bridge = (t: Tab[]) => (
      <AgentNotificationsBridge
        tabs={t}
        activeId={9}
        activeSpaceId={SPACE}
        onActivate={vi.fn()}
      />
    );
    const { rerender } = render(bridge([]));
    await waitFor(() => expect(ipc.listening(SIGNAL)).toBe(before + 1));
    act(() => ipc.emit(SIGNAL, now("claude", "attention")));
    const beforeTabs = waitingByTab();
    rerender(bridge(restored));

    expect({ shown, beforeTabs, after: waitingByTab() }).toEqual({
      shown: [[2, 1]],
      beforeTabs: [],
      after: [[2, 1]],
    });
  });

  // The phone's terminal list opens a desktop terminal after the desktop
  // said where its agent stands: the pane takes it up once it is bound.
  it("keeps a wait for a terminal no pane shows yet until one is bound to it", async () => {
    const signal = await listening(tabs(), { pane: false });

    signal(now("claude", "attention", true));
    const before = waitingByTab();
    await bindPane();

    await waitFor(() => expect(waitingByTab()).toEqual([[2, 1]]));
    expect(before).toEqual([]);
    expect(useAgentStore.getState().sessions[LEAF]).toMatchObject({
      agent: "claude",
      status: "waiting",
      tabId: 2,
    });
  });
});

describe("the existing 'Coding agent notifications' switch", () => {
  afterEach(() => usePreferencesStore.setState({ agentNotifications: true }));

  // Someone who turned agent alerts off before Notices existed did not ask
  // for a terminal's wait to reach the desktop or the phone.
  it("turned off still silences a terminal waiting for the person", async () => {
    usePreferencesStore.setState({ agentNotifications: false });
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });
    signal({ id: PTY, kind: "finished" });
    await new Promise((r) => setTimeout(r, 0));

    expect(posted()).toEqual([]);
    expect(banners()).toEqual([]);
  });
});

describe("an agent's finished turn as a system banner", () => {
  it("names the agent and the tab, except for a private tab, and opens its terminal", async () => {
    const target = { kind: "terminal", tabId: 2, leafId: LEAF, session: PTY };
    let signal = await started(tabs());
    signal({ id: PTY, kind: "finished" });
    await waitFor(() =>
      expect(lastBanner()).toEqual({
        title: "Codex finished",
        body: "api",
        target,
      }),
    );
    startAfresh();

    signal = await started(tabs({ private: true, title: "prod-db" }));
    signal({ id: PTY, kind: "finished" });
    await waitFor(() => expect(banners()).toHaveLength(2));
    expect(lastBanner()).toEqual({
      title: PRIVATE_TITLE.agent_finished,
      body: "",
      target,
    });
    expect(JSON.stringify(lastBanner())).not.toMatch(/Codex|prod-db/);
  });
});
