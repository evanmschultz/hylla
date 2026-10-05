// @vitest-environment jsdom

import type { HyllaClient, KanbanBoard } from "@/lib/hylla";
import {
  pendingQuestion,
  requestQuestion,
  settleQuestion,
  useOpenBoardOnLinkedQuestion,
} from "@/lib/questionLink";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { movingMark } from "@/lib/boardReader.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import KanbanPage from "./KanbanPage";
import { POLL_INTERVAL_MS } from "./useWorkflowEvents";

// An unsent answer is kept on the device: each test gets a store of its own.
beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const CARD_ID = "hylla.work@main/card/r1:draft";
const Q_ID = "hylla.work@main/question/q1";

function board(answered: boolean): KanbanBoard {
  return {
    columns: [{ name: "waiting_on_human", position: 0 }],
    runs: [{ id: "hylla.work@main/run/r1", run_id: "r1", workflow: "wf" }],
    cards: [
      {
        id: CARD_ID,
        run_id: "r1",
        step_key: "draft",
        column: "waiting_on_human",
        author: "runtime",
        created_seq: 1,
        updated_seq: answered ? 3 : 2,
        comments: [],
        questions: [
          {
            id: Q_ID,
            author: "builder",
            title: null,
            body: "may I publish?",
            caused_by: null,
            answers: answered
              ? [{ id: "a1", author: "developer", body: "yes" }]
              : [],
          },
        ],
        outcomes: [],
      },
    ],
    free_cards: [],
  };
}

describe("KanbanPage answer whose link dropped", () => {
  // The answer left, then the link dropped: while it is down the board cannot
  // be read, and a read that failed shows nothing about the answer. Only a
  // read that lands decides, and here it shows the answer recorded.
  it("waits out reads that fail and settles on the first read that lands", async () => {
    let linkUp = true;
    let answered = false;
    const { HyllaClientError } = await import("@/lib/hylla");
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const { RemoteNotConnected } = await import("@/mobile/ipc/routes");
    const kanbanBoard = vi.fn(async () => {
      if (!linkUp)
        throw new HyllaClientError("tauri", "invoke hylla_board failed", {
          cause: new RemoteNotConnected("hylla_board"),
        });
      return board(answered);
    });
    const kanbanCardAnswer = vi.fn(async () => {
      answered = true;
      linkUp = false;
      throw new HyllaClientError("tauri", "invoke hylla_card_answer failed", {
        cause: new RemoteError("disconnected", "link to the desktop closed"),
      });
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft" }),
    );
    const box = await screen.findByLabelText("Your answer to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    const reads = kanbanBoard.mock.calls.length;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });
    // The re-read the failure asks for, failing on the link that is down.
    await waitFor(() =>
      expect(kanbanBoard.mock.calls.length).toBeGreaterThan(reads),
    );
    await act(async () => {});

    const midway = screen.getByRole("dialog").textContent;
    linkUp = true;
    await waitFor(
      () =>
        expect(
          screen.queryByLabelText("Your answer to: may I publish?"),
        ).toBeNull(),
      { timeout: POLL_INTERVAL_MS * 2 },
    );

    expect(midway).not.toContain("No reply to your answer");
    expect(midway).not.toContain("Not sent");
    expect(midway).toContain("Checking");
    expect(screen.getByRole("dialog").textContent).toContain("Answered");
  }, 20_000);

  it("keeps checking through several reads that fail on a link that is down", async () => {
    let linkUp = true;
    const { HyllaClientError } = await import("@/lib/hylla");
    const { RemoteError } = await import("@/lib/remote/rpcClient");
    const kanbanBoard = vi.fn(async () => {
      if (!linkUp)
        throw new HyllaClientError("tauri", "invoke hylla_board failed", {
          cause: new RemoteError("disconnected", "link to the desktop closed"),
        });
      return board(false);
    });
    const kanbanCardAnswer = vi.fn(async () => {
      linkUp = false;
      throw new HyllaClientError("tauri", "invoke hylla_card_answer failed", {
        cause: new RemoteError("disconnected", "link to the desktop closed"),
      });
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft" }),
    );
    const box = await screen.findByLabelText("Your answer to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    const reads = kanbanBoard.mock.calls.length;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });
    await waitFor(
      () => expect(kanbanBoard.mock.calls.length).toBeGreaterThan(reads + 2),
      { timeout: POLL_INTERVAL_MS * 4 },
    );
    await act(async () => {});

    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Checking");
    expect(dialog.textContent).not.toContain("No reply to your answer");
    expect(within(dialog).queryByRole("alert")).toBeNull();
  }, 20_000);
});

describe("KanbanPage answer that timed out with the link up", () => {
  // The link is up, so a read that fails is the board failing, not the link:
  // waiting for a read to land could wait forever with the box locked.
  it("stops checking when board reads fail, and hands the box back", async () => {
    let broken = false;
    const { HyllaClientError } = await import("@/lib/hylla");
    const kanbanBoard = vi.fn(async () => {
      if (broken)
        throw new HyllaClientError("http", "500 /kanban_board: store locked", {
          status: 500,
        });
      return board(false);
    });
    const kanbanCardAnswer = vi.fn(async () => {
      broken = true;
      throw new HyllaClientError(
        "tauri",
        "invoke hylla_card_answer timed out after 10000ms",
        { timeoutMs: 10000 },
      );
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Open card draft" }),
    );
    const box = await screen.findByLabelText("Your answer to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    const dialog = screen.getByRole("dialog");
    const alert = await within(dialog).findByRole(
      "alert",
      {},
      { timeout: POLL_INTERVAL_MS * 3 },
    );
    expect(alert.textContent).toContain("No reply to your answer");
    expect(alert.textContent).toContain("store locked");
    expect(dialog.textContent).not.toContain("Checking");
    const kept = screen.getByLabelText(
      "Your answer to: may I publish?",
    ) as HTMLTextAreaElement;
    expect(kept.value).toBe("yes");
    expect(kept.disabled).toBe(false);
    expect(
      (screen.getByRole("button", { name: "Send answer" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  }, 20_000);
});

describe("KanbanPage card detail", () => {
  it("opens a card, answers its question, re-reads the board, and returns focus on close", async () => {
    let answered = false;
    const kanbanBoard = vi.fn(async () => board(answered));
    const kanbanCardAnswer = vi.fn(async () => {
      answered = true;
      return {
        answer_id: "a1",
        run_id: "r1",
        step_key: "draft",
        run_status: "completed",
      };
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    const cardButton = await screen.findByRole("button", {
      name: "Open card draft",
    });
    fireEvent.click(cardButton);

    const box = await screen.findByLabelText("Your answer to: may I publish?");
    fireEvent.change(box, { target: { value: "yes" } });
    const reads = kanbanBoard.mock.calls.length;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    expect(kanbanCardAnswer).toHaveBeenCalledWith(CARD_ID, Q_ID, "yes");
    // Well inside the poll interval, so only the answer's own re-read can pass.
    const beforeNextPoll = { timeout: POLL_INTERVAL_MS / 4 };
    await waitFor(
      () => expect(kanbanBoard.mock.calls.length).toBeGreaterThan(reads),
      beforeNextPoll,
    );
    // The refreshed card shows the question settled, with no answer box left.
    await waitFor(
      () =>
        expect(
          screen.queryByLabelText("Your answer to: may I publish?"),
        ).toBeNull(),
      beforeNextPoll,
    );
    expect(screen.getByRole("dialog").textContent).toContain("Answered");

    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Open card draft" }),
    );
  });
});

const BOARD_CARD = "hylla.work@main/card/k1";
const BOARD_Q = "hylla.work@main/question/k1-q1";

/** No run at all: a board card alone must still reach the strip. */
function boardOnly(answered: boolean): KanbanBoard {
  return {
    columns: [
      { name: "backlog", position: 0 },
      { name: "waiting_on_human", position: 1 },
    ],
    runs: [],
    cards: [],
    free_cards: [
      {
        id: BOARD_CARD,
        title: "Release name",
        column: "waiting_on_human",
        branch: null,
        body: "The next build needs a name.",
        version: "v1",
        author: "orchestrator",
        created_seq: 1,
        updated_seq: answered ? 3 : 2,
        comments: [],
        questions: [
          {
            id: BOARD_Q,
            author: "orchestrator",
            title: "Which name?",
            body: "Fjord or Lagom.",
            caused_by: null,
            answers: answered
              ? [{ id: "a1", author: "developer", body: "Fjord" }]
              : [],
          },
        ],
        outcomes: [],
      },
    ],
  };
}

describe("KanbanPage board card", () => {
  it("shows a board card with no run, answers it, and says the answer was saved", async () => {
    let answered = false;
    const kanbanBoard = vi.fn(async () => boardOnly(answered));
    const kanbanCardAnswer = vi.fn(async () => {
      answered = true;
      return {
        answer_id: "a1",
        run_id: null,
        step_key: null,
        run_status: null,
      };
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    const cardButton = await screen.findByRole("button", {
      name: "Open Release name, 1 open question",
    });
    expect(
      cardButton.closest("[data-column]")?.getAttribute("data-column"),
    ).toBe("waiting_on_human");
    fireEvent.click(cardButton);

    const dialog = await screen.findByRole("dialog", { name: "Release name" });
    expect(dialog.textContent).not.toContain("Run ");
    const box = await screen.findByLabelText("Your answer to: Which name?");
    fireEvent.change(box, { target: { value: "Fjord" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    expect(kanbanCardAnswer).toHaveBeenCalledWith(BOARD_CARD, BOARD_Q, "Fjord");
    const status = screen.getByTestId("kanban-answer-status");
    expect(status.textContent).toBe("Answer saved.");
    expect(document.activeElement).toBe(status);
    await waitFor(
      () => expect(screen.getByRole("dialog").textContent).toContain("Fjord"),
      { timeout: POLL_INTERVAL_MS / 4 },
    );
    expect(screen.getByRole("dialog").textContent).toContain("Answered");
  });

  it("deletes a board card: the panel closes, the board re-reads, and focus lands on what was done", async () => {
    let deleted = false;
    const kanbanBoard = vi.fn(async () =>
      deleted ? { ...boardOnly(false), free_cards: [] } : boardOnly(false),
    );
    const kanbanCardDelete = vi.fn(async () => {
      deleted = true;
      return { card_id: BOARD_CARD, nodes_closed: 2 };
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer: vi.fn(),
      kanbanCardDelete,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question",
      }),
    );
    const panel = await screen.findByRole("dialog", { name: "Release name" });
    fireEvent.click(within(panel).getByRole("button", { name: "Delete card" }));
    const ask = await screen.findByRole("alertdialog", {
      name: "Delete “Release name”?",
    });
    const reads = kanbanBoard.mock.calls.length;
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete card" }));
    });

    expect(kanbanCardDelete).toHaveBeenCalledWith(BOARD_CARD, "v1", [BOARD_Q]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const notice = screen.getByTestId("kanban-notice");
    expect(notice.textContent).toBe("Deleted “Release name”.");
    await waitFor(() => expect(document.activeElement).toBe(notice));
    await waitFor(
      () => expect(kanbanBoard.mock.calls.length).toBeGreaterThan(reads),
      { timeout: POLL_INTERVAL_MS / 4 },
    );
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: /Open Release name/ }),
      ).toBeNull(),
    );
  });

  it("clears the delete notice once another card is opened", async () => {
    let deleted = false;
    const second = {
      ...boardOnly(false).free_cards[0],
      id: "hylla.work@main/card/other",
      title: "Other",
      questions: [],
    };
    const kanbanBoard = vi.fn(async () => {
      const board = boardOnly(false);
      return {
        ...board,
        free_cards: deleted ? [second] : [...board.free_cards, second],
      };
    });
    const client = {
      kanbanBoard,
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer: vi.fn(),
      kanbanCardDelete: vi.fn(async () => {
        deleted = true;
        return { card_id: BOARD_CARD, nodes_closed: 2 };
      }),
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question",
      }),
    );
    const panel = await screen.findByRole("dialog", { name: "Release name" });
    fireEvent.click(within(panel).getByRole("button", { name: "Delete card" }));
    const ask = await screen.findByRole("alertdialog", {
      name: "Delete “Release name”?",
    });
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete card" }));
    });
    const notice = screen.getByTestId("kanban-notice");
    await waitFor(() =>
      expect(notice.textContent).toBe("Deleted “Release name”."),
    );

    fireEvent.click(await screen.findByRole("button", { name: /Open Other/ }));
    await screen.findByRole("dialog", { name: "Other" });
    expect(notice.textContent).toBe("");
  });

  it("names what waits on the developer up top, and opens it from there", async () => {
    let answered = false;
    const client = {
      kanbanBoard: vi.fn(async () => boardOnly(answered)),
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer: vi.fn(async () => {
        answered = true;
        return {
          answer_id: "a1",
          run_id: null,
          step_key: null,
          run_status: null,
        };
      }),
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    const waiting = await screen.findByTestId("kanban-waiting");
    const answer = within(waiting).getByRole("button", {
      name: "Release name, 1 open",
    });
    // The card's title as written, nothing in front of it.
    expect(answer.querySelector("[data-waiting-title]")?.textContent).toBe(
      "Release name",
    );
    expect(answer.textContent).toBe("Release name1 open");
    fireEvent.click(answer);
    await screen.findByRole("dialog", { name: "Release name" });

    fireEvent.change(screen.getByLabelText("Your answer to: Which name?"), {
      target: { value: "Fjord" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });
    // Nothing left open, so nothing waits.
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-waiting")).toBeNull(),
    );
  });
});

const BOARD_Q2 = "hylla.work@main/question/k1-q2";

/** The board card holding a second open question, below the first. */
function twoQuestions(): KanbanBoard {
  const b = boardOnly(false);
  b.free_cards[0].questions.push({
    id: BOARD_Q2,
    author: "orchestrator",
    title: "Ship it tonight?",
    body: "The build is green.",
    caused_by: null,
    answers: [],
  });
  return b;
}

function linkClient(kanbanBoard: () => Promise<KanbanBoard>): HyllaClient {
  return {
    kanbanBoard: vi.fn(kanbanBoard),
    kanbanBoardMark: movingMark(),
    kanbanCardAnswer: vi.fn(),
    workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
  } as unknown as HyllaClient;
}

describe("KanbanPage linked question", () => {
  afterEach(() => {
    const left = pendingQuestion();
    if (left !== null) settleQuestion(left);
  });

  it("opens the card a tapped question is on, on that question's box", async () => {
    requestQuestion(BOARD_Q2);
    render(<KanbanPage client={linkClient(async () => twoQuestions())} />);

    await screen.findByRole("dialog", { name: "Release name" });
    // Not the card's first open question: the one the push named.
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByLabelText("Your answer to: Ship it tonight?"),
      ),
    );
    expect(
      document
        .querySelector("[data-question-linked]")
        ?.getAttribute("data-question-id"),
    ).toBe(BOARD_Q2);
    expect(pendingQuestion()).toBeNull();
  });

  it("re-reads a board older than the tap before deciding", async () => {
    let reads = 0;
    const client = linkClient(async () => {
      reads += 1;
      const b = twoQuestions();
      if (reads === 1) b.free_cards[0].questions.pop();
      return b;
    });
    render(<KanbanPage client={client} />);
    await screen.findByRole("button", {
      name: "Open Release name, 1 open question",
    });

    act(() => requestQuestion(BOARD_Q2));

    // Inside the poll interval, so only the tap's own re-read can open it.
    await screen.findByRole(
      "dialog",
      { name: "Release name" },
      { timeout: POLL_INTERVAL_MS / 4 },
    );
    expect(screen.queryByTestId("kanban-link-missed")).toBeNull();
  });

  /**
   * Closing what a push opened is going back: to the screen the push took the
   * reader from. A card the reader opened from the board goes nowhere.
   */
  it("closing the card a tap opened goes back; closing one opened by hand does not", async () => {
    const back = vi.fn();
    function Shell() {
      useOpenBoardOnLinkedQuestion(
        () => {},
        false,
        () => back,
      );
      return <KanbanPage client={linkClient(async () => twoQuestions())} />;
    }
    render(<Shell />);
    act(() => requestQuestion(BOARD_Q2));
    await screen.findByRole("dialog", { name: "Release name" });

    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(back).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: /^Open Release name/ }));
    await screen.findByRole("dialog", { name: "Release name" });
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(back).toHaveBeenCalledTimes(1);
  });

  /**
   * A tap for a question the board lacks opens nothing, so nothing consumes the
   * way back it recorded. A card the reader then opens by hand is theirs, and
   * closing it must not jump to the screen the tap came from.
   */
  it("a missed tap leaves no way back for a card opened by hand", async () => {
    const back = vi.fn();
    function Shell() {
      useOpenBoardOnLinkedQuestion(
        () => {},
        false,
        () => back,
      );
      return <KanbanPage client={linkClient(async () => boardOnly(false))} />;
    }
    render(<Shell />);
    act(() => requestQuestion("hylla.work@main/question/gone"));
    await screen.findByTestId("kanban-link-missed");

    fireEvent.click(screen.getByRole("button", { name: /^Open Release name/ }));
    await screen.findByRole("dialog", { name: "Release name" });
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(back).not.toHaveBeenCalled();
  });

  it("says so when a board read after the tap lacks the question", async () => {
    requestQuestion("hylla.work@main/question/gone");
    render(<KanbanPage client={linkClient(async () => boardOnly(false))} />);

    const missed = await screen.findByTestId("kanban-link-missed");
    expect(missed.getAttribute("role")).toBe("alert");
    expect(missed.textContent).toContain("That question isn't on the board.");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(pendingQuestion()).toBeNull();
    fireEvent.click(within(missed).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("kanban-link-missed")).toBeNull();
  });
});

describe("KanbanPage unknown run status", () => {
  it("says the status is unknown instead of showing the run as in-flight", async () => {
    const client = {
      kanbanBoard: vi.fn(async () => board(false)),
      kanbanBoardMark: movingMark(),
      kanbanCardAnswer: vi.fn(),
      workflowEvents: vi.fn(async () => ({
        items: [
          {
            id: "01",
            ts_ms: 1,
            scope: "run",
            run_id: "r1",
            workflow: "wf",
            step_key: null,
            name: "someones_own_event",
            payload: {},
            caused_by: null,
          },
        ],
        truncated: false,
      })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    const note = await screen.findByTestId("kanban-status-unknown");
    expect(note.textContent).toBe(
      "Status unknown.This run used an event name Hylla does not know.",
    );
    const badge = document.querySelector('[data-run-status="unknown"]');
    expect(badge?.textContent).toBe("unknown");
  });
});

describe("KanbanPage finding cards", () => {
  /** Three board cards; ids sort a, b, c and the writes ran b, c, a. */
  function three(): KanbanBoard {
    const card = (
      key: string,
      title: string,
      seq: number,
      open: boolean,
    ): KanbanBoard["free_cards"][number] => ({
      id: `hylla.work@main/card/${key}`,
      title,
      column: "backlog",
      branch: null,
      body: `${title} body`,
      version: `${key}-v`,
      author: key === "c" ? "developer" : "orchestrator",
      created_seq: seq,
      updated_seq: seq,
      comments: [],
      questions: open
        ? [
            {
              id: `hylla.work@main/question/${key}`,
              author: "orchestrator",
              title: "Which?",
              body: "",
              caused_by: null,
              answers: [],
            },
          ]
        : [],
      outcomes: [],
    });
    return {
      columns: [{ name: "backlog", position: 0 }],
      runs: [],
      cards: [],
      free_cards: [
        card("a", "Ship the release", 30, false),
        card("b", "Name the release", 10, true),
        card("c", "Fix the phone link", 20, false),
      ],
    };
  }

  function client(b: KanbanBoard): HyllaClient {
    return {
      kanbanBoard: vi.fn(async () => b),
      kanbanBoardMark: movingMark(),
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;
  }

  const order = () =>
    [...document.querySelectorAll("[data-board-card-id]")].map((e) =>
      e.getAttribute("data-board-card-id")?.split("/").pop(),
    );

  it("lists newest first, narrows by search and by a filter, counts, and clears", async () => {
    render(<KanbanPage client={client(three())} />);
    const search = await screen.findByRole("searchbox", {
      name: "Search cards",
    });
    expect(order()).toEqual(["a", "c", "b"]);
    const shown = screen.getByTestId("kanban-shown");
    expect(shown.getAttribute("role")).toBe("status");
    expect(shown.textContent).toBe("3 of 3 cards");
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();

    fireEvent.change(search, { target: { value: "RELEASE" } });
    expect(order()).toEqual(["a", "b"]);
    expect(shown.textContent).toBe("2 of 3 cards");

    // The filters open on request, from a button that says whether they are open.
    const toggle = screen.getByRole("button", { name: "Filters" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByTestId("kanban-filters").hidden).toBe(true);
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    const group = screen.getByRole("group", { name: "Filters" });
    expect(toggle.getAttribute("aria-controls")).toBe(group.id);
    fireEvent.click(
      within(group).getByRole("button", { name: "Waiting on you" }),
    );
    expect(order()).toEqual(["b"]);
    expect(shown.textContent).toBe("1 of 3 cards");
    expect(
      screen.getByRole("button", { name: /Filters/ }).textContent,
    ).toContain("1");

    fireEvent.change(search, { target: { value: "phone" } });
    expect(order()).toEqual([]);
    expect(shown.textContent).toBe("No cards match. 0 of 3 cards");

    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect((search as HTMLInputElement).value).toBe("");
    expect(order()).toEqual(["a", "c", "b"]);
    expect(shown.textContent).toBe("3 of 3 cards");
    expect(
      within(group)
        .getByRole("button", { name: "Waiting on you" })
        .getAttribute("aria-pressed"),
    ).toBe("false");
  });

  it("Escape in the search box empties it, and the clear mark is a named button", async () => {
    render(<KanbanPage client={client(three())} />);
    const search = await screen.findByRole("searchbox", {
      name: "Search cards",
    });
    fireEvent.change(search, { target: { value: "phone" } });
    expect(order()).toEqual(["c"]);
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(order()).toEqual(["a", "c", "b"]);
    fireEvent.change(search, { target: { value: "phone" } });
    fireEvent.keyDown(search, { key: "Escape" });
    expect((search as HTMLInputElement).value).toBe("");
  });

  it("the waiting list follows the sort and no filter hides it", async () => {
    const b = three();
    b.free_cards[0].questions = b.free_cards[1].questions;
    render(<KanbanPage client={client(b)} />);
    const search = await screen.findByRole("searchbox", {
      name: "Search cards",
    });
    const waiting = () =>
      [
        ...screen
          .getByTestId("kanban-waiting")
          .querySelectorAll("[data-waiting-card-id]"),
      ].map((e) => e.getAttribute("data-waiting-card-id")?.split("/").pop());
    expect(waiting()).toEqual(["a", "b"]);
    fireEvent.change(search, { target: { value: "phone" } });
    expect(waiting()).toEqual(["a", "b"]);
  });

  it("has no finder when there are no cards to find", async () => {
    const b = three();
    b.free_cards = [];
    render(<KanbanPage client={client(b)} />);
    await screen.findByTestId("kanban-empty");
    expect(screen.queryByTestId("kanban-finder")).toBeNull();
  });
});
