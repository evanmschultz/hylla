// @vitest-environment jsdom

import type { KanbanBoard, KanbanQuestion } from "@/lib/hylla/types";
import type { Tab } from "@/modules/tabs";
import type { FinishedCommand } from "@/modules/terminal";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => {
  const handlers = new Map<string, (e: { payload: unknown }) => void>();
  return {
    handlers,
    listen: vi.fn(
      async (name: string, h: (e: { payload: unknown }) => void) => {
        handlers.set(name, h);
        return () => handlers.delete(name);
      },
    ),
  };
});
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

const toast = vi.hoisted(() => {
  const fn = vi.fn() as ReturnType<typeof vi.fn> & {
    error: ReturnType<typeof vi.fn>;
  };
  fn.error = vi.fn();
  return fn;
});
vi.mock("sonner", () => ({ toast }));

const link = vi.hoisted(() => ({ requestQuestion: vi.fn() }));
vi.mock("@/lib/questionLink", () => link);

const clock = vi.hoisted(() => ({
  finished: null as ((c: FinishedCommand) => void) | null,
}));
/** Which leaf holds each desktop session (pty) on this page. */
const ptys = vi.hoisted(() => new Map<number, number>());
vi.mock("@/modules/agents/lib/useWindowFocus", () => ({
  useWindowFocus: () => true,
}));
vi.mock("@/modules/terminal", () => ({
  hasLeaf: (tree: { id?: number } | undefined, leaf: number) =>
    tree?.id === leaf,
  leafIdForPty: (pty: number) => ptys.get(pty) ?? null,
  onCommandFinished: (f: (c: FinishedCommand) => void) => {
    clock.finished = f;
    return () => {
      clock.finished = null;
    };
  },
  ptyIdForLeaf: () => 4,
}));

const sent = vi.hoisted(() => ({ sendNotice: vi.fn(async () => null) }));
vi.mock("./send", () => sent);

const settings = vi.hoisted(() => ({ pollMs: 0, failures: 0, gets: 0 }));
vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  noticesGet: vi.fn(async () => {
    settings.gets += 1;
    if (settings.failures > 0) {
      settings.failures -= 1;
      throw new Error("settings.db is locked");
    }
    return {
      notices:
        settings.pollMs > 0 ? { question_poll_ms: settings.pollMs } : null,
      shipped: null,
    };
  }),
}));

import { NOTICE_LOST_EVENT, NOTICE_OPEN_EVENT } from "./api";
import { NoticesBridge } from "./NoticesBridge";
import {
  activateTerminal,
  NOTICE_FROM_EARLIER,
  NOTICE_TOO_OLD,
  openTappedTerminal,
  STAYED,
  TERMINAL_GONE,
  TERMINAL_RESTARTED,
} from "./open";
import { PRIVATE_TITLE, SHIPPED_QUESTION_POLL_MS } from "./text";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  tauri.handlers.clear();
  toast.mockClear();
  toast.error.mockClear();
  link.requestQuestion.mockClear();
  sent.sendNotice.mockClear();
  settings.pollMs = 0;
  settings.failures = 0;
  settings.gets = 0;
  ptys.clear();
});

const EMPTY: KanbanBoard = { columns: [], runs: [], cards: [], free_cards: [] };

function boardWith(questions: KanbanQuestion[]): KanbanBoard {
  return {
    ...EMPTY,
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

function mount(opts: {
  tabs?: Tab[];
  onActivate?: (tabId: number, leafId: number) => void;
  loadBoard?: () => Promise<KanbanBoard>;
}) {
  const onShowTab = vi.fn();
  render(
    <NoticesBridge
      tabs={opts.tabs ?? []}
      activeId={1}
      onActivate={opts.onActivate ?? vi.fn()}
      onShowTab={onShowTab}
      loadBoard={opts.loadBoard ?? (async () => EMPTY)}
    />,
  );
  return { onShowTab };
}

async function click(payload: unknown): Promise<void> {
  await vi.waitFor(() =>
    expect(tauri.handlers.has(NOTICE_OPEN_EVENT)).toBe(true),
  );
  tauri.handlers.get(NOTICE_OPEN_EVENT)?.({ payload });
}

describe("a clicked notice", () => {
  it("for a terminal that was closed does not switch to a tab that is gone, and says so", async () => {
    const onActivate = vi.fn();
    mount({ onActivate });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(onActivate).not.toHaveBeenCalled();
    expect(toast.error).toHaveBeenCalledWith(TERMINAL_GONE, expect.anything());
    expect(toast).not.toHaveBeenCalledWith(
      "Opened from a notice.",
      expect.anything(),
    );
  });

  it("for an open terminal goes there and offers the way back", async () => {
    ptys.set(7, 43);
    const onActivate = vi.fn();
    const { onShowTab } = mount({ tabs: [TERMINAL], onActivate });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(onActivate).toHaveBeenCalledWith(42, 43);
    expect(toast).toHaveBeenCalledWith(
      "Opened from a notice.",
      expect.anything(),
    );
    toast.mock.calls[0][1].action.onClick();
    expect(onShowTab).toHaveBeenCalledWith(1);
  });

  // WCAG 2.2.1: the only way back must not time out under the person.
  it("keeps the way back until the person closes it", async () => {
    ptys.set(7, 43);
    mount({ tabs: [TERMINAL] });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(toast).toHaveBeenCalledWith(
      "Opened from a notice.",
      expect.objectContaining({
        duration: Number.POSITIVE_INFINITY,
        closeButton: true,
      }),
    );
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
    ptys.set(9, 43);
    ptys.set(7, 51);
    const onActivate = vi.fn();
    mount({ tabs: [TERMINAL, restored], onActivate });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(onActivate).toHaveBeenCalledWith(50, 51);
    expect(onActivate).not.toHaveBeenCalledWith(42, 43);
  });

  it("whose session closed does not open another terminal that has its ids", async () => {
    ptys.set(9, 43);
    const onActivate = vi.fn();
    mount({ tabs: [TERMINAL], onActivate });

    await click({ kind: "terminal", tabId: 42, leafId: 43, session: 7 });

    expect(onActivate).not.toHaveBeenCalled();
    expect(toast.error).toHaveBeenCalledWith(TERMINAL_GONE, expect.anything());
  });

  it("with nothing left to open says why and leaves the person where they are", async () => {
    const onActivate = vi.fn();
    mount({ tabs: [TERMINAL], onActivate });
    await vi.waitFor(() =>
      expect(tauri.handlers.has(NOTICE_LOST_EVENT)).toBe(true),
    );

    tauri.handlers.get(NOTICE_LOST_EVENT)?.({ payload: "earlier_launch" });
    expect(toast.error).toHaveBeenLastCalledWith(NOTICE_FROM_EARLIER, {
      description: STAYED,
    });
    tauri.handlers.get(NOTICE_LOST_EVENT)?.({ payload: "too_old" });
    expect(toast.error).toHaveBeenLastCalledWith(NOTICE_TOO_OLD, {
      description: STAYED,
    });
    expect(onActivate).not.toHaveBeenCalled();
  });

  // The board reads itself fresh for a linked question and says there when it
  // is gone (`KanbanPage`), so a read here first would be the same read twice.
  it("for a question asks the board to open it, with no read of its own, and offers the way back", async () => {
    const loadBoard = vi.fn(async () => boardWith([Q1]));
    const { onShowTab } = mount({ loadBoard });

    await click({ kind: "question", questionId: Q1.id });

    await vi.waitFor(() =>
      expect(link.requestQuestion).toHaveBeenCalledWith(Q1.id),
    );
    expect(loadBoard).not.toHaveBeenCalled();
    expect(toast.error).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith(
      "Opened from a notice.",
      expect.anything(),
    );
    toast.mock.calls[0][1].action.onClick();
    expect(onShowTab).toHaveBeenCalledWith(1);
  });
});

describe("a long command in a private tab", () => {
  it("sends only the fixed words, and names the command only inside the app", async () => {
    mount({ tabs: [{ ...TERMINAL, private: true } as Tab] });
    await vi.waitFor(() => expect(clock.finished).not.toBeNull());

    clock.finished?.({
      leafId: 43,
      durationMs: 120_000,
      command: "ssh prod-db",
      exitCode: 0,
    });

    expect(sent.sendNotice).toHaveBeenCalledTimes(1);
    const [request, inApp] = sent.sendNotice.mock.calls[0] as unknown as [
      Record<string, unknown>,
      { label: string; text: { title: string; body: string } },
    ];
    expect(request).toMatchObject({
      kind: "long_command",
      title: PRIVATE_TITLE.long_command,
      body: "",
      private: true,
    });
    expect(JSON.stringify(request)).not.toMatch(/ssh|prod|api/);
    expect(inApp.label).toBe("ssh");
    expect(inApp.text).toEqual({ title: "ssh finished", body: "2 min · api" });
  });
});

describe("a tapped phone push", () => {
  // WCAG 2.2.1, the same rule as the desktop's: the only way back must not
  // time out under the person.
  it("keeps the way back until the person closes it", async () => {
    const back = vi.fn();
    await openTappedTerminal(9, 900, {
      tabs: [],
      list: async () => [{ id: 9, shell_pid: 900 }],
      show: vi.fn(),
      attach: vi.fn(),
      back,
    });

    expect(toast).toHaveBeenCalledWith(
      "Opened from a notice.",
      expect.objectContaining({
        duration: Number.POSITIVE_INFINITY,
        closeButton: true,
      }),
    );
    toast.mock.calls[0][1].action.onClick();
    expect(back).toHaveBeenCalled();
  });

  it("for a terminal the desktop closed or restarted stays put and says so", async () => {
    for (const [sessions, why] of [
      [[], TERMINAL_GONE],
      [[{ id: 9, shell_pid: 901 }], TERMINAL_RESTARTED],
    ] as const) {
      await openTappedTerminal(9, 900, {
        tabs: [],
        list: async () => [...sessions],
        show: vi.fn(),
        attach: vi.fn(),
        back: vi.fn(),
      });
      expect(toast.error).toHaveBeenLastCalledWith(why, {
        description: STAYED,
      });
    }
    expect(toast).not.toHaveBeenCalled();
  });

  it("when the desktop cannot be reached says why and stays put", async () => {
    await openTappedTerminal(9, 900, {
      tabs: [],
      list: async () => {
        throw new Error("link down");
      },
      show: vi.fn(),
      attach: vi.fn(),
      back: vi.fn(),
    });
    expect(toast.error).toHaveBeenCalledWith("Could not reach your computer.", {
      description: `link down ${STAYED}`,
    });
  });
});

describe("going to a terminal from a bell row, a toast or a shortcut", () => {
  const nav = () => ({
    activeSpace: vi.fn(() => "a"),
    setSpace: vi.fn(),
    setActiveId: vi.fn(),
    focusPane: vi.fn(),
  });

  it("stays put and says so when the tab or its pane was closed", () => {
    for (const [tabs, leaf] of [
      [[], 43],
      [[TERMINAL], 99],
    ] as [Tab[], number][]) {
      const n = nav();
      expect(activateTerminal(tabs, 42, leaf, n)).toBe(false);
      expect(n.setSpace).not.toHaveBeenCalled();
      expect(n.setActiveId).not.toHaveBeenCalled();
      expect(n.focusPane).not.toHaveBeenCalled();
    }
    expect(toast.error).toHaveBeenCalledTimes(2);
    expect(toast.error).toHaveBeenCalledWith(TERMINAL_GONE, expect.anything());
  });

  it("switches to the terminal's space, then its tab and pane", () => {
    const n = nav();
    const tab = { ...TERMINAL, spaceId: "b" } as unknown as Tab;
    expect(activateTerminal([tab], 42, 43, n)).toBe(true);
    expect(n.setSpace).toHaveBeenCalledWith("b");
    expect(n.setActiveId).toHaveBeenCalledWith(42);
    expect(n.focusPane).toHaveBeenCalledWith(42, 43);
    expect(toast.error).not.toHaveBeenCalled();
  });
});

describe("the question poller", () => {
  it("takes a question answered anywhere out of the bell at its next read", async () => {
    const { useAgentStore } = await import("@/modules/agents/store/agentStore");
    useAgentStore.setState({ notifications: [] });
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Which lane?",
      questionId: Q1.id,
    });
    settings.pollMs = 5;
    mount({
      loadBoard: async () =>
        boardWith([
          { ...Q1, answers: [{ id: "a1", author: "developer", body: "two" }] },
        ]),
    });

    await vi.waitFor(() =>
      expect(useAgentStore.getState().notifications).toEqual([]),
    );
  });

  it("announces a question asked while the first board read was failing", async () => {
    settings.pollMs = 5;
    let reads = 0;
    mount({
      loadBoard: async () => {
        reads += 1;
        if (reads === 1) throw new Error("the board is not ready");
        return boardWith([Q1]);
      },
    });

    await vi.waitFor(() => expect(sent.sendNotice).toHaveBeenCalled());
    const [request] = sent.sendNotice.mock.calls[0] as unknown as [
      { kind: string; target: unknown },
    ];
    expect(request.kind).toBe("question");
    expect(request.target).toEqual({ kind: "question", questionId: Q1.id });
  });

  it("keeps looking at the shipped cadence when the first read of the setting fails", async () => {
    vi.useFakeTimers();
    settings.pollMs = 5;
    settings.failures = 1;
    mount({});

    await vi.advanceTimersByTimeAsync(0);
    expect(settings.gets).toBe(1);
    await vi.advanceTimersByTimeAsync(SHIPPED_QUESTION_POLL_MS - 1);
    expect(settings.gets).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(settings.gets).toBe(2);
    // Read again, the declared cadence takes over.
    await vi.advanceTimersByTimeAsync(5);
    expect(settings.gets).toBe(3);
  });

  it("does not announce what was already open when the first read worked", async () => {
    settings.pollMs = 5;
    let reads = 0;
    mount({
      loadBoard: async () => {
        reads += 1;
        return boardWith([Q1]);
      },
    });

    await vi.waitFor(() => expect(reads).toBeGreaterThan(3));
    expect(sent.sendNotice).not.toHaveBeenCalled();
  });
});
