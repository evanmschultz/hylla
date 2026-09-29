// @vitest-environment jsdom

import type {
  CardAnswerOutcome,
  HyllaClient,
  KanbanCard,
  KanbanFreeCard,
} from "@/lib/hylla";
import { HyllaClientError } from "@/lib/hylla";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { questionText } from "./board";
import {
  answeredMessage,
  type DetailCard,
  KanbanCardDetail,
  refusalReason,
  threadIds,
  threadSummary,
} from "./KanbanCardDetail";

afterEach(cleanup);

const CARD_ID = "hylla.work@main/card/r1:draft";
const OPEN_Q = "hylla.work@main/question/q-open";
const BOX = "Your answer to: may I publish?";

function card(): KanbanCard {
  return {
    id: CARD_ID,
    run_id: "r1",
    step_key: "draft",
    column: "review",
    comments: [
      {
        id: "hylla.work@main/comment/c1",
        author: "planner",
        body: "looks close",
      },
    ],
    questions: [
      {
        id: "hylla.work@main/question/q-done",
        author: "planner",
        title: null,
        body: "which branch?",
        caused_by: null,
        answers: [
          {
            id: "hylla.work@main/answer/a1",
            author: "developer",
            body: "main",
          },
        ],
      },
      {
        id: OPEN_Q,
        author: "builder",
        title: null,
        body: "may I publish?",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [
      {
        id: "hylla.work@main/outcome/o1",
        author: "builder",
        body: "drafted the page",
      },
    ],
  };
}

const BOARD_ID = "hylla.work@main/card/release";
const FIRST_Q = "hylla.work@main/question/name";
const FOLLOW_Q = "hylla.work@main/question/title-bar";

function boardCard(): KanbanFreeCard {
  return {
    id: BOARD_ID,
    title: "Release name",
    column: "waiting_on_human",
    branch: "work/release",
    body: "The next build needs a name.",
    version: "v-release",
    comments: [],
    questions: [
      {
        id: FIRST_Q,
        author: "orchestrator",
        title: null,
        body: "Which name should the release use?\nFjord or Lagom.",
        caused_by: null,
        answers: [],
      },
      {
        id: FOLLOW_Q,
        author: "orchestrator",
        title: "Show it in the title bar?",
        body: "The window title has room for it.",
        caused_by: FIRST_Q,
        answers: [],
      },
      {
        id: "hylla.work@main/question/elsewhere",
        author: "orchestrator",
        title: "Keep the old icon?",
        body: "",
        caused_by: "hylla.work@main/question/on-another-card",
        answers: [{ id: "a9", author: "developer", body: "yes" }],
      },
    ],
    outcomes: [],
  };
}

const outcome: CardAnswerOutcome = {
  answer_id: "hylla.work@main/answer/g1",
  run_id: "r1",
  step_key: "draft",
  run_status: "completed",
};

const boardOutcome: CardAnswerOutcome = {
  answer_id: "hylla.work@main/answer/name",
  run_id: null,
  step_key: null,
  run_status: null,
};

function clientWith(
  kanbanCardAnswer: HyllaClient["kanbanCardAnswer"],
  kanbanCardDelete: HyllaClient["kanbanCardDelete"] = vi.fn(),
): HyllaClient {
  return { kanbanCardAnswer, kanbanCardDelete } as unknown as HyllaClient;
}

function renderPanel(
  answer: HyllaClient["kanbanCardAnswer"],
  shown: DetailCard = card(),
  remove: HyllaClient["kanbanCardDelete"] = vi.fn(),
) {
  const onAnswered = vi.fn();
  const onClose = vi.fn();
  const onDeleted = vi.fn();
  render(
    <KanbanCardDetail
      card={shown}
      client={clientWith(answer, remove)}
      onAnswered={onAnswered}
      onClose={onClose}
      onDeleted={onDeleted}
    />,
  );
  return { onAnswered, onClose, onDeleted };
}

describe("KanbanCardDetail with the keyboard up", () => {
  /** The nearest ancestor that scrolls, by the classes that make it scroll. */
  function scrollerOf(el: Element): Element | null {
    for (let at = el.parentElement; at; at = at.parentElement) {
      if (/\boverflow-y-(auto|scroll)\b/.test(at.className)) return at;
    }
    return null;
  }

  // With the keyboard up the panel is short, and what scrolls is what goes
  // under the status bar or off the top: the title and Close must not.
  it("scrolls the questions under a header and Close that stay put", () => {
    renderPanel(vi.fn());
    const panel = screen.getByRole("dialog", { name: /draft/ });
    const body = scrollerOf(screen.getByLabelText(BOX));
    const close = within(panel).getByRole("button", { name: "Close" });

    expect([
      body !== null && panel.contains(body),
      body?.contains(within(panel).getByRole("heading", { name: /draft/ })),
      body?.contains(close),
      scrollerOf(close),
    ]).toEqual([true, false, false, null]);
  });
});

describe("KanbanCardDetail", () => {
  it("renders the card's comments, its questions with answers, the open question, and its outcome", () => {
    renderPanel(vi.fn());
    const panel = screen.getByRole("dialog", { name: /draft/ });

    expect(within(panel).getByText("looks close")).toBeTruthy();
    expect(within(panel).getByText("which branch?")).toBeTruthy();
    expect(within(panel).getByText("main")).toBeTruthy();
    expect(within(panel).getByText("may I publish?")).toBeTruthy();
    expect(within(panel).getByText("drafted the page")).toBeTruthy();
    // Only the open question takes an answer.
    expect(within(panel).getAllByRole("textbox")).toHaveLength(1);
    expect(within(panel).getByLabelText(BOX)).toBeTruthy();
  });

  it("focuses the answer box when it opens", async () => {
    renderPanel(vi.fn());
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByLabelText(BOX)),
    );
  });

  it("submitting calls the client with card, question and text, then reports the answer", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    const { onAnswered } = renderPanel(answer);

    fireEvent.change(screen.getByLabelText(BOX), {
      target: { value: "yes, publish" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    expect(answer).toHaveBeenCalledWith(CARD_ID, OPEN_Q, "yes, publish");
    expect(onAnswered).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status").textContent).toBe(
      "Answer sent. Run completed.",
    );
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("Ctrl+Enter in the answer box submits it", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    renderPanel(answer);
    const box = screen.getByLabelText(BOX);

    fireEvent.change(box, { target: { value: "go" } });
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
    });

    expect(answer).toHaveBeenCalledWith(CARD_ID, OPEN_Q, "go");
  });

  it("a 409 renders an alert carrying the server's message and keeps the text", async () => {
    const answer = vi
      .fn()
      .mockRejectedValue(
        new HyllaClientError(
          "http",
          '409 /card_answer: {"error":"run \\"r1\\" is not waiting at step \\"draft\\" (gate answered)"}',
          { status: 409 },
        ),
      );
    const { onAnswered } = renderPanel(answer);
    const box = screen.getByLabelText(BOX);

    fireEvent.change(box, { target: { value: "late" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("gate answered");
    expect(onAnswered).not.toHaveBeenCalled();
    expect((box as HTMLTextAreaElement).value).toBe("late");
  });

  it("a blank answer is not sent", async () => {
    const answer = vi.fn();
    renderPanel(answer);
    const send = screen.getByRole("button", { name: "Send answer" });
    expect((send as HTMLButtonElement).disabled).toBe(true);
    await act(async () => {
      fireEvent.keyDown(screen.getByLabelText(BOX), {
        key: "Enter",
        ctrlKey: true,
      });
    });
    expect(answer).not.toHaveBeenCalled();
  });
});

describe("KanbanCardDetail on a board card", () => {
  it("is headed by the card's title and column, never a run", () => {
    renderPanel(vi.fn(), boardCard());
    const panel = screen.getByRole("dialog", { name: "Release name" });
    expect(panel.getAttribute("data-card-kind")).toBe("board");
    expect(panel.textContent).toContain(
      "In waiting_on_human · branch work/release",
    );
    expect(panel.textContent).not.toContain("Run ");
    // An empty thread on a board card is not spelled out.
    expect(panel.textContent).not.toContain("No comments.");
    expect(panel.textContent).not.toContain("No outcome yet.");
  });

  it("leads each question with one line and keeps the rest behind a disclosure", () => {
    renderPanel(vi.fn(), boardCard());
    const first = screen.getByRole("listitem", {
      name: "Which name should the release use?",
    });
    const more = within(first).getByText("Show full question");
    expect(more.tagName).toBe("SUMMARY");
    expect(more.closest("details")?.open).toBe(false);
    expect(within(first).getByText("Fjord or Lagom.")).toBeTruthy();
    // A titled question keeps its title as the headline and its body on request.
    const follow = screen.getByRole("listitem", {
      name: "Show it in the title bar?",
    });
    expect(
      within(follow).getByText("The window title has room for it."),
    ).toBeTruthy();
  });

  it("links a follow-up to its original question and moves focus there", () => {
    renderPanel(vi.fn(), boardCard());
    const follow = screen.getByRole("listitem", {
      name: "Show it in the title bar?",
    });
    const link = within(follow).getByRole("link", {
      name: "Which name should the release use?",
    });
    fireEvent.click(link);
    expect(document.activeElement).toBe(
      screen.getByRole("listitem", {
        name: "Which name should the release use?",
      }),
    );
    // An original on another card is named, not linked.
    const elsewhere = screen.getByRole("listitem", {
      name: "Keep the old icon?",
    });
    expect(within(elsewhere).queryByRole("link")).toBeNull();
    expect(elsewhere.textContent).toContain(
      "Follows up a question on another card.",
    );
  });

  it("answers through the board card and says the answer was saved", async () => {
    const answer = vi.fn().mockResolvedValue(boardOutcome);
    const { onAnswered } = renderPanel(answer, boardCard());
    const box = screen.getByLabelText(
      "Your answer to: Which name should the release use?",
    );
    fireEvent.change(box, { target: { value: "Fjord" } });
    await act(async () => {
      fireEvent.click(
        within(
          screen.getByRole("listitem", {
            name: "Which name should the release use?",
          }),
        ).getByRole("button", { name: "Send answer" }),
      );
    });

    expect(answer).toHaveBeenCalledWith(BOARD_ID, FIRST_Q, "Fjord");
    expect(onAnswered).toHaveBeenCalledTimes(1);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("Answer saved.");
    expect(document.activeElement).toBe(status);
  });
});

describe("deleting a card", () => {
  const DELETE = "Delete card";
  const CONFIRM = "Delete “Release name”?";

  it("is offered on a board card and never on a run's card", () => {
    renderPanel(vi.fn());
    expect(screen.queryByRole("button", { name: DELETE })).toBeNull();
    cleanup();
    renderPanel(vi.fn(), boardCard());
    expect(screen.getByRole("button", { name: DELETE })).toBeTruthy();
  });

  it("never takes focus when the panel opens", async () => {
    renderPanel(vi.fn(), {
      ...boardCard(),
      questions: [],
    });
    const panel = screen.getByRole("dialog", { name: "Release name" });
    await waitFor(() => expect(document.activeElement).toBe(panel));
  });

  // Below the thread it would sit under the pinned answer box, and a long
  // question would push it out of reach.
  it("sits in the header, outside what scrolls", () => {
    renderPanel(vi.fn(), boardCard());
    const body = screen.getByTestId("kanban-card-body");
    expect(body.contains(screen.getByRole("button", { name: DELETE }))).toBe(
      false,
    );
  });

  it("asks first, and Cancel deletes nothing", async () => {
    const remove = vi.fn();
    const { onDeleted } = renderPanel(vi.fn(), boardCard(), remove);
    fireEvent.click(screen.getByRole("button", { name: DELETE }));

    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    expect(ask.textContent).toContain("This can't be undone.");
    expect(ask.textContent).toContain(
      "Its 3 questions (2 still open) go with it.",
    );
    // The safe choice holds focus, so Enter never deletes by accident.
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(ask).getByRole("button", { name: "Cancel" }),
      ),
    );
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(remove).not.toHaveBeenCalled();
    expect(onDeleted).not.toHaveBeenCalled();
  });

  it("confirming deletes the card through the client and hands back its title", async () => {
    const remove = vi
      .fn()
      .mockResolvedValue({ card_id: BOARD_ID, nodes_closed: 4 });
    const { onDeleted } = renderPanel(vi.fn(), boardCard(), remove);
    fireEvent.click(screen.getByRole("button", { name: DELETE }));
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete" }));
    });

    expect(remove).toHaveBeenCalledWith(BOARD_ID, "v-release", [
      FIRST_Q,
      FOLLOW_Q,
      "hylla.work@main/question/elsewhere",
      "a9",
    ]);
    expect(onDeleted).toHaveBeenCalledWith("Release name");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("asks about the card as it stood when asked, and deletes only that version and thread", async () => {
    const remove = vi
      .fn()
      .mockResolvedValue({ card_id: BOARD_ID, nodes_closed: 5 });
    const props = {
      client: clientWith(vi.fn(), remove),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
    };
    const { rerender } = render(
      <KanbanCardDetail card={boardCard()} {...props} />,
    );
    fireEvent.click(screen.getByRole("button", { name: DELETE }));
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });

    // A poll lands a comment and a new card version while the question is open.
    const later = boardCard();
    later.version = "v-later";
    later.comments = [
      { id: "hylla.work@main/comment/late", author: "agent", body: "wait" },
    ];
    rerender(<KanbanCardDetail card={later} {...props} />);
    expect(ask.textContent).toContain(
      "Its 3 questions (2 still open) go with it.",
    );

    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete" }));
    });
    expect(remove).toHaveBeenCalledWith(BOARD_ID, "v-release", [
      FIRST_Q,
      FOLLOW_Q,
      "hylla.work@main/question/elsewhere",
      "a9",
    ]);
  });

  it("a refusal renders an alert with the server's reason and keeps the card", async () => {
    const remove = vi
      .fn()
      .mockRejectedValue(
        new HyllaClientError(
          "http",
          '409 /card_delete: {"error":"still pointed at by \\"child\\""}',
          { status: 409 },
        ),
      );
    const { onDeleted } = renderPanel(vi.fn(), boardCard(), remove);
    fireEvent.click(screen.getByRole("button", { name: DELETE }));
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: "Delete" }));
    });

    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Delete refused");
    expect(alert.textContent).toContain('still pointed at by "child"');
    expect(onDeleted).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Release name" })).toBeTruthy();
  });
});

describe("threadSummary", () => {
  const empty = (): KanbanFreeCard => ({
    ...boardCard(),
    questions: [],
    comments: [],
    outcomes: [],
  });
  const entry = (id: string) => ({ id, author: "a", body: "b" });

  it("says plainly when nothing else goes", () => {
    expect(threadSummary(empty())).toBe("Nothing else is attached to it.");
  });

  it("counts each kind, and a single item takes a single verb", () => {
    expect(threadSummary({ ...empty(), comments: [entry("c")] })).toBe(
      "Its 1 comment goes with it.",
    );
    expect(
      threadSummary({
        ...boardCard(),
        comments: [entry("c1"), entry("c2")],
        outcomes: [entry("o")],
      }),
    ).toBe(
      "Its 3 questions (2 still open), 2 comments and 1 outcome go with it.",
    );
  });
});

describe("threadIds", () => {
  it("lists questions with their answers, then comments and outcomes", () => {
    expect(
      threadIds({
        ...boardCard(),
        comments: [{ id: "c", author: "a", body: "b" }],
        outcomes: [{ id: "o", author: "a", body: "b" }],
      }),
    ).toEqual([
      FIRST_Q,
      FOLLOW_Q,
      "hylla.work@main/question/elsewhere",
      "a9",
      "c",
      "o",
    ]);
  });
});

describe("an answer that fails", () => {
  const timeout = () =>
    new HyllaClientError(
      "tauri",
      "invoke hylla_card_answer timed out after 10000ms",
      { timeoutMs: 10000 },
    );

  /** The card as the next board read returns it: a fresh object every read. */
  function answeredCard(): KanbanCard {
    const c = card();
    c.questions[1].answers = [
      { id: "hylla.work@main/answer/a2", author: "developer", body: "late" },
    ];
    return c;
  }

  function mount(answer: HyllaClient["kanbanCardAnswer"]) {
    const onStale = vi.fn();
    const props = {
      client: clientWith(answer),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onStale,
    };
    let reads = 3;
    let misses = 1;
    let shown: DetailCard = card();
    const view = render(
      <KanbanCardDetail
        card={shown}
        reads={reads}
        misses={misses}
        boardError={null}
        {...props}
      />,
    );
    /** The next board read landing, with `next` as the card it holds. */
    const show = (next: DetailCard) => {
      reads += 1;
      shown = next;
      view.rerender(
        <KanbanCardDetail
          card={next}
          reads={reads}
          misses={misses}
          boardError={null}
          {...props}
        />,
      );
    };
    /** The next board read failing, with the link up or down. */
    const fail = (error: string, linkUp: boolean) => {
      if (linkUp) misses += 1;
      view.rerender(
        <KanbanCardDetail
          card={shown}
          reads={reads}
          misses={misses}
          boardError={error}
          {...props}
        />,
      );
    };
    return { onStale, show, fail };
  }

  async function send(text: string) {
    fireEvent.change(screen.getByLabelText(BOX), { target: { value: text } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });
  }

  it("a timeout reads the board again before showing any red", async () => {
    const { onStale } = mount(vi.fn().mockRejectedValue(timeout()));
    await send("late");

    expect(onStale).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking").textContent).toContain(
      "Checking",
    );
  });

  it("a timed-out answer the board then shows is simply answered", async () => {
    const { show } = mount(vi.fn().mockRejectedValue(timeout()));
    await send("late");

    act(() => show(answeredCard()));

    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    const item = screen.getByRole("listitem", { name: "may I publish?" });
    expect(item.textContent).toContain("Answered");
    expect(item.textContent).toContain("late");
  });

  it("a timed-out answer the board does not show turns red and keeps the text", async () => {
    const { show } = mount(vi.fn().mockRejectedValue(timeout()));
    await send("late");

    act(() => show(card()));

    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("did not arrive");
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it("a timed-out answer stops checking when a board read fails with the link up", async () => {
    const { fail } = mount(vi.fn().mockRejectedValue(timeout()));
    await send("late");

    act(() => fail("500 /kanban_board: store locked", true));

    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("did not arrive");
    expect(alert.textContent).toContain("store locked");
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.value).toBe("late");
    expect(box.disabled).toBe(false);
    expect(
      (screen.getByRole("button", { name: "Send answer" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  });

  it("a dropped link keeps checking through reads that fail while it is down", async () => {
    const { fail } = mount(vi.fn().mockRejectedValue(droppedInFlight()));
    await send("late");

    act(() => fail("not connected to the desktop", false));
    act(() => fail("not connected to the desktop", false));

    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking").textContent).toContain(
      "Checking",
    );
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).disabled).toBe(
      true,
    );
  });

  it("a refusal the board then shows answered leaves no error behind", async () => {
    const { onStale, show } = mount(
      vi
        .fn()
        .mockRejectedValue(
          new HyllaClientError(
            "http",
            '409 /card_answer: {"error":"already answered"}',
            { status: 409 },
          ),
        ),
    );
    await send("late");
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(onStale).toHaveBeenCalledTimes(1);

    act(() => show(answeredCard()));

    expect(screen.queryByRole("alert")).toBeNull();
    expect(
      screen.getByRole("listitem", { name: "may I publish?" }).textContent,
    ).toContain("Answered");
  });

  it("the error box closes on request and keeps the typed text", async () => {
    mount(
      vi.fn().mockRejectedValue(
        new HyllaClientError("http", "500 /card_answer: boom", {
          status: 500,
        }),
      ),
    );
    await send("late");

    fireEvent.click(
      within(screen.getByRole("alert")).getByRole("button", {
        name: "Dismiss this error",
      }),
    );

    expect(screen.queryByRole("alert")).toBeNull();
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  // The phone's link dropped under the send: the desktop never heard it, so
  // this is no refusal, and the invoke's own words tell a reader nothing.
  it("an answer the computer never got says so plainly and keeps the text", async () => {
    mount(
      vi.fn().mockRejectedValue(
        new HyllaClientError("tauri", "invoke hylla_card_answer failed", {
          cause: new RemoteNotConnected("hylla_card_answer"),
        }),
      ),
    );
    await send("late");

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Not sent");
    expect(alert.textContent).toContain("can't reach your computer");
    expect(alert.textContent).not.toContain("refused");
    expect(alert.textContent).not.toContain("invoke");
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  // The link dropped with the answer already on its way: the desktop may have
  // recorded it, so "Not sent" would be a guess, and a wrong one invites a
  // second answer. The board decides, as after a timeout.
  const droppedInFlight = () =>
    new HyllaClientError("tauri", "invoke hylla_card_answer failed", {
      cause: new RemoteError(
        "disconnected",
        "link to the desktop closed (1006)",
      ),
    });

  it("a link that drops after the answer left reads the board again before any red", async () => {
    const { onStale } = mount(vi.fn().mockRejectedValue(droppedInFlight()));
    await send("late");

    expect(onStale).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking").textContent).toContain(
      "Checking",
    );
  });

  it("an answer the board shows after the link dropped is simply answered", async () => {
    const { show } = mount(vi.fn().mockRejectedValue(droppedInFlight()));
    await send("late");

    act(() => show(answeredCard()));

    expect(screen.queryByRole("alert")).toBeNull();
    expect(
      screen.getByRole("listitem", { name: "may I publish?" }).textContent,
    ).toContain("Answered");
  });

  it("an answer the board lacks after the link dropped never says Not sent", async () => {
    const { show } = mount(vi.fn().mockRejectedValue(droppedInFlight()));
    await send("late");

    act(() => show(card()));

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("did not arrive");
    expect(alert.textContent).not.toContain("Not sent");
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it("a link that was already down when sending says Not sent", async () => {
    mount(
      vi.fn().mockRejectedValue(
        new HyllaClientError("tauri", "invoke hylla_card_answer failed", {
          cause: new RemoteError(
            "disconnected",
            "link to the desktop closed (1006): cannot run `hylla_card_answer`",
            undefined,
            true,
          ),
        }),
      ),
    );
    await send("late");

    expect(screen.getByRole("alert").textContent).toContain("Not sent");
  });

  it("a new attempt clears the last attempt's error", async () => {
    const answer = vi
      .fn()
      .mockRejectedValueOnce(
        new HyllaClientError("http", "500 /card_answer: boom", {
          status: 500,
        }),
      )
      .mockReturnValueOnce(new Promise(() => {}));
    mount(answer);
    await send("late");
    expect(screen.getByRole("alert")).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("answeredMessage", () => {
  it("names the run only when the answer resumed one", () => {
    expect(answeredMessage(boardOutcome)).toBe("Answer saved.");
    expect(answeredMessage(outcome)).toBe("Answer sent. Run completed.");
  });
});

describe("refusalReason", () => {
  it("reads the server's JSON error out of a transport message", () => {
    expect(
      refusalReason(
        '404 /card_answer: {"error":"no question \\"q\\" in work.db"}',
      ),
    ).toBe('no question "q" in work.db');
  });

  it("shows anything else whole", () => {
    expect(refusalReason("network down")).toBe("network down");
    expect(refusalReason("500 /card_answer: <html>")).toBe(
      "500 /card_answer: <html>",
    );
    expect(refusalReason('409 /card_answer: {"detail":"x"}')).toBe(
      '409 /card_answer: {"detail":"x"}',
    );
  });
});

describe("questionText", () => {
  const q = (title: string | null, body: string) => ({
    id: "q",
    author: "a",
    title,
    body,
    caused_by: null,
    answers: [],
  });

  it("prefers the title and keeps the whole body as detail", () => {
    expect(questionText(q("Short", "long\nbody"))).toEqual({
      headline: "Short",
      detail: "long\nbody",
    });
  });

  it("falls back to the body's first line, with no detail for a one-liner", () => {
    expect(questionText(q(null, "only line"))).toEqual({
      headline: "only line",
      detail: null,
    });
    expect(questionText(q("  ", "first\n\nrest"))).toEqual({
      headline: "first",
      detail: "rest",
    });
  });
});
