// @vitest-environment jsdom

/**
 * The desktop's notices through the real bridge, the real send, the real
 * board reader, the real question link, the real terminal sessions and a real
 * toaster. Only the desktop is stood in, across Tauri's IPC.
 */

import { settleToasts } from "@/components/ui/sonner.test-support";
import {
  answerBoardRead,
  TEST_BOARD_SYNC,
  wholeChanges,
} from "@/lib/boardSync.test-support";
import type { KanbanBoard, KanbanQuestion } from "@/lib/hylla/types";
import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import type { Tab } from "@/modules/tabs";
import {
  DesktopIpc,
  type IpcAnswer,
  installTerminalHost,
  layOutCells,
  renderPane,
} from "@/modules/terminal/terminalBoundary.test-support";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { Toaster, toast } from "sonner";
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";
import type { NoticeRequest } from "./api";

vi.mock(
  "@xterm/addon-webgl",
  () => import("@/modules/terminal/terminalBoundary.test-support"),
);

/** What the desktop holds and answers; each test sets what it needs. */
const held = {
  pollMs: 0,
  /** Reads of the Notices setting that fail before one lands. */
  settingFailures: 0,
  /** Board reads that fail before one lands. */
  boardFailures: 0,
  board: { columns: [], runs: [], cards: [], free_cards: [] } as KanbanBoard,
  mark: 0,
  /** The pty each next terminal the page opens is given. */
  ptys: [] as number[],
  /** The desktop's live sessions and their shells, or why it cannot say. */
  sessions: [] as DesktopSessionInfo[] | Error,
};
/** One desktop session as the desktop lists it. */
const listed = (id: number, shell_pid: number): DesktopSessionInfo => ({
  id,
  cols: 80,
  rows: 24,
  shell_pid,
});
const posted: NoticeRequest[] = [];

const desktop: IpcAnswer = (cmd, raw) => {
  const args = (raw ?? {}) as Record<string, unknown>;
  switch (cmd) {
    case "hylla_notices_get":
      if (held.settingFailures > 0) {
        held.settingFailures -= 1;
        throw new Error("settings.db is locked");
      }
      return {
        notices: held.pollMs > 0 ? { question_poll_ms: held.pollMs } : null,
        shipped: null,
      };
    case "hylla_notice_post":
      posted.push(args.request as NoticeRequest);
      return { desktop: "in_app", phone: "by_board", phoneError: null };
    case "hylla_kanban_board_mark":
      return { mark: String(held.mark) };
    case "hylla_kanban_board_since":
      if (held.boardFailures > 0) {
        held.boardFailures -= 1;
        throw new Error("the board is not ready");
      }
      return wholeChanges(held.board);
    case "hylla_board_sync_settings":
      return TEST_BOARD_SYNC;
    case "hylla_kanban_card":
      return answerBoardRead(cmd, args, held.board);
    case "remote_sessions":
      if (held.sessions instanceof Error) throw held.sessions;
      return held.sessions;
    case "pty_open": {
      const id = held.ptys.shift();
      if (id === undefined) throw new Error("no pty was expected");
      return id;
    }
  }
  // The terminal's own plumbing (fonts, resize, focus), none of it judged here.
  return null;
};

// Installed before the modules load: the terminal sessions and the window's
// focus subscribe as they import.
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();
layOutCells({ width: 8, height: 20 });

const { NOTICE_LOST_EVENT, NOTICE_OPEN_EVENT } = await import("./api");
const { NoticesBridge } = await import("./NoticesBridge");
const open = await import("./open");
const {
  activateTerminal,
  loadNoticeBoard,
  NOTICE_FROM_EARLIER,
  NOTICE_TOO_OLD,
  openTappedTerminal,
  STAYED,
  TERMINAL_GONE,
  TERMINAL_RESTARTED,
} = open;
const { PRIVATE_TITLE, SHIPPED_QUESTION_POLL_MS } = await import("./text");
const { pendingQuestion, settleQuestion } = await import("@/lib/questionLink");
const { commandEnded, commandStarted } = await import(
  "@/modules/terminal/lib/commandClock"
);
const { listDesktopSessions } = await import(
  "@/modules/sidebar/lib/desktopSession"
);
const session = await import("@/modules/terminal/lib/useTerminalSession");
const { useAgentStore } = await import("@/modules/agents/store/agentStore");

afterEach(async () => {
  cleanup();
  vi.useRealTimers();
  act(() => {
    toast.dismiss();
  });
  for (const s of session.terminalDebugStats().sessions) {
    session.disposeSession(s.leafId);
  }
  const asked = pendingQuestion();
  if (asked) settleQuestion(asked);
  useAgentStore.setState({ notifications: [] });
  await new Promise((r) => setTimeout(r, 0));
  posted.length = 0;
  held.pollMs = 0;
  held.settingFailures = 0;
  held.boardFailures = 0;
  held.ptys = [];
  held.sessions = [];
  ipc.reset(desktop);
});
afterAll(settleToasts);

function boardWith(questions: KanbanQuestion[]): KanbanBoard {
  return {
    columns: [],
    runs: [],
    free_cards: [],
    cards: [
      {
        id: "c",
        run_id: "r",
        step_key: "s",
        column: "x",
        author: "runtime",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: 1,
        comments: [],
        questions,
        outcomes: [],
      },
    ],
  };
}

/** The board changes, as a write on the desktop moves its mark. */
function write(board: KanbanBoard): void {
  held.board = board;
  held.mark += 1;
}

const Q1: KanbanQuestion = {
  id: "hylla.work@main/question/q1",
  author: "orchestrator",
  title: "Which lane?",
  body: "",
  caused_by: null,
  answers: [],
};

const TERMINAL = {
  id: 42,
  kind: "terminal",
  title: "api",
  paneTree: { kind: "leaf", id: 43 },
  activeLeafId: 43,
} as unknown as Tab;

/** A real terminal in `leafId`, its shell given `pty` by the desktop. */
async function terminalAt(leafId: number, pty: number): Promise<void> {
  held.ptys.push(pty);
  await renderPane({ leafId });
  await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(pty));
}

function mount(opts: {
  tabs?: Tab[];
  activeId?: number;
  activeSpaceId?: string;
  onActivate?: (tabId: number, leafId: number) => void;
}) {
  const shown: number[] = [];
  render(
    <>
      <Toaster />
      <NoticesBridge
        tabs={opts.tabs ?? []}
        activeId={opts.activeId ?? 1}
        activeSpaceId={opts.activeSpaceId ?? "default"}
        onActivate={opts.onActivate ?? (() => {})}
        onShowTab={(tabId) => shown.push(tabId)}
        loadBoard={loadNoticeBoard}
      />
    </>,
  );
  return { shown };
}

/** The desktop telling this window a notice was clicked. */
async function click(payload: unknown): Promise<void> {
  await waitFor(() => expect(ipc.listening(NOTICE_OPEN_EVENT)).toBe(1));
  act(() => ipc.emit(NOTICE_OPEN_EVENT, payload));
}

/** A toast on screen, by its title. */
function toastSaying(title: string): HTMLElement | null {
  return (
    screen.queryByText(title)?.closest<HTMLElement>("[data-sonner-toast]") ??
    null
  );
}

/** The way back a notice offers, pressed. */
function pressBack(): void {
  const way = toastSaying("Opened from a notice.");
  const back = way?.querySelector<HTMLElement>("[data-button]");
  if (!back) throw new Error("no way back was offered");
  fireEvent.click(back);
}

describe("a clicked notice", () => {
  it("for a terminal that was closed does not switch to a tab that is gone, and says so", async () => {
    const went: [number, number][] = [];
    mount({ onActivate: (t, l) => went.push([t, l]) });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(await screen.findByText(TERMINAL_GONE)).toBeTruthy();
    expect(went).toEqual([]);
    expect(toastSaying("Opened from a notice.")).toBeNull();
  });

  it("for an open terminal goes there and offers the way back", async () => {
    await terminalAt(43, 7);
    const went: [number, number][] = [];
    const { shown } = mount({
      tabs: [TERMINAL],
      onActivate: (t, l) => went.push([t, l]),
    });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });
    await screen.findByText("Opened from a notice.");
    pressBack();

    expect({ went, shown }).toEqual({ went: [[42, 43]], shown: [1] });
  });

  // WCAG 2.2.1: the only way back must not time out under the person.
  it("keeps the way back until the person closes it", async () => {
    await terminalAt(43, 7);
    mount({ tabs: [TERMINAL] });
    // Before the toast is drawn, so its own timer is one these clocks move.
    vi.useFakeTimers({ shouldAdvanceTime: true });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });
    const way = await screen.findByText("Opened from a notice.");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10 * 60_000);
    });

    const shown = way.closest("[data-sonner-toast]");
    expect({
      still: shown?.isConnected,
      closable: shown?.querySelector("[data-close-button]") !== null,
    }).toEqual({ still: true, closable: true });
  });

  // A page reload numbers tabs and panes afresh, so a notice posted before it
  // can name the ids of a different terminal. The session is what survives.
  it("posted before a reload opens its own terminal, never one that now has its ids", async () => {
    const restored = {
      ...TERMINAL,
      id: 50,
      paneTree: { kind: "leaf", id: 51 },
      activeLeafId: 51,
    } as unknown as Tab;
    await terminalAt(43, 9);
    await terminalAt(51, 7);
    const went: [number, number][] = [];
    mount({
      tabs: [TERMINAL, restored],
      onActivate: (t, l) => went.push([t, l]),
    });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    await waitFor(() => expect(went).toEqual([[50, 51]]));
  });

  it("whose session closed does not open another terminal that has its ids", async () => {
    await terminalAt(43, 9);
    const went: [number, number][] = [];
    mount({ tabs: [TERMINAL], onActivate: (t, l) => went.push([t, l]) });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(await screen.findByText(TERMINAL_GONE)).toBeTruthy();
    expect(went).toEqual([]);
  });

  it("with nothing left to open says why and leaves the person where they are", async () => {
    const went: [number, number][] = [];
    mount({ tabs: [TERMINAL], onActivate: (t, l) => went.push([t, l]) });
    await waitFor(() => expect(ipc.listening(NOTICE_LOST_EVENT)).toBe(1));

    act(() => ipc.emit(NOTICE_LOST_EVENT, "earlier_launch"));
    const earlier = await screen.findByText(NOTICE_FROM_EARLIER);
    act(() => ipc.emit(NOTICE_LOST_EVENT, "too_old"));
    const old = await screen.findByText(NOTICE_TOO_OLD);

    const says = (title: HTMLElement) =>
      title.closest("[data-sonner-toast]")?.querySelector("[data-description]")
        ?.textContent;
    expect({ earlier: says(earlier), old: says(old), went }).toEqual({
      earlier: STAYED,
      old: STAYED,
      went: [],
    });
  });

  // The board reads itself fresh for a linked question and says there when it
  // is gone (`KanbanPage`), so a read here first would be the same read twice.
  it("for a question asks the board to open it, with no read of its own, and offers the way back", async () => {
    const { shown } = mount({});

    await click({ kind: "question", questionId: Q1.id });
    await screen.findByText("Opened from a notice.");
    pressBack();

    expect({
      asked: pendingQuestion()?.id,
      boardReads: ipc.commands().filter((c) => c.startsWith("hylla_kanban")),
      shown,
    }).toEqual({ asked: Q1.id, boardReads: [], shown: [1] });
  });
});

describe("a long command in a private tab", () => {
  it("sends only the fixed words, and names the command only inside the app", async () => {
    mount({ tabs: [{ ...TERMINAL, private: true } as Tab] });

    act(() => {
      commandStarted(43, "ssh prod-db", 0);
      commandEnded(43, 0, 120_000);
    });

    await waitFor(() => expect(posted).toHaveLength(1));
    const inApp = await screen.findByText("ssh finished");
    expect({
      request: posted[0],
      leaks: /ssh|prod|api/.test(JSON.stringify(posted[0])),
      toast: inApp
        .closest("[data-sonner-toast]")
        ?.querySelector("[data-description]")?.textContent,
      bell: useAgentStore.getState().notifications.map((n) => n.title),
    }).toEqual({
      request: expect.objectContaining({
        kind: "long_command",
        title: PRIVATE_TITLE.long_command,
        body: "",
        private: true,
      }),
      leaks: false,
      toast: "2 min · api",
      bell: ["ssh"],
    });
  });
});

/** The active tab's id in every case of the looking tables. */
const SHOWN_TAB = 42;

describe("whether the person is looking", () => {
  /** What the desktop was told, case by case, for `cases` named in order. */
  async function lookingIn<C extends readonly [string, ...unknown[]]>(
    cases: readonly C[],
    each: (c: C) => void,
  ): Promise<Record<string, unknown>> {
    const said: Record<string, unknown> = {};
    for (const c of cases) {
      each(c);
      await waitFor(() => expect(posted).toHaveLength(1));
      said[c[0]] = posted[0].looking;
      cleanup();
      posted.length = 0;
    }
    return said;
  }

  // A switch to an empty space leaves the old space's board as the active
  // tab; the person no longer sees it.
  it("at a board tab only in the space he is in", async () => {
    const cases = [
      ["in his space", "default", true],
      ["in another space", "b", false],
    ] as const;
    held.pollMs = 5;

    const said = await lookingIn(cases, ([, spaceId]) => {
      held.boardFailures = 1;
      write(boardWith([Q1]));
      mount({
        tabs: [
          { id: SHOWN_TAB, kind: "kanban", title: "Board", spaceId } as Tab,
        ],
        activeId: SHOWN_TAB,
        activeSpaceId: "default",
      });
    });

    expect(said).toEqual(
      Object.fromEntries(cases.map(([name, , want]) => [name, want])),
    );
  });

  // A split shows its other panes beside the focused one; a command that
  // ended in one of them waits unseen.
  it("at a long command only in his space and the tab's focused pane", async () => {
    const split = (activeLeafId: number, spaceId: string) =>
      ({
        ...TERMINAL,
        spaceId,
        paneTree: {
          kind: "split",
          id: 40,
          dir: "row",
          children: [
            { kind: "leaf", id: 43 },
            { kind: "leaf", id: 44 },
          ],
        },
        activeLeafId,
      }) as unknown as Tab;
    const cases = [
      ["its pane, focused, in his space", split(43, "default"), true],
      ["its pane, focused, in another space", split(43, "b"), false],
      ["the split's other pane, in his space", split(44, "default"), false],
    ] as const;

    const said = await lookingIn(cases, ([, tab]) => {
      mount({ tabs: [tab], activeId: SHOWN_TAB, activeSpaceId: "default" });
      act(() => {
        commandStarted(43, "cargo build", 0);
        commandEnded(43, 0, 120_000);
      });
    });

    expect(said).toEqual(
      Object.fromEntries(cases.map(([name, , want]) => [name, want])),
    );
  });
});

describe("a tapped phone push", () => {
  /** The phone's workbench, as the App hands it to `openTappedTerminal`. */
  function workbench() {
    const did: string[] = [];
    return {
      did,
      deps: {
        tabs: [],
        list: listDesktopSessions,
        show: (tabId: number) => did.push(`show ${tabId}`),
        attach: (sessionId: number) => did.push(`attach ${sessionId}`),
        back: () => did.push("back"),
      },
    };
  }

  // WCAG 2.2.1, the same rule as the desktop's: the only way back must not
  // time out under the person.
  it("opens the terminal and keeps the way back until the person closes it", async () => {
    render(<Toaster />);
    held.sessions = [listed(9, 900)];
    const { did, deps } = workbench();
    // Before the toast is drawn, so its own timer is one these clocks move.
    vi.useFakeTimers({ shouldAdvanceTime: true });

    await act(() => openTappedTerminal(9, 900, deps));
    const way = await screen.findByText("Opened from a notice.");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10 * 60_000);
    });
    vi.useRealTimers();
    pressBack();

    expect({
      still: way.isConnected,
      closable:
        way
          .closest("[data-sonner-toast]")
          ?.querySelector("[data-close-button]") !== null,
      did,
    }).toEqual({ still: true, closable: true, did: ["attach 9", "back"] });
  });

  // A question tapped earlier this launch keeps the launch mirror off the
  // card; a terminal the person then taps still opens, with its way back.
  it("for a terminal still opens it after a question was tapped this launch", async () => {
    const { requestQuestion } = await import("@/lib/questionLink");
    const { requestTerminal, useOpenLinkedTerminal } = await import(
      "@/lib/terminalLink"
    );
    const { setLinkStatus } = await import("@/lib/remote/linkStatus");
    held.sessions = [listed(9, 900)];
    const { did, deps } = workbench();
    function Taps() {
      useOpenLinkedTerminal(true, ({ id, pid }) =>
        openTappedTerminal(id, pid, deps),
      );
      return null;
    }
    render(
      <>
        <Toaster />
        <Taps />
      </>,
    );
    act(() => {
      setLinkStatus("live");
      requestQuestion(Q1.id);
    });
    const asked = pendingQuestion();
    if (asked) settleQuestion(asked);

    act(() => requestTerminal(9, 900));
    await screen.findByText("Opened from a notice.");
    pressBack();

    expect(did).toEqual(["attach 9", "back"]);
  });

  it("for a terminal the desktop closed or restarted stays put and says so", async () => {
    render(<Toaster />);
    const said: (string | null | undefined)[] = [];
    const { did, deps } = workbench();
    for (const [sessions, why] of [
      [[], TERMINAL_GONE],
      [[listed(9, 901)], TERMINAL_RESTARTED],
    ] as const) {
      held.sessions = [...sessions];
      await act(() => openTappedTerminal(9, 900, deps));
      said.push(
        (await screen.findByText(why))
          .closest("[data-sonner-toast]")
          ?.querySelector("[data-description]")?.textContent,
      );
    }
    expect({
      said,
      did,
      back: screen.queryByText("Opened from a notice."),
    }).toEqual({ said: [STAYED, STAYED], did: [], back: null });
  });

  it("when the desktop cannot be reached says why and stays put", async () => {
    render(<Toaster />);
    held.sessions = new Error("link down");
    const { did, deps } = workbench();

    await act(() => openTappedTerminal(9, 900, deps));

    const title = await screen.findByText("Could not reach your computer.");
    expect({
      why: title
        .closest("[data-sonner-toast]")
        ?.querySelector("[data-description]")?.textContent,
      did,
    }).toEqual({ why: `link down ${STAYED}`, did: [] });
  });

  // The computer did answer, so "could not reach" would be false; what it
  // sent is for a developer, never for the screen.
  it("when the computer answers with something that is not a list, says so plainly and stays put", async () => {
    render(<Toaster />);
    held.sessions = { not: "a list" } as unknown as DesktopSessionInfo[];
    const { did, deps } = workbench();
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});

    await act(() => openTappedTerminal(9, 900, deps));

    const title = await screen.findByText(
      "Your computer sent a terminal list this device cannot read.",
    );
    const toastEl = title.closest("[data-sonner-toast]");
    logged.mockRestore();
    expect({
      why: toastEl?.querySelector("[data-description]")?.textContent,
      unreachable: screen.queryByText("Could not reach your computer."),
      developerText: /remote_sessions|not a list/.test(
        toastEl?.textContent ?? "",
      ),
      did,
    }).toEqual({
      why: STAYED,
      unreachable: null,
      developerText: false,
      did: [],
    });
  });
});

describe("going to a terminal from a bell row, a toast or a shortcut", () => {
  /** How the workbench moves, recorded as the App's own handlers would act. */
  function nav() {
    const did: string[] = [];
    return {
      did,
      activeSpace: () => "a",
      setSpace: (s: string) => did.push(`space ${s}`),
      setActiveId: (t: number) => did.push(`tab ${t}`),
      focusPane: (t: number, l: number) => did.push(`pane ${t}/${l}`),
    };
  }

  it("stays put and says so when the tab or its pane was closed", async () => {
    render(<Toaster />);
    const moved: string[][] = [];
    for (const [tabs, leaf] of [
      [[], 43],
      [[TERMINAL], 99],
    ] as [Tab[], number][]) {
      const n = nav();
      let went = true;
      act(() => {
        went = activateTerminal(tabs, 42, leaf, n);
      });
      expect(went).toBe(false);
      moved.push(n.did);
    }
    expect(moved).toEqual([[], []]);
    expect(await screen.findAllByText(TERMINAL_GONE)).not.toHaveLength(0);
  });

  it("switches to the terminal's space, then its tab and pane", () => {
    render(<Toaster />);
    const n = nav();
    const tab = { ...TERMINAL, spaceId: "b" } as unknown as Tab;
    expect(activateTerminal([tab], 42, 43, n)).toBe(true);
    expect(n.did).toEqual(["space b", "tab 42", "pane 42/43"]);
    expect(screen.queryByText(TERMINAL_GONE)).toBeNull();
  });
});

describe("the question poller", () => {
  it("takes a question answered anywhere out of the bell at its next read", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Which lane?",
      questionId: Q1.id,
    });
    held.pollMs = 5;
    write(
      boardWith([
        { ...Q1, answers: [{ id: "a1", author: "developer", body: "two" }] },
      ]),
    );
    mount({});

    await waitFor(() =>
      expect(useAgentStore.getState().notifications).toEqual([]),
    );
  });

  it("announces a question asked while the first board read was failing", async () => {
    held.pollMs = 5;
    held.boardFailures = 1;
    write(boardWith([Q1]));
    mount({});

    await waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({
      kind: "question",
      target: { kind: "question", questionId: Q1.id },
    });
  });

  it("keeps looking at the shipped cadence when the first read of the setting fails", async () => {
    vi.useFakeTimers();
    held.pollMs = 5;
    held.settingFailures = 1;
    write(boardWith([]));
    const gets = () =>
      ipc.commands().filter((c) => c === "hylla_notices_get").length;
    mount({});

    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(gets()).toBe(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SHIPPED_QUESTION_POLL_MS - 1);
    });
    expect(gets()).toBe(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(gets()).toBe(2);
    // Read again, the declared cadence takes over.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5);
    });
    expect(gets()).toBe(3);
  });

  it("says a linked question by its link's label, in the notice, the toast and the bell", async () => {
    held.pollMs = 5;
    held.boardFailures = 1;
    write(
      boardWith([{ ...Q1, title: "Same rule as [the other card](./ref/c1)?" }]),
    );
    mount({});

    await waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0].body).toBe("Same rule as the other card?");
    expect(useAgentStore.getState().notifications[0]?.title).toBe(
      "Same rule as the other card?",
    );
    expect(
      await screen.findByText("Same rule as the other card?"),
    ).toBeTruthy();
  });

  it("does not announce what was already open when the first read worked", async () => {
    held.pollMs = 5;
    write(boardWith([Q1]));
    const marks = () =>
      ipc.commands().filter((c) => c === "hylla_kanban_board_mark").length;
    mount({});

    await waitFor(() => expect(marks()).toBeGreaterThan(3));
    expect(posted).toEqual([]);
  });
});
