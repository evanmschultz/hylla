// @vitest-environment jsdom

import {
  installUnopenedDrafts,
  keptTypedTexts,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type {
  CardAnswerOutcome,
  HyllaClient,
  KanbanCard,
  KanbanFreeCard,
} from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { setLinkRemoved } from "@/lib/remote/linkStatus";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { questionText } from "./board";
import { wordsOf } from "./CardText.test-support";
import { pickCardAction } from "./cardActions.test-support";
import { unfold } from "./cardOpening.test-support";
import {
  type AnswerDesk,
  type DeleteDesk,
  desktop,
  replyDesktop,
} from "./desktop.test-support";
import { hasBlockRoom, ringOf } from "./focusRing.test-support";
import {
  answeredMessage,
  DELETE_TAKES,
  type DetailCard,
  HOLD_TO_SELECT_MS,
  KanbanCardDetail,
  lostThread,
  questionShown,
  refusalReason,
  threadIds,
  threadSummary,
} from "./KanbanCardDetail";
import { answerDraftKey, keptOn } from "./keptText";
import { THREAD_WAITING } from "./LoadError";
import { openPinnedBox } from "./pinnedBox.test-support";
import {
  ASKER,
  DECIDED,
  SETTINGS_CARD,
  SETTINGS_QUESTION,
  settingsCard,
} from "./settingsRequest.test-support";

// The panel and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`), each test its own.
// Between them, and as modules load, a command nobody answered is refused,
// so a page that asks for something new fails loud.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

// An unsent answer is kept on the device: each test gets a store of its own,
// so one test's answer never opens in the next.
let kept: Storage;
beforeEach(() => {
  kept = stubDraftStorage();
});

/** How many typed texts the device keeps (`keptTypedTexts`). */
const keptTexts = keptTypedTexts;
afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const CARD_ID = "hylla.work@main/card/r1:draft";
const OPEN_Q = "hylla.work@main/question/q-open";
const BOX = "Your reply to: may I publish?";

function card(): KanbanCard {
  return {
    id: CARD_ID,
    run_id: "r1",
    step_key: "draft",
    column: "review",
    author: "runtime",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 4,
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
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 3,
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

/** Who the board says the reader writes as. */
const PERSON = "developer";
/** Whom the board says the reader's writes go to unless picked otherwise. */
const DEFAULT_TO = ["lead"];

/** A desktop that never answers: the client gives up at its own deadline. */
const never = () => new Promise(() => {});

/** Hylla's own client on a desktop answering with `answer` and `remove`. */
function clientWith(
  answer: AnswerDesk,
  remove: DeleteDesk = vi.fn(),
): HyllaClient {
  return replyDesktop(answer, remove).client;
}

function renderPanel(
  answer: AnswerDesk,
  shown: DetailCard = card(),
  remove: DeleteDesk = vi.fn(),
  gone = false,
) {
  const onAnswered = vi.fn();
  const onClose = vi.fn();
  const onDeleted = vi.fn();
  render(
    <KanbanCardDetail
      card={shown}
      gone={gone}
      person={PERSON}
      recipientsDefault={DEFAULT_TO}
      client={clientWith(answer, remove)}
      onAnswered={onAnswered}
      onClose={onClose}
      onDeleted={onDeleted}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  // These tests write in the box, which the person opens first.
  openPinnedBox();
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

  // With the keyboard up the card is short, and what scrolls is what goes
  // under the status bar or off the top: the title and its header must not,
  // and neither must the box being typed in (DL-546 item 2).
  it("scrolls the thread between a header and a box that stay put", () => {
    renderPanel(vi.fn());
    const panel = screen.getByRole("region", { name: /draft/ });
    const body = scrollerOf(
      within(panel).getByRole("listitem", { name: "may I publish?" }),
    );
    const header = panel.querySelector('[data-slot="card-header"]');
    if (header === null) throw new Error("the card has no header");
    const box = screen.getByLabelText(BOX);

    expect([
      body !== null && panel.contains(body),
      body?.contains(within(panel).getByRole("heading", { name: /draft/ })),
      body?.contains(header),
      scrollerOf(header),
      body?.contains(box),
      // After the thread, in the pinned area under it.
      body !== null &&
        Boolean(
          body.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING,
        ),
    ]).toEqual([true, false, false, null, false, true]);
  });
});

describe("the card's header opens and folds only at the person's press (DL-605, DL-607)", () => {
  const Q_BOX = "Your reply to: Which name should the release use?";
  const keyboard = (state: "open" | "closed") =>
    act(async () => {
      document.documentElement.dataset.keyboard = state;
      // The observer reports on a microtask.
      await Promise.resolve();
    });
  afterEach(() => {
    delete document.documentElement.dataset.keyboard;
  });

  function opened() {
    renderPanel(vi.fn(), boardCard());
    const panel = screen.getByRole("region", { name: "Release name" });
    const body = screen.getByTestId("kanban-card-body");
    // jsdom lays nothing out: give the body something to scroll through.
    Object.defineProperty(body, "scrollHeight", { value: 2000 });
    Object.defineProperty(body, "clientHeight", { value: 400 });
    const head = () => panel.getAttribute("data-card-head");
    const header = panel.querySelector(
      '[data-slot="card-header"]',
    ) as HTMLElement;
    const title = screen.getByTestId("kanban-card-head-toggle");
    return { panel, body, head, header, title };
  }

  /** The reader's own scroll: a wheel turn, then where it left the body. */
  function scrollTo(body: HTMLElement, top: number) {
    act(() => {
      fireEvent.wheel(body, { deltaY: top - body.scrollTop });
      body.scrollTop = top;
      fireEvent.scroll(body);
    });
  }

  /**
   * Lays the pinned area out too short to show the typed line and Send
   * together, as a short window or a zoomed phone does; jsdom lays out
   * nothing.
   */
  function typedLineOutOfSight(panel: HTMLElement) {
    const dock = panel.querySelector("[data-card-dock]") as HTMLElement;
    Object.defineProperty(dock, "clientHeight", { value: 40 });
    const box = screen.getByLabelText(Q_BOX);
    vi.spyOn(box, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 40, width: 300, height: 60 }),
    );
    const send = screen.getByRole("button", { name: "Send reply" });
    vi.spyOn(send, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 110, width: 80, height: 40 }),
    );
    return { box, send };
  }

  it("starts folded, and only a press on the title opens or folds it", async () => {
    const { body, head, title } = opened();
    expect(head()).toBe("hidden");
    expect(title.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(title);
    expect(head()).toBe("shown");
    expect(title.getAttribute("aria-expanded")).toBe("true");
    // Reading on down the card, and the keyboard coming and going, leave it.
    scrollTo(body, 300);
    expect(head()).toBe("shown");
    await keyboard("open");
    act(() => screen.getByLabelText(Q_BOX).focus());
    expect(head()).toBe("shown");
    await keyboard("closed");
    expect(head()).toBe("shown");
    fireEvent.click(title);
    expect(head()).toBe("hidden");
    scrollTo(body, 0);
    expect(head()).toBe("hidden");
  });

  // DL-495 item 6: the card's header and the line that stands for it while it
  // is out of the way are one element, never the header plus a copy.
  it("is one element: the title once, its press the title itself, above what scrolls", () => {
    const { panel, header, title } = opened();
    expect(within(panel).getAllByText("Release name")).toHaveLength(1);
    expect(
      within(header).getByRole("heading", { level: 2, name: "Release name" }),
    ).toBe(title.closest("h2"));
    expect(title.textContent).toBe("Release name");
    // Above the card's text, never inside what scrolls.
    expect(screen.getByTestId("kanban-card-body").contains(header)).toBe(false);
  });

  it("a plain title click restores typing focus and toggles the fold; Enter and Space still work", () => {
    const { head, title } = opened();
    const box = screen.getByLabelText(Q_BOX);
    act(() => box.focus());
    expect(head()).toBe("hidden");
    for (const next of ["shown", "hidden"]) {
      expect(fireEvent.mouseDown(title, { button: 0 })).toBe(true);
      // jsdom does not move focus for a mouse press. Give it the browser's
      // default focus change, so a click that fails to restore it is caught.
      act(() => title.focus());
      expect(document.activeElement).toBe(title);
      fireEvent.mouseUp(title, { button: 0 });
      fireEvent.click(title, { button: 0, detail: 1 });
      expect(document.activeElement).toBe(box);
      expect(head()).toBe(next);
      expect(title.getAttribute("aria-expanded")).toBe(
        String(next === "shown"),
      );
    }
    // Not a <button> (WebKit never selects a button's words): the title
    // makes its own click from Enter and Space, as a button does.
    expect(title.tagName).not.toBe("BUTTON");
    expect(title.getAttribute("role")).toBe("button");
    expect(title.tabIndex).toBe(0);
    act(() => title.focus());
    for (const [key, next] of [
      ["Enter", "shown"],
      [" ", "hidden"],
    ]) {
      const clicks = vi.fn();
      title.addEventListener("click", clicks);
      fireEvent.keyDown(title, { key });
      fireEvent.keyUp(title, { key });
      title.removeEventListener("click", clicks);
      expect(clicks).toHaveBeenCalledTimes(1);
      expect(head()).toBe(next);
      expect(title.getAttribute("aria-expanded")).toBe(
        String(next === "shown"),
      );
      expect(document.activeElement).toBe(title);
    }
  });

  it("shows where the card is only while open, and the status line either way", () => {
    const { header, title } = opened();
    const where = within(header).getByText(/^In /);
    expect(where.closest("[hidden]")).not.toBeNull();
    expect(within(header).getByRole("status").closest("[hidden]")).toBeNull();
    fireEvent.click(title);
    expect(where.closest("[hidden]")).toBeNull();
  });

  it("opened, folds while the box is written in where the typed line and Send cannot both show, and opens when focus goes back to the thread", () => {
    const { panel, head, title } = opened();
    fireEvent.click(title);
    const { box } = typedLineOutOfSight(panel);
    act(() => box.focus());
    expect(head()).toBe("hidden");
    // The box's own "To" row is part of writing it: the header stays away.
    act(() =>
      within(screen.getByTestId("kanban-answer-form"))
        .getByRole("button", { name: "Add recipient" })
        .focus(),
    );
    expect(head()).toBe("hidden");
    // Back to the thread: the room is the thread's again.
    act(() =>
      (
        panel.querySelector(`[data-question-id="${FIRST_Q}"]`) as HTMLElement
      ).focus(),
    );
    expect(head()).toBe("shown");
  });

  it("folded by the person, stays folded when writing is done", () => {
    const { panel, head } = opened();
    const { box } = typedLineOutOfSight(panel);
    act(() => box.focus());
    act(() => panel.focus());
    expect(head()).toBe("hidden");
  });

  it("stays folded while Send is pressed, where WebKit hands the press's focus to the card itself", () => {
    const { panel, head, title } = opened();
    fireEvent.click(title);
    const { box, send } = typedLineOutOfSight(panel);
    act(() => box.focus());
    expect(head()).toBe("hidden");
    // WebKit gives a pressed button no focus: the card takes it instead.
    // Opening the header here moved Send from under the pointer, and the
    // release landed elsewhere, so the press sent nothing.
    fireEvent.pointerDown(send);
    act(() => panel.focus());
    expect(head()).toBe("hidden");
    fireEvent.pointerUp(send);
    expect(head()).toBe("hidden");
    // Pressed and let go: focus reaching the card later is the writer done.
    act(() => box.focus());
    act(() => panel.focus());
    expect(head()).toBe("shown");
  });

  /** Lets a frame pass: the header answers a key typed a frame later. */
  const nextFrame = () =>
    act(() => new Promise<void>((r) => requestAnimationFrame(() => r())));

  it("opened, folds as the typed text outgrows what the pinned area shows", async () => {
    const { panel, head, title } = opened();
    fireEvent.click(title);
    const box = screen.getByLabelText(Q_BOX);
    act(() => box.focus());
    expect(head()).toBe("shown");
    typedLineOutOfSight(panel);
    fireEvent.input(box, { target: { value: "Fjord\nor\nLagom\n…" } });
    await nextFrame();
    expect(head()).toBe("hidden");
  });

  it("folded for the writing, opens when the keyboard goes", async () => {
    const { panel, head, title } = opened();
    fireEvent.click(title);
    await keyboard("open");
    const { box } = typedLineOutOfSight(panel);
    act(() => box.focus());
    expect(head()).toBe("hidden");
    await keyboard("closed");
    expect(head()).toBe("shown");
  });

  it("folded for the writing, comes back to say the answer was saved", async () => {
    const answer = vi.fn().mockResolvedValue(boardOutcome);
    renderPanel(answer, boardCard());
    const panel = screen.getByRole("region", { name: "Release name" });
    fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
    const { box } = typedLineOutOfSight(panel);
    act(() => box.focus());
    expect(panel.getAttribute("data-card-head")).toBe("hidden");
    fireEvent.change(box, { target: { value: "Fjord" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(screen.getByRole("status").textContent).toBe("Reply saved.");
    expect(panel.getAttribute("data-card-head")).toBe("shown");
  });
});

describe("KanbanCardDetail", () => {
  it("renders the card's comments, its questions with answers, the open question, and its outcome", () => {
    renderPanel(vi.fn());
    const panel = screen.getByRole("region", { name: /draft/ });

    // Each question once, with its replies under it, then the comments
    // under a heading that counts the comments alone (DL-559 item 3).
    const questions = screen.getByTestId("kanban-questions");
    const asked = within(questions)
      .getAllByRole("listitem")
      .filter((li) => li.parentElement === questions);
    expect(asked.map((li) => li.textContent)).toEqual([
      expect.stringContaining("which branch?"),
      expect.stringContaining("may I publish?"),
    ]);
    const thread = within(panel).getByRole("region", {
      name: "Comments (1)",
    });
    expect(
      within(thread)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([expect.stringContaining("looks close")]);
    const done = within(questions).getByRole("listitem", {
      name: "which branch?",
    });
    // Answered, it opens folded to its line (DL-613).
    unfold("question by planner", done);
    expect(
      within(within(done).getByRole("list", { name: "Replies" })).getByText(
        "main",
      ),
    ).toBeTruthy();
    expect(within(panel).getByText("drafted the page")).toBeTruthy();
    // ONE box, pinned under the thread, replying to the open question.
    expect(within(panel).getAllByRole("textbox")).toEqual([
      within(panel).getByLabelText(BOX),
    ]);
    expect(within(thread).queryByRole("textbox")).toBeNull();
    expect(within(questions).queryByRole("textbox")).toBeNull();
    // A reply is a comment: nothing on the card says "answer".
    expect(panel.textContent).not.toMatch(/answer/i);
  });

  it("writes a comment instead, and replies again from a question's Reply", async () => {
    const answer = vi.fn();
    renderPanel(answer);
    const panel = screen.getByRole("region", { name: /draft/ });
    const box = screen.getByLabelText(BOX);
    fireEvent.change(box, { target: { value: "a reply" } });

    fireEvent.click(
      within(panel).getByRole("button", { name: "Comment instead" }),
    );
    const comment = within(panel).getByRole("textbox", { name: "Comment" });
    expect(document.activeElement).toBe(comment);
    expect((comment as HTMLTextAreaElement).value).toBe("");
    expect(within(panel).getAllByRole("textbox")).toHaveLength(1);

    const open = within(panel).getByRole("listitem", {
      name: "may I publish?",
    });
    fireEvent.click(within(open).getByRole("button", { name: "Reply" }));
    const back = within(panel).getByLabelText(BOX) as HTMLTextAreaElement;
    expect(document.activeElement).toBe(back);
    // Each keeps its own text.
    expect(back.value).toBe("a reply");
    expect(answer).not.toHaveBeenCalled();
  });

  it("moves to a question a push names, even after the reader chose a comment", () => {
    const props = {
      client: clientWith(vi.fn()),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const view = render(<KanbanCardDetail card={boardCard()} {...props} />);
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    expect(screen.getByLabelText("Comment")).toBeTruthy();
    view.rerender(
      <KanbanCardDetail
        card={boardCard()}
        focusQuestionId={FOLLOW_Q}
        {...props}
      />,
    );
    expect(document.activeElement).toBe(
      screen.getByLabelText("Your reply to: Show it in the title bar?"),
    );
  });

  it.each([
    [
      "an empty comment box turns to reply to it",
      "",
      "Your reply to: may I publish?",
    ],
    ["a comment being typed stays a comment", "half a comment", "Comment"],
  ])("a question that arrives on an open card: %s", (_case, typed, boxName) => {
    const props = {
      client: clientWith(vi.fn()),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    // Read before its question was written: no question yet.
    const early = { ...card(), questions: [] };
    const view = render(<KanbanCardDetail card={early} {...props} />);
    openPinnedBox();
    const comment = screen.getByLabelText("Comment");
    if (typed !== "") fireEvent.change(comment, { target: { value: typed } });
    view.rerender(<KanbanCardDetail card={card()} {...props} />);
    expect((screen.getByLabelText(boxName) as HTMLTextAreaElement).value).toBe(
      typed,
    );
    expect(screen.getAllByRole("textbox")).toHaveLength(1);
  });

  it("folds away with its arrow and comes back with the text it held", () => {
    renderPanel(vi.fn());
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "half a thought" } });
    const arrow = screen.getByTestId("composer-fold");
    expect(arrow.getAttribute("aria-label")).toBe("Hide comment box");
    // A press never takes focus from the box.
    expect(fireEvent.mouseDown(arrow)).toBe(false);
    fireEvent.click(arrow);
    expect(box.closest("[data-composer-body]")?.hasAttribute("hidden")).toBe(
      true,
    );
    // Its line stays, with the way back.
    expect(arrow.getAttribute("aria-label")).toBe("Show comment box");
    expect(screen.getByText("Your reply")).toBeTruthy();
    fireEvent.click(arrow);
    expect(box.closest("[data-composer-body]")?.hasAttribute("hidden")).toBe(
      false,
    );
    expect(box.value).toBe("half a thought");
  });

  it("opens with focus on the card itself and its box folded (DL-605 item 3)", async () => {
    render(
      <KanbanCardDetail
        card={card()}
        client={clientWith(vi.fn())}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    const panel = screen.getByRole("region", { name: /draft/ });
    await waitFor(() => expect(document.activeElement).toBe(panel));
    expect(
      screen.getByTestId("composer-fold").getAttribute("aria-expanded"),
    ).toBe("false");
  });

  it("submitting calls the client with card, question, text and whom it goes to, then reports the answer", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    const { onAnswered } = renderPanel(answer);

    fireEvent.change(screen.getByLabelText(BOX), {
      target: { value: "yes, publish" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });

    // Whoever asked, then the default recipients (DL-554 item 1).
    expect(answer).toHaveBeenCalledWith(CARD_ID, OPEN_Q, "yes, publish", [
      "builder",
      ...DEFAULT_TO,
    ]);
    expect(onAnswered).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status").textContent).toBe(
      "Reply sent. Run completed.",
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

    expect(answer).toHaveBeenCalledWith(CARD_ID, OPEN_Q, "go", [
      "builder",
      ...DEFAULT_TO,
    ]);
  });

  it("a 409 renders an alert carrying the server's message and keeps the text", async () => {
    const answer = vi.fn().mockRejectedValue({
      error: 'run "r1" is not waiting at step "draft" (gate answered)',
    });
    const { onAnswered } = renderPanel(answer);
    const box = screen.getByLabelText(BOX);

    fireEvent.change(box, { target: { value: "late" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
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
    const send = screen.getByRole("button", { name: "Send reply" });
    expect(send.getAttribute("aria-disabled")).toBe("true");
    await act(async () => {
      fireEvent.keyDown(screen.getByLabelText(BOX), {
        key: "Enter",
        ctrlKey: true,
      });
      // Pressed, it says it cannot send, and sends nothing.
      fireEvent.click(send);
    });
    expect(answer).not.toHaveBeenCalled();
  });
});

describe("an unsent answer is kept", () => {
  const Q_BOX = "Your reply to: Which name should the release use?";
  const FOLLOW_BOX = "Your reply to: Show it in the title bar?";
  const value = (label: string) =>
    (screen.getByLabelText(label) as HTMLTextAreaElement).value;

  const replyTo = (name: string) =>
    fireEvent.click(
      within(screen.getByRole("listitem", { name })).getByRole("button", {
        name: "Reply",
      }),
    );

  it("through closing the card and opening it again, each question's its own", () => {
    renderPanel(vi.fn(), boardCard());
    fireEvent.change(screen.getByLabelText(Q_BOX), {
      target: { value: "Fjord, because" },
    });
    replyTo("Show it in the title bar?");
    fireEvent.change(screen.getByLabelText(FOLLOW_BOX), {
      target: { value: "yes" },
    });

    // The card closed: its panel is gone, and the page with it on a relaunch.
    cleanup();
    expect(screen.queryByLabelText(Q_BOX)).toBeNull();
    renderPanel(vi.fn(), boardCard());
    expect(value(Q_BOX)).toBe("Fjord, because");
    expect(
      screen
        .getByRole("button", { name: "Send reply" })
        .hasAttribute("aria-disabled"),
    ).toBe(false);
    replyTo("Show it in the title bar?");
    expect(value(FOLLOW_BOX)).toBe("yes");
  });

  it("apart from every other card's", () => {
    renderPanel(vi.fn(), boardCard());
    fireEvent.change(screen.getByLabelText(Q_BOX), {
      target: { value: "Fjord" },
    });
    cleanup();
    renderPanel(vi.fn(), { ...boardCard(), id: "hylla.work@main/card/other" });
    expect(value(Q_BOX)).toBe("");
  });

  it("through a send the computer never got", async () => {
    const answer = vi
      .fn()
      .mockRejectedValue(new RemoteNotConnected("hylla_card_answer"));
    renderPanel(answer, boardCard());
    fireEvent.change(screen.getByLabelText(Q_BOX), {
      target: { value: "Fjord" },
    });
    await act(async () => {
      fireEvent.keyDown(screen.getByLabelText(Q_BOX), {
        key: "Enter",
        ctrlKey: true,
      });
    });
    expect(screen.getByRole("alert").textContent).toContain("The link is down");
    cleanup();
    renderPanel(vi.fn(), boardCard());
    expect(value(Q_BOX)).toBe("Fjord");
  });

  it("until it is sent, and no longer", async () => {
    const answer = vi.fn().mockResolvedValue(boardOutcome);
    renderPanel(answer, boardCard());
    fireEvent.change(screen.getByLabelText(Q_BOX), {
      target: { value: "Fjord" },
    });
    expect(keptTexts()).toBe(1);
    await act(async () => {
      fireEvent.keyDown(screen.getByLabelText(Q_BOX), {
        key: "Enter",
        ctrlKey: true,
      });
    });
    expect(answer).toHaveBeenCalledWith(BOARD_ID, FIRST_Q, "Fjord", [
      "orchestrator",
      ...DEFAULT_TO,
    ]);
    expect(keptTexts()).toBe(0);
    // The board has not re-read yet: the same open question holds no old text.
    cleanup();
    renderPanel(vi.fn(), boardCard());
    expect(value(Q_BOX)).toBe("");
  });

  it("until the developer deletes it themselves", () => {
    renderPanel(vi.fn(), boardCard());
    const box = screen.getByLabelText(Q_BOX);
    fireEvent.change(box, { target: { value: "Fjord" } });
    fireEvent.change(box, { target: { value: "" } });
    expect(keptTexts()).toBe(0);
  });

  it("under the card and the question it answers", () => {
    expect(answerDraftKey(BOARD_ID, FIRST_Q)).not.toBe(
      answerDraftKey(BOARD_ID, FOLLOW_Q),
    );
    // An id may hold the separator; two pairs must never share a key.
    expect(answerDraftKey("a:b", "c")).not.toBe(answerDraftKey("a", "b:c"));
  });
});

describe("the keyboard shortcut hint", () => {
  const HINT = "Ctrl+Enter or ⌘+Enter sends.";
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("shows on the desktop build and describes the box, replying or commenting", () => {
    renderPanel(vi.fn());
    const described = (form: string, name: string, to: string) => {
      const hint = within(screen.getByTestId(form)).getByText(HINT);
      // Who it goes to, then the keys that send it.
      const ids = (
        screen.getByLabelText(name).getAttribute("aria-describedby") ?? ""
      ).split(" ");
      expect(ids.map((id) => document.getElementById(id)?.textContent)).toEqual(
        [to, HINT],
      );
      expect(ids[1]).toBe(hint.id);
    };
    described("kanban-answer-form", BOX, `To builder and ${DEFAULT_TO[0]}`);
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    described("kanban-comment-form", "Comment", `To ${DEFAULT_TO[0]}`);
  });

  it("is absent on the phone build, which has no such keys, at any width", () => {
    vi.stubEnv("MODE", "mobile");
    renderPanel(vi.fn());
    expect(screen.queryByText(HINT)).toBeNull();
    // Nothing is left pointing at a hint that is not there: only at who the
    // reply goes to.
    expect(
      (screen.getByLabelText(BOX).getAttribute("aria-describedby") ?? "")
        .split(" ")
        .map((id) => document.getElementById(id)?.textContent),
    ).toEqual([`To builder and ${DEFAULT_TO[0]}`]);
    expect(screen.getByTestId("kanban-card-detail").textContent).not.toMatch(
      /Ctrl|⌘|Cmd/,
    );
  });
});

// DL-521 item 11: an agent often asks the card's one question in the card's
// own words. Shown as asked, the question's outlined box around the answer
// held a second copy of the header and of "About this card".
describe("a card shows its header and its details once", () => {
  const TITLE = "Phone files and keys: 11 small design choices";
  const BODY = "Eleven choices, one picture each.";
  const ASKS_THE_CARD = "The card above is the question.";
  function askedInItsOwnWords(): KanbanFreeCard {
    return {
      ...boardCard(),
      title: TITLE,
      body: BODY,
      questions: [
        {
          id: FIRST_Q,
          author: "orchestrator",
          title: TITLE,
          body: BODY,
          caused_by: null,
          answers: [],
        },
      ],
    };
  }

  it("shows an unreadable question as a named alert without substitute words", () => {
    const card = askedInItsOwnWords();
    Object.assign(card.questions[0], {
      title: null,
      body: "",
      error: `Cannot read question ${FIRST_Q}.`,
    });
    renderPanel(vi.fn(), card);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(FIRST_Q);
    expect(alert.textContent).not.toContain(BODY);
    expect(screen.getByText(/Question · Unreadable/)).toBeTruthy();
    expect(
      document.querySelector(`[data-question-id="${FIRST_Q}"] h3`),
    ).toBeNull();
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
  });

  it("keeps a draft on an unreadable question without offering to send it", () => {
    const card = askedInItsOwnWords();
    Object.assign(card.questions[0], {
      error: `Cannot read question ${FIRST_Q}.`,
    });
    const key = `hylla:field-draft:${answerDraftKey(card.id, FIRST_Q)}`;
    kept.setItem(key, "Keep this answer until the question can be read.");
    renderPanel(vi.fn(), card);
    expect(screen.getByRole("alert").textContent).toContain(FIRST_Q);
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
    expect(kept.getItem(key)).toBe(
      "Keep this answer until the question can be read.",
    );
  });

  it.each([
    { unreadable: true, answered: false, otherOpen: false, canReply: false },
    { unreadable: false, answered: true, otherOpen: false, canReply: false },
    { unreadable: true, answered: false, otherOpen: true, canReply: true },
  ])("names reply availability on a gone card: %j", (state) => {
    const card = askedInItsOwnWords();
    if (state.unreadable)
      card.questions[0].error = "Cannot read this question.";
    if (state.answered) {
      card.questions[0].answers = [
        {
          id: "hylla.work@main/answer/done",
          author: "developer",
          body: "Yes.",
        },
      ];
    }
    if (state.otherOpen) {
      card.questions.push({
        ...card.questions[0],
        id: "hylla.work@main/question/other-open",
        title: "Another choice?",
        body: "Another choice?",
        error: undefined,
        answers: [],
      });
    }
    renderPanel(vi.fn(), card, vi.fn(), true);
    expect(
      screen
        .getByTestId("kanban-card-gone")
        .textContent?.includes("An archived card can still save a reply."),
    ).toBe(state.canReply);
  });

  it("suppresses both words of an unreadable question even when stale words remain", () => {
    const card = askedInItsOwnWords();
    Object.assign(card.questions[0], {
      title: "Unreadable old title",
      body: "Unreadable old body",
      error: "Cannot read this question.",
    });
    expect(questionShown(card.questions[0], card)).toEqual({
      headline: null,
      detail: null,
    });
  });

  it("does not add an empty question heading when the card carries its words", () => {
    renderPanel(vi.fn(), askedInItsOwnWords());
    expect(
      document.querySelector(`[data-question-id="${FIRST_Q}"] h3`),
    ).toBeNull();
  });

  it("suppresses an untitled question whose whole body is the card body", () => {
    const card = askedInItsOwnWords();
    card.questions[0].title = null;
    expect(questionShown(card.questions[0], card)).toEqual({
      headline: null,
      detail: null,
    });
  });

  it("uses the title fallback for whitespace-only card bodies", () => {
    const card = askedInItsOwnWords();
    card.body = " \n\t ";
    card.questions[0].body = TITLE;
    expect(questionShown(card.questions[0], card)).toEqual({
      headline: null,
      detail: null,
    });
  });

  it("draws a blank-body automatic question title once", async () => {
    const card = askedInItsOwnWords();
    card.body = "";
    card.questions[0].body = TITLE;
    renderPanel(vi.fn(), card);
    const panel = screen.getByRole("region", { name: TITLE });
    expect(within(panel).getAllByText(TITLE)).toHaveLength(1);
    expect(within(panel).queryByText("Full question")).toBeNull();
  });

  it("draws one header, one title and one Details", async () => {
    renderPanel(vi.fn(), askedInItsOwnWords());
    const panel = screen.getByRole("region", { name: TITLE });
    await within(panel).findByText(BODY);
    expect(panel.querySelectorAll('[data-slot="card-header"]')).toHaveLength(1);
    expect(within(panel).getAllByText(TITLE)).toHaveLength(1);
    expect(within(panel).getAllByText(BODY)).toHaveLength(1);
    expect(within(panel).getAllByText("Details")).toHaveLength(1);
    expect(within(panel).queryByText("Full question")).toBeNull();
  });

  it("names the answer box after the card it answers, so nothing is lost to a screen reader", () => {
    renderPanel(vi.fn(), askedInItsOwnWords());
    expect(
      screen.getByRole("textbox", { name: `Your reply to: ${TITLE}` }),
    ).toBeTruthy();
    expect(
      screen.getByRole("listitem", { name: TITLE }).dataset.questionId,
    ).toBe(FIRST_Q);
  });

  // DL-559 item 3: the question once and one reply box. No block pointing
  // back at the card, no panel around the question, no "Reply to" header
  // restating it, and no fold over nothing.
  it("shows the question once, with one reply box and nothing pointing back at it", async () => {
    renderPanel(vi.fn(), askedInItsOwnWords());
    const panel = screen.getByRole("region", { name: TITLE });
    await within(panel).findByText(BODY);
    const item = screen.getByRole("listitem", { name: TITLE });
    expect(within(item).queryByText(ASKS_THE_CARD)).toBeNull();
    expect(panel.textContent).not.toContain(ASKS_THE_CARD);
    // No outlined panel of its own: drawn in a box, it read as the question
    // a second time.
    expect(item.className).not.toMatch(/\bborder\b/);
    // Its line says what it is; with its reply box pinned below and nothing
    // under the line, there is nothing to fold.
    expect(item.textContent).toContain("Question · Open · asked by");
    expect(
      within(item).queryByRole("button", { name: /^(Show|Hide) question by/ }),
    ).toBeNull();
    // Its details are still on request, as every entry's are.
    expect(
      within(item).getByRole("button", { name: /^Details of question by/ }),
    ).toBeTruthy();
    expect(within(item).queryByTestId("kanban-replying-here")).toBeNull();
    // One box, which does not restate the question.
    const form = screen.getByTestId("kanban-answer-form");
    expect(form.textContent).not.toMatch(/Reply to/);
    expect(form.textContent).toContain("Your reply");
    expect(screen.getAllByRole("textbox")).toHaveLength(1);
    // Still one title and one Details on the card.
    expect(within(panel).getAllByText(TITLE)).toHaveLength(1);
    expect(within(panel).getAllByText(BODY)).toHaveLength(1);
  });

  it("still shows a question's own words where they differ from the card's", async () => {
    const shown = askedInItsOwnWords();
    shown.questions[0].body = "Pick one per picture.";
    renderPanel(vi.fn(), shown);
    const panel = screen.getByRole("region", { name: TITLE });
    expect(within(panel).getAllByText(TITLE)).toHaveLength(1);
    expect(within(panel).getByText("Full question")).toBeTruthy();
    await within(panel).findByText("Pick one per picture.");
  });

  it("points at the card only when the question has no headline of its own", async () => {
    const shown = askedInItsOwnWords();
    shown.questions[0].title = "Which picture first?";
    renderPanel(vi.fn(), shown);
    const item = screen.getByRole("listitem", { name: "Which picture first?" });
    expect(within(item).queryByText(ASKS_THE_CARD)).toBeNull();
  });
});

describe("KanbanCardDetail on a board card", () => {
  it("is headed by the card's title and column, never a run", () => {
    renderPanel(vi.fn(), boardCard());
    const panel = screen.getByRole("region", { name: "Release name" });
    expect(panel.getAttribute("data-card-kind")).toBe("board");
    // No declaration handed in: the id reads as words, never raw.
    expect(panel.textContent).toContain(
      "In Waiting on human · branch work/release",
    );
    expect(panel.textContent).not.toContain("waiting_on_human");
    expect(panel.textContent).not.toContain("Run ");
    // An empty thread on a board card is not spelled out.
    expect(panel.textContent).not.toContain("No comments.");
    expect(panel.textContent).not.toContain("No outcome yet.");
  });

  it("names the card's column by its declared label, on a board card and on a run's", () => {
    const columns = [
      { name: "waiting_on_human", label: "Waiting on you", position: 0 },
      { name: "review", label: "In review", position: 1 },
    ];
    const props = {
      client: clientWith(vi.fn()),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
      columns,
    };
    const { rerender } = render(
      <KanbanCardDetail card={boardCard()} {...props} />,
    );
    expect(
      screen.getByRole("region", { name: "Release name" }).textContent,
    ).toContain("In Waiting on you · branch work/release");
    rerender(<KanbanCardDetail card={card()} {...props} />);
    expect(screen.getByRole("region", { name: /draft/ }).textContent).toContain(
      "Run r1 · In review",
    );
  });

  it("keeps its title the top heading over every heading in its text", async () => {
    const shown = boardCard();
    shown.body = "# Plan\n\n## Steps\n\nThe body ends.";
    shown.comments = [
      { id: "c1", author: "builder", body: "# Note\n\nThe comment ends." },
    ];
    shown.questions = [
      {
        id: FIRST_Q,
        author: "orchestrator",
        title: "# Which name?",
        body: "# Why\n\nThe detail ends.",
        caused_by: null,
        answers: [
          {
            id: "a1",
            author: "developer",
            body: "# Fjord\n\nThe answer ends.",
          },
        ],
      },
    ];
    renderPanel(vi.fn(), shown);
    const panel = screen.getByRole("region", { name: "Release name" });
    for (const end of [
      "The body ends.",
      "The comment ends.",
      "The detail ends.",
      "The answer ends.",
    ])
      await within(panel).findByText(end);

    const headings = [
      ...panel.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6"),
    ].map((h) => ({
      level: Number(h.tagName[1]),
      words: h.textContent ?? "",
      markdown: h.hasAttribute("data-markdown-heading"),
      // Under the title's panel size: a section title (DL-598).
      small: h.className.split(/\s+/).includes("text-section"),
    }));
    // The title leads, and nothing after it ranks with or above it.
    expect(headings[0]).toMatchObject({ level: 2, words: "Release name" });
    expect(headings.slice(1).filter((h) => h.level <= 2)).toEqual([]);
    // Heading order: never more than one level deeper than the one before.
    headings.slice(1).forEach((h, i) => {
      expect(h.level, h.words).toBeLessThanOrEqual(headings[i].level + 1);
    });
    // Each Markdown heading sits one level under the heading it is shown
    // under: the questions lead the card at its sections' level.
    expect(
      headings.filter((h) => h.markdown).map((h) => [h.words, h.level]),
    ).toEqual([
      ["Plan", 3],
      ["Steps", 4],
      ["Why", 4],
      ["Fjord", 4],
      ["Note", 4],
    ]);
    expect(headings.filter((h) => h.markdown && !h.small)).toEqual([]);
    // A heading in a question's one line is only its words.
    expect(
      screen.getByRole("heading", { level: 3, name: "Which name?" }),
    ).toBeTruthy();
  });

  it("places text that starts below `#` by its own top heading, skipping no level", async () => {
    const shown = boardCard();
    shown.body = "## Why\n\n### Detail\n\nThe body ends.";
    shown.comments = [
      { id: "c1", author: "builder", body: "### Note\n\nThe comment ends." },
    ];
    shown.questions = [
      {
        id: FIRST_Q,
        author: "orchestrator",
        title: "Which name?",
        body: "## Why\n\nThe detail ends.",
        caused_by: null,
        answers: [
          {
            id: "a1",
            author: "developer",
            body: "#### Fjord\n\nThe answer ends.",
          },
        ],
      },
    ];
    renderPanel(vi.fn(), shown);
    const panel = screen.getByRole("region", { name: "Release name" });
    for (const end of [
      "The body ends.",
      "The comment ends.",
      "The detail ends.",
      "The answer ends.",
    ])
      await within(panel).findByText(end);

    const headings = [
      ...panel.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6"),
    ].map((h) => ({
      level: Number(h.tagName[1]),
      words: h.textContent ?? "",
      markdown: h.hasAttribute("data-markdown-heading"),
      // Under the title's panel size: a section title (DL-598).
      small: h.className.split(/\s+/).includes("text-section"),
    }));
    expect(headings[0]).toMatchObject({ level: 2, words: "Release name" });
    headings.slice(1).forEach((h, i) => {
      expect(h.level, h.words).toBeLessThanOrEqual(headings[i].level + 1);
    });
    expect(
      headings.filter((h) => h.markdown).map((h) => [h.words, h.level]),
    ).toEqual([
      ["Why", 3],
      ["Detail", 4],
      ["Why", 4],
      ["Fjord", 4],
      ["Note", 4],
    ]);
    expect(headings.filter((h) => h.markdown && !h.small)).toEqual([]);
  });

  it("leads each question with one line and keeps the rest folded behind the one fold arrow", () => {
    renderPanel(vi.fn(), boardCard());
    const first = screen.getByRole("listitem", {
      name: "Which name should the release use?",
    });
    const arrow = within(first).getByRole("button", {
      name: "Show full question Which name should the release use?",
    });
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    const rest = within(first).getByText("Fjord or Lagom.");
    expect(rest.closest("[hidden]")).not.toBe(null);
    fireEvent.click(arrow);
    expect(rest.closest("[hidden]")).toBe(null);
    // A titled question keeps its title as the headline and its body on request.
    const follow = screen.getByRole("listitem", {
      name: "Show it in the title bar?",
    });
    expect(
      within(follow).getByText("The window title has room for it."),
    ).toBeTruthy();
  });

  // A summary is named by its words; two named alike leave a screen reader's
  // list of controls unable to say which question each one opens.
  // WebKit joins a name built from several elements with a space, so a
  // visible span plus a hidden ": …" span was heard as "question : …". The
  // name is the summary's words then the question's heading, nothing between.
  it("names each full question's arrow after its own question", () => {
    renderPanel(vi.fn(), boardCard());
    const arrows = screen.getAllByRole("button", {
      name: /^Show full question/,
    });
    // Named by its words then the question's heading, as shown: rendered
    // Markdown, never its marks.
    const names = arrows.map((s) =>
      (s.getAttribute("aria-labelledby") ?? "")
        .split(" ")
        .map((id) => document.getElementById(id)?.textContent ?? "")
        .join(" "),
    );
    expect(names).toEqual([
      "Show full question Which name should the release use?",
      "Show full question Show it in the title bar?",
    ]);
    // Opened, it says so in its name too.
    fireEvent.click(arrows[0]);
    expect(
      screen.getByRole("button", {
        name: "Hide full question Which name should the release use?",
      }),
    ).toBe(arrows[0]);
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
      "Your reply to: Which name should the release use?",
    );
    fireEvent.change(box, { target: { value: "Fjord" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });

    expect(answer).toHaveBeenCalledWith(BOARD_ID, FIRST_Q, "Fjord", [
      "orchestrator",
      ...DEFAULT_TO,
    ]);
    expect(onAnswered).toHaveBeenCalledTimes(1);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("Reply saved.");
    expect(document.activeElement).toBe(status);
  });

  // Focus lands on "Reply saved.", so its ring is seen. Drawn on the box's
  // edge it hugged the words and crossed the header's rule into the heading
  // under it. Inside the box, with room at its sides and above and below, it
  // clears both. The compiler says what each class draws.
  it("rings the saved line clear of its words and of the heading under it", async () => {
    const answer = vi.fn().mockResolvedValue(boardOutcome);
    renderPanel(answer, boardCard());
    fireEvent.change(
      screen.getByLabelText(
        "Your reply to: Which name should the release use?",
      ),
      { target: { value: "Fjord" } },
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    const status = screen.getByTestId("kanban-answer-status");
    expect(status.textContent).toBe("Reply saved.");
    expect({
      ...(await ringOf(status)),
      blockRoom: await hasBlockRoom(status),
    }).toEqual({
      ring: true,
      offset: "inside",
      sideRoom: true,
      blockRoom: true,
    });
  }, 60_000);
});

describe("deleting a card", () => {
  const DELETE = "Delete card";
  const CONFIRM = "Delete “Release name”?";

  it("is offered on a board card and never on a run's card", () => {
    renderPanel(vi.fn());
    expect(screen.queryByRole("button", { name: "Card actions" })).toBeNull();
    cleanup();
    renderPanel(vi.fn(), boardCard());
    expect(screen.getByRole("button", { name: "Card actions" })).toBeTruthy();
  });

  it("never takes focus when the panel opens", async () => {
    renderPanel(vi.fn(), {
      ...boardCard(),
      questions: [],
    });
    const panel = screen.getByRole("region", { name: "Release name" });
    await waitFor(() => expect(document.activeElement).toBe(panel));
  });

  // DL-610 item 1: one "⋯" at the right of the card's one bar, and nothing
  // that changes the card anywhere else on it.
  it("sits at the right of the card's one bar, one ⋯, and nowhere else", async () => {
    renderPanel(vi.fn(), boardCard());
    const panel = screen.getByRole("region", { name: "Release name" });
    const header = panel.querySelector<HTMLElement>(
      '[data-slot="card-header"]',
    );
    if (header === null) throw new Error("no card header");
    expect(within(header).getAllByRole("button")).toEqual(
      ["Back", "Release name", "Card actions"].map((name) =>
        within(header).getByRole("button", { name }),
      ),
    );
    const body = screen.getByTestId("kanban-card-body");
    expect(
      [...body.querySelectorAll("button, summary")]
        .map((b) => b.getAttribute("aria-label") ?? b.textContent ?? "")
        .filter((name) => /delete|archive|card actions/i.test(name)),
    ).toEqual([]);
    fireEvent.keyDown(screen.getByRole("button", { name: "Card actions" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    expect(
      [...menu.querySelectorAll('[role^="menuitem"]')].map(
        (row) => row.textContent,
      ),
    ).toEqual([
      "Move left",
      "Move right",
      "Move to…",
      "Pin to top",
      "Put under a card…",
      "Archive…",
      "Delete…",
    ]);
  });

  it("one press deletes nothing: it asks, and Escape cancels", async () => {
    const remove = vi.fn();
    const { onDeleted, onClose } = renderPanel(vi.fn(), boardCard(), remove);
    await pickCardAction("Delete…");
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    expect(remove).not.toHaveBeenCalled();
    expect(onDeleted).not.toHaveBeenCalled();

    fireEvent.keyDown(ask, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(remove).not.toHaveBeenCalled();
    expect(onDeleted).not.toHaveBeenCalled();
    // Escape put the question away, not the card.
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("region", { name: "Release name" })).toBeTruthy();
  });

  it("asks first, and Cancel deletes nothing", async () => {
    const remove = vi.fn();
    const { onDeleted } = renderPanel(vi.fn(), boardCard(), remove);
    await pickCardAction("Delete…");

    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    expect(ask.textContent).toContain("You lose the card.");
    expect(ask.textContent).toContain(DELETE_TAKES);
    expect(ask.textContent).toContain("This can't be undone.");
    expect(ask.textContent).toContain(
      "On it now: 3 questions (2 still open) and 1 reply.",
    );
    // Cancel is the last button, nearest the thumb when they stack, and the
    // heavier one, at the same size; the gap keeps a short thumb off Delete.
    const buttons = within(ask).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(["Cancel", DELETE]);
    const footer = ask.querySelector('[data-slot="alert-dialog-footer"]');
    expect(footer?.className).toMatch(/\bflex-col-reverse\b/);
    expect(footer?.className).toMatch(/(^| )gap-4( |$)/);
    expect(buttons.map((b) => /\bfont-bold\b/.test(b.className))).toEqual([
      true,
      false,
    ]);
    // The filled button is the safe one. Delete, which stacks above it on a
    // phone, is outlined: the eye's first landing is never the destroyer.
    expect(
      buttons.map((b) => [
        b.getAttribute("data-variant"),
        b.getAttribute("data-size"),
      ]),
    ).toEqual([
      ["default", "touch"],
      ["outline", "touch"],
    ]);
    // The safe choice holds focus, so Enter never deletes by accident, and it
    // shows its ring though no key moved focus there.
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(ask).getByRole("button", { name: "Cancel" }),
      ),
    );
    expect(buttons[0].hasAttribute("data-focus-ring")).toBe(true);
    expect(buttons[1].hasAttribute("data-focus-ring")).toBe(false);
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
    await pickCardAction("Delete…");
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: DELETE }));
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

  it("asks about the delete while its question closes, never about an archive", async () => {
    // Held in its closing state, as a browser holds it while it fades out:
    // jsdom runs no animation, so the question's exit has one named here.
    const real = globalThis.getComputedStyle;
    const held = vi
      .spyOn(globalThis, "getComputedStyle")
      .mockImplementation((el, pseudo) => {
        const style = real.call(globalThis, el, pseudo);
        if (el.getAttribute("role") !== "alertdialog") return style;
        return new Proxy(style, {
          get(target, prop) {
            if (prop === "animationName")
              return el.getAttribute("data-state") === "closed"
                ? "leave"
                : "enter";
            const v = Reflect.get(target, prop, target);
            return typeof v === "function" ? v.bind(target) : v;
          },
        });
      });
    try {
      const remove = vi
        .fn()
        .mockRejectedValue({ error: "the card changed meanwhile" });
      renderPanel(vi.fn(), boardCard(), remove);
      await pickCardAction("Delete…");
      const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
      await act(async () => {
        fireEvent.click(within(ask).getByRole("button", { name: DELETE }));
      });
      expect(remove).toHaveBeenCalled();
      const closing = document.querySelector<HTMLElement>(
        '[role="alertdialog"][data-state="closed"]',
      );
      expect(closing).not.toBeNull();
      expect(closing?.textContent).toContain(CONFIRM);
      expect(closing?.textContent).toContain("This can't be undone.");
      expect(closing?.textContent).not.toMatch(/archive|leaves the board/i);
    } finally {
      held.mockRestore();
    }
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
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const { rerender } = render(
      <KanbanCardDetail card={boardCard()} {...props} />,
    );
    await pickCardAction("Delete…");
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });

    // A poll lands a comment and a new card version while the question is open.
    const later = boardCard();
    later.version = "v-later";
    later.comments = [
      { id: "hylla.work@main/comment/late", author: "agent", body: "wait" },
    ];
    rerender(<KanbanCardDetail card={later} {...props} />);
    expect(ask.textContent).toContain(
      "On it now: 3 questions (2 still open) and 1 reply.",
    );

    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: DELETE }));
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
      .mockRejectedValue({ error: 'still pointed at by "child"' });
    const { onDeleted } = renderPanel(vi.fn(), boardCard(), remove);
    await pickCardAction("Delete…");
    const ask = await screen.findByRole("alertdialog", { name: CONFIRM });
    await act(async () => {
      fireEvent.click(within(ask).getByRole("button", { name: DELETE }));
    });

    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Delete refused");
    expect(alert.textContent).toContain('still pointed at by "child"');
    expect(onDeleted).not.toHaveBeenCalled();
    expect(screen.getByRole("region", { name: "Release name" })).toBeTruthy();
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

  it("says the card holds none of them, in words", () => {
    expect(threadSummary(empty())).toBe("On it now: none of these.");
  });

  it("an empty card's question still says what a delete takes", async () => {
    renderPanel(vi.fn(), empty());
    await pickCardAction("Delete…");
    const ask = await screen.findByRole("alertdialog");
    expect(ask.textContent).toContain(
      "Its questions, replies, comments and outcomes go with it.",
    );
    expect(ask.textContent).toContain("On it now: none of these.");
  });

  it("counts each kind", () => {
    expect(threadSummary({ ...empty(), comments: [entry("c")] })).toBe(
      "On it now: 1 comment.",
    );
    expect(
      threadSummary({
        ...boardCard(),
        comments: [entry("c1"), entry("c2")],
        outcomes: [entry("o")],
      }),
    ).toBe(
      "On it now: 3 questions (2 still open), 1 reply, 2 comments and 1 outcome.",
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

describe("lostThread", () => {
  it("is false for the same thread and for one that grew", () => {
    const grown = boardCard();
    grown.comments = [{ id: "c", author: "a", body: "b" }];
    grown.questions[0].answers = [{ id: "a1", author: "a", body: "b" }];
    expect(lostThread(boardCard(), boardCard())).toBe(false);
    expect(lostThread(boardCard(), grown)).toBe(false);
  });

  it("is true when a question, an answer, a comment or an outcome is gone", () => {
    const whole = boardCard();
    whole.comments = [{ id: "c", author: "a", body: "b" }];
    whole.outcomes = [{ id: "o", author: "a", body: "b" }];
    const without = (edit: (c: KanbanFreeCard) => void): KanbanFreeCard => {
      const c = structuredClone(whole);
      edit(c);
      return c;
    };
    expect(
      [
        without((c) => {
          c.questions = c.questions.slice(1);
        }),
        without((c) => {
          c.questions[2].answers = [];
        }),
        without((c) => {
          c.comments = [];
        }),
        without((c) => {
          c.outcomes = [];
        }),
      ].map((now) => lostThread(whole, now)),
    ).toEqual([true, true, true, true]);
  });
});

describe("an answer that fails", () => {
  // The client's own deadline runs on these timers; real time still flows,
  // so the panel's own waits behave as they do in the app.
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });

  /** The card as the next board read returns it: a fresh object every read. */
  function answeredCard(): KanbanCard {
    const c = card();
    c.questions[1].answers = [
      { id: "hylla.work@main/answer/a2", author: "developer", body: "late" },
    ];
    return c;
  }

  function mount(answer: AnswerDesk, readCard?: () => unknown, notify = true) {
    const onStale = vi.fn();
    let shown: DetailCard = card();
    let readError: string | null = null;
    let linkUp = true;
    const props = {
      client: replyDesktop(answer, vi.fn(), {
        hylla_kanban_card: () => {
          if (readCard !== undefined) return readCard();
          if (readError !== null) {
            if (!linkUp) throw droppedInFlight();
            throw { error: readError };
          }
          return { card: shown, free_card: null };
        },
      }).client,
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
      onStale: notify ? onStale : undefined,
    };
    let reads = 3;
    let misses = 1;
    const view = render(
      <KanbanCardDetail
        card={shown}
        reads={reads}
        misses={misses}
        boardError={null}
        {...props}
      />,
    );
    // The box starts folded; the person opens it to write.
    openPinnedBox();
    /** The next board read landing, with `next` as the card it holds. */
    const show = (next: DetailCard) => {
      reads += 1;
      shown = next;
      readError = null;
      linkUp = true;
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
    const fail = (error: string, up: boolean, lightReadLanded = false) => {
      if (lightReadLanded) reads += 1;
      readError = error;
      linkUp = up;
      if (up) misses += 1;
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
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
  }

  /** Sends to a desktop that never answers, and waits out the client. */
  async function sendUnanswered(text: string) {
    await send(text);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
    });
  }

  it("a timeout reads the board again before showing any red", async () => {
    const { onStale } = mount(vi.fn(never));
    await sendUnanswered("late");

    expect(onStale).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking").textContent).toContain(
      "Checking",
    );
  });

  it.each([
    "run",
    "free",
  ] as const)("a full %s card read finds this answer even while the light thread is unchanged", async (kind) => {
    const read = vi.fn(() => ({
      card: kind === "run" ? answeredCard() : null,
      free_card:
        kind === "free"
          ? { ...boardCard(), id: CARD_ID, questions: answeredCard().questions }
          : null,
    }));
    const { show, onStale } = mount(vi.fn(never), read);
    await sendUnanswered("late");
    expect(onStale).toHaveBeenCalledTimes(1);
    await act(async () => show(card()));
    expect(read).toHaveBeenCalledTimes(1);
    expect(onStale).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking")).toBeTruthy();
  });

  it("a full answered read is safe without a refresh callback", async () => {
    const read = vi.fn(() => ({ card: answeredCard(), free_card: null }));
    const { show } = mount(vi.fn(never), read, false);
    await sendUnanswered("late");
    await act(async () => show(card()));
    expect(read).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking")).toBeTruthy();
  });

  it.each([
    "missing card",
    "missing question",
  ] as const)("a full read with %s reports uncertainty, not a read failure", async (missing) => {
    const read = vi.fn(() => ({
      card:
        missing === "missing card"
          ? null
          : {
              ...card(),
              questions: card().questions.filter((q) => q.id !== OPEN_Q),
            },
      free_card: null,
    }));
    const { show } = mount(vi.fn(never), read);
    await sendUnanswered("late");
    await act(async () => show(card()));
    expect(read).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("alert").textContent).toContain(
      "The desktop did not respond, so Hylla cannot tell if your reply was saved.",
    );
    expect(screen.getByRole("alert").textContent).not.toContain(
      "could not be read",
    );
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it.each([
    "answered",
    "failed",
  ] as const)("ignores an obsolete %s question read while the newer read is pending", async (result) => {
    let resolveOld!: (value: unknown) => void;
    let rejectOld!: (reason: unknown) => void;
    const read = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise((resolve, reject) => {
            resolveOld = resolve;
            rejectOld = reject;
          }),
      )
      .mockImplementationOnce(never);
    const { show, onStale } = mount(vi.fn(never), read);
    await sendUnanswered("late");
    await act(async () => show(card()));
    await act(async () => show(card()));
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => {
      if (result === "answered")
        resolveOld({ card: answeredCard(), free_card: null });
      else rejectOld({ error: "obsolete read refused" });
    });
    expect(onStale).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-answer-checking")).toBeTruthy();
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it("a timed-out answer the board then shows is simply answered", async () => {
    const { show } = mount(vi.fn(never));
    await sendUnanswered("late");

    act(() => show(answeredCard()));

    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    const item = screen.getByRole("listitem", { name: "may I publish?" });
    expect(item.textContent).toContain("Closed");
    expect(item.textContent).toContain("late");
    // Landed: the kept copy goes.
    await waitFor(() => expect(keptTexts()).toBe(0));
  });

  it("an answer sent again after no reply leaves nothing kept once it is saved", async () => {
    const answer = vi
      .fn()
      .mockImplementationOnce(never)
      .mockResolvedValue(outcome);
    const { show } = mount(answer);
    await sendUnanswered("late");
    // Only the answer itself is kept: nothing notes the send beside it.
    expect(keptTexts()).toBe(1);
    await act(async () => show(card()));

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(answer).toHaveBeenCalledTimes(2);
    expect(keptTexts()).toBe(0);
  });

  it("a timed-out answer the board does not show turns red and keeps the text", async () => {
    const { show } = mount(vi.fn(never));
    await sendUnanswered("late");

    await act(async () => show(card()));

    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    // One read without the answer does not settle it: it can still land.
    expect(alert.textContent).toContain(
      "No response yetThe desktop did not respond, so Hylla cannot tell if your reply was saved. Your text is kept.",
    );
    expect(alert.textContent).not.toMatch(/not arrive|does not show it/i);
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it("a timed-out answer stops checking when a board read fails with the link up", async () => {
    const { fail } = mount(vi.fn(never));
    await sendUnanswered("late");

    await act(async () => fail("500 /kanban_board: store locked", true));

    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(
      "No response yetThe desktop did not respond, and the board could not be read to check. Your text is kept.",
    );
    expect(alert.textContent).not.toMatch(/send it again/i);
    expect(alert.textContent).toContain("store locked");
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.value).toBe("late");
    expect(box.disabled).toBe(false);
    expect(
      screen
        .getByRole("button", { name: "Send reply" })
        .hasAttribute("aria-disabled"),
    ).toBe(false);
  });

  it("a question read that loses the link after a successful light refresh ends honestly without another event", async () => {
    const { fail } = mount(vi.fn(never));
    await sendUnanswered("late");
    await act(async () => fail("question read disconnected", false, true));

    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("No response yet");
    expect(screen.getByRole("alert").textContent).not.toMatch(
      /not sent|send it again/i,
    );
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it("another question's answer cannot settle this question's uncertain send", async () => {
    const { show } = mount(vi.fn(never));
    await sendUnanswered("late");
    const next = card();
    next.questions[0].answers = [
      { id: "another-answer", author: "developer", body: "late" },
    ];
    await act(async () => show(next));
    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("No response yet");
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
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
    // Held while it is checked, never disabled: disabled, WebKit takes focus
    // and the phone's keyboard from it.
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    expect(box.getAttribute("aria-busy")).toBe("true");
    expect(box.getAttribute("aria-readonly")).toBe("true");
    expect(box.disabled).toBe(false);
  });

  it("a refusal the board then shows answered leaves no error behind", async () => {
    const { onStale, show } = mount(
      vi.fn().mockRejectedValue({ error: "already answered" }),
    );
    await send("late");
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(onStale).toHaveBeenCalledTimes(1);

    act(() => show(answeredCard()));

    expect(screen.queryByRole("alert")).toBeNull();
    expect(
      screen.getByRole("listitem", { name: "may I publish?" }).textContent,
    ).toContain("Closed");
  });

  it("the error box closes on request and keeps the typed text", async () => {
    mount(vi.fn().mockRejectedValue({ error: "boom" }));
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
      vi.fn().mockRejectedValue(new RemoteNotConnected("hylla_card_answer")),
    );
    await send("late");

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(
      "The link is downThis device can't reach your computer right now. Your text is kept.",
    );
    // An earlier send of the same text may have landed.
    expect(alert.textContent).not.toMatch(/not sent|send it again/i);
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
    new RemoteError("disconnected", "link to the desktop closed (1006)");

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
    ).toContain("Closed");
  });

  it("an answer the board lacks after the link dropped never says Not sent", async () => {
    const { show } = mount(vi.fn().mockRejectedValue(droppedInFlight()));
    await send("late");

    await act(async () => show(card()));

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("No response yet");
    expect(alert.textContent).not.toContain("Not sent");
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "late",
    );
  });

  it("a link that was already down when sending says the link is down", async () => {
    mount(
      vi
        .fn()
        .mockRejectedValue(
          new RemoteError(
            "disconnected",
            "link to the desktop closed (1006): cannot run `hylla_card_answer`",
            undefined,
            true,
          ),
        ),
    );
    await send("late");

    expect(screen.getByRole("alert").textContent).toContain("The link is down");
  });

  it("a new attempt clears the last attempt's error", async () => {
    const answer = vi
      .fn()
      .mockRejectedValueOnce({ error: "boom" })
      .mockImplementationOnce(never);
    mount(answer);
    await send("late");
    expect(screen.getByRole("alert")).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });

    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("an answer just sent", () => {
  it("reads Closed with the words sent, before any board read holds it", async () => {
    renderPanel(vi.fn().mockResolvedValue(boardOutcome), boardCard());
    const item = screen.getByRole("listitem", {
      name: "Which name should the release use?",
    });
    fireEvent.change(
      screen.getByLabelText(
        "Your reply to: Which name should the release use?",
      ),
      { target: { value: "Fjord" } },
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(item.getAttribute("data-question-open")).toBe("false");
    expect(item.textContent).toContain(
      "Question · Closed · asked by orchestrator",
    );
    const replies = within(item).getByRole("list", { name: "Replies" });
    // Named as the board will name it, never a word of the screen's own.
    expect(within(replies).getByText(PERSON)).toBeTruthy();
    expect(within(replies).getByText("Fjord")).toBeTruthy();
    // Sent to whom it was addressed, and not yet delivered to any of them.
    expect(
      [...replies.querySelectorAll("[data-delivery-state]")].map(
        (line) => line.textContent,
      ),
    ).toEqual(["Not delivered to orchestrator and 1 more"]);
    // The other open question is still open, and the box moves on to it.
    expect(
      screen
        .getByRole("listitem", { name: "Show it in the title bar?" })
        .getAttribute("data-question-open"),
    ).toBe("true");
    expect(
      screen.getByLabelText("Your reply to: Show it in the title bar?"),
    ).toBeTruthy();
  });

  it("gives way to the board's own record of it once a read holds one", async () => {
    const props = {
      client: clientWith(vi.fn().mockResolvedValue(boardOutcome)),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const view = render(<KanbanCardDetail card={boardCard()} {...props} />);
    openPinnedBox();
    const name = "Which name should the release use?";
    fireEvent.change(screen.getByLabelText(`Your reply to: ${name}`), {
      target: { value: "Fjord" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    const read = boardCard();
    read.questions[0].answers = [
      { id: boardOutcome.answer_id, author: "developer", body: "Fjord" },
    ];
    view.rerender(<KanbanCardDetail card={read} {...props} />);
    expect(
      wordsOf(
        within(screen.getByRole("listitem", { name })).getByRole("list", {
          name: "Replies",
        }),
      ),
    ).toBe("developerTime not keptFjord");
  });
});

describe("answeredMessage", () => {
  it("names the run only when the answer resumed one", () => {
    expect(answeredMessage(boardOutcome)).toBe("Reply saved.");
    expect(answeredMessage(outcome)).toBe("Reply sent. Run completed.");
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

/**
 * A focused answer box raises the phone's keyboard, and iOS selects no text
 * outside a focused field: the first hold on the question would put the
 * keyboard away and select nothing. So the phone build opens a card with no
 * box focused, and the first hold selects.
 */
describe("opening a card on the phone build", () => {
  const Q_BOX = "Your reply to: Which name should the release use?";
  const FOLLOW_BOX = "Your reply to: Show it in the title bar?";
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  function open(focusQuestionId: string | null = null) {
    render(
      <KanbanCardDetail
        card={boardCard()}
        client={clientWith(vi.fn())}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
        focusQuestionId={focusQuestionId}
      />,
    );
    return screen.getByRole("region", { name: "Release name" });
  }

  it("focuses the panel and no answer box, so no keyboard comes up", async () => {
    vi.stubEnv("MODE", "mobile");
    const panel = open();
    await waitFor(() => expect(document.activeElement).toBe(panel));
    expect(document.activeElement).not.toBe(screen.getByLabelText(Q_BOX));
  });

  it.each([
    "mobile",
    "test",
  ])("a linked answer unfolds its question and takes focus in %s", async (mode) => {
    vi.stubEnv("MODE", mode);
    const props = {
      card: boardCard(),
      client: clientWith(vi.fn()),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const view = render(<KanbanCardDetail {...props} />);
    const before = document.querySelector('[data-entry-id="a9"]');
    expect(before?.closest("[hidden]")).not.toBeNull();
    // A browser does not focus what a hidden fold holds, though jsdom does:
    // the answer must already show when focus is sent to it.
    const hiddenWhenFocused: boolean[] = [];
    const realFocus = HTMLElement.prototype.focus;
    const focus = vi
      .spyOn(HTMLElement.prototype, "focus")
      .mockImplementation(function (this: HTMLElement, options) {
        if (this === before)
          hiddenWhenFocused.push(this.closest("[hidden]") !== null);
        realFocus.call(this, options);
      });
    view.rerender(<KanbanCardDetail {...props} focusQuestionId="a9" />);
    const answer = document.querySelector('[data-entry-id="a9"]');
    expect(answer).not.toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(answer));
    focus.mockRestore();
    expect(hiddenWhenFocused).toContain(false);
    expect(hiddenWhenFocused).not.toContain(true);
    expect(
      within(answer as HTMLElement)
        .getByText("yes")
        .closest("[hidden]"),
    ).toBeNull();
  });

  it("a tapped push lands on its question, not in the question's box", async () => {
    vi.stubEnv("MODE", "mobile");
    open(FOLLOW_Q);
    const item = screen.getByRole("listitem", {
      name: "Show it in the title bar?",
    });
    await waitFor(() => expect(document.activeElement).toBe(item));
    expect(document.activeElement).not.toBe(screen.getByLabelText(FOLLOW_BOX));
  });

  // DL-610 item 4: on a phone a card opens with the reply box closed, a
  // tapped push included; the question it names is still shown and marked.
  it("a tapped push leaves the reply box closed, its question marked", async () => {
    vi.stubEnv("MODE", "mobile");
    open(FOLLOW_Q);
    const item = screen.getByRole("listitem", {
      name: "Show it in the title bar?",
    });
    await waitFor(() => expect(document.activeElement).toBe(item));
    expect(
      screen.getByTestId("composer-fold").getAttribute("aria-expanded"),
    ).toBe("false");
    expect(
      document.querySelector("[data-composer-body]")?.hasAttribute("hidden"),
    ).toBe(true);
    expect(item.hasAttribute("data-question-linked")).toBe(true);
  });

  it("the box takes focus when the person taps it", async () => {
    vi.stubEnv("MODE", "mobile");
    const panel = open();
    await waitFor(() => expect(document.activeElement).toBe(panel));
    openPinnedBox();
    const box = screen.getByLabelText(Q_BOX);
    // A tap on a field is let through to it (`keepsTypingFocus`).
    expect(fireEvent.mouseDown(box)).toBe(true);
    act(() => box.focus());
    expect(document.activeElement).toBe(box);
  });

  it("the desktop build lands on the card, its box folded, and a pushed question opens its box with focus in it", async () => {
    const panel = open();
    await waitFor(() => expect(document.activeElement).toBe(panel));
    expect(
      screen.getByTestId("composer-fold").getAttribute("aria-expanded"),
    ).toBe("false");
    cleanup();
    open(FOLLOW_Q);
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByLabelText(FOLLOW_BOX)),
    );
  });
});

/**
 * Once the person has tapped into an answer box on a phone, the keyboard is
 * up. The panel and each question take focus themselves; a touch on their
 * text used to move focus to them and put the keyboard away.
 */
describe("touching the card's text while an answer is typed, on a phone", () => {
  const Q_BOX = "Your reply to: Which name should the release use?";
  const HEADLINE = "Which name should the release use?";
  const finger = (x: number, y: number) => ({
    touches: [{ clientX: x, clientY: y }],
    changedTouches: [{ clientX: x, clientY: y }],
  });
  const lifted = { touches: [], changedTouches: [{ clientX: 0, clientY: 0 }] };
  const headline = (panel: HTMLElement) =>
    within(panel).getByRole("heading", { name: HEADLINE });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllEnvs();
  });

  async function typing(mode: "mobile" | "desktop") {
    if (mode === "mobile") vi.stubEnv("MODE", "mobile");
    renderPanel(vi.fn(), boardCard());
    const box = screen.getByLabelText(Q_BOX) as HTMLTextAreaElement;
    const panel = screen.getByTestId("kanban-card-detail");
    // No build focuses a box by itself: the person moves into it.
    await waitFor(() => expect(document.activeElement).toBe(panel));
    act(() => box.focus());
    await waitFor(() => expect(document.activeElement).toBe(box));
    return { box, panel };
  }

  /** A finger's tap: down and up in one place. */
  const tap = (el: Element) => {
    fireEvent.touchStart(el, finger(100, 100));
    fireEvent.touchEnd(el, lifted);
  };

  // DL-495 item 6: as in other apps, a tap on the card's text puts the
  // keyboard away.
  it("a tap on the question's text, or on Show full question, lets the box go", async () => {
    for (const on of [
      (panel: HTMLElement) => headline(panel),
      (panel: HTMLElement) =>
        within(panel).getAllByText("Show full question")[0],
    ]) {
      const { box, panel } = await typing("mobile");
      tap(on(panel));
      expect(document.activeElement).not.toBe(box);
      cleanup();
    }
  });

  it("a tap on the header, its arrow, the box, the box's own line or Send keeps the box; a title click restores focus and toggles the fold", async () => {
    const { box, panel } = await typing("mobile");
    const header = panel.querySelector(
      '[data-slot="card-header"]',
    ) as HTMLElement;
    for (const el of [
      within(header).getByText("Release name"),
      screen.getByTestId("kanban-card-head-toggle"),
      box,
      within(panel).getAllByRole("button", { name: "Send reply" })[0],
      screen.getByText("Your reply"),
    ]) {
      tap(el);
      expect(document.activeElement, el.outerHTML.slice(0, 60)).toBe(box);
    }
    const title = screen.getByTestId("kanban-card-head-toggle");
    expect(panel.getAttribute("data-card-head")).toBe("hidden");
    for (const next of ["shown", "hidden"]) {
      // The title allows native selection. A plain click returns to typing
      // after the browser's default focus transfer, absent from jsdom.
      expect(fireEvent.mouseDown(title, { button: 0 })).toBe(true);
      act(() => title.focus());
      expect(document.activeElement).toBe(title);
      fireEvent.mouseUp(title, { button: 0 });
      fireEvent.click(title, { button: 0, detail: 1 });
      expect(document.activeElement).toBe(box);
      expect(panel.getAttribute("data-card-head")).toBe(next);
      expect(title.getAttribute("aria-expanded")).toBe(
        String(next === "shown"),
      );
    }
  });

  it("a tap on a key of the bar above the keyboard keeps the box", async () => {
    const { box } = await typing("mobile");
    render(<KeyboardBar />);
    act(() => box.focus());
    tap(screen.getByRole("toolbar", { name: "Keyboard keys" }));
    tap(screen.getByRole("button", { name: "Bold" }));
    expect(document.activeElement).toBe(box);
  });

  it("a scroll is not a tap: the box keeps focus", async () => {
    const { box, panel } = await typing("mobile");
    const text = headline(panel);
    fireEvent.touchStart(text, finger(100, 100));
    fireEvent.touchMove(text, finger(100, 60));
    fireEvent.touchEnd(text, lifted);
    expect(document.activeElement).toBe(box);
  });

  it("a press on a control still reaches it", async () => {
    const { panel } = await typing("mobile");
    // Not Send: its own press keeps focus in the box being written in, so it
    // prevents its press itself.
    expect(
      fireEvent.mouseDown(
        within(panel).getAllByRole("button", { name: "Add recipient" })[0],
      ),
    ).toBe(true);
    expect(
      fireEvent.mouseDown(
        screen.getByLabelText(
          "Your reply to: Which name should the release use?",
        ),
      ),
    ).toBe(true);
  });

  it("with a mouse the same press is left alone: it starts a selection", async () => {
    const { panel } = await typing("desktop");
    expect(fireEvent.mouseDown(headline(panel))).toBe(true);
  });

  it("a finger held on the text lets the box go, so the text can be selected", async () => {
    const { box, panel } = await typing("mobile");
    vi.useFakeTimers();
    const text = headline(panel);
    fireEvent.touchStart(text, finger(100, 100));
    act(() => {
      vi.advanceTimersByTime(HOLD_TO_SELECT_MS - 1);
    });
    expect(document.activeElement).toBe(box);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(document.activeElement).not.toBe(box);
  });

  it("a scroll is not a hold: the box keeps focus", async () => {
    const { box, panel } = await typing("mobile");
    vi.useFakeTimers();
    const text = headline(panel);

    fireEvent.touchStart(text, finger(100, 100));
    fireEvent.touchMove(text, finger(100, 60));
    act(() => {
      vi.advanceTimersByTime(HOLD_TO_SELECT_MS * 2);
    });
    expect(document.activeElement).toBe(box);
  });

  it("a hold on the box itself, or on a button, lets nothing go", async () => {
    const { box, panel } = await typing("mobile");
    vi.useFakeTimers();
    for (const target of [
      box,
      within(panel).getAllByRole("button", { name: "Send reply" })[0],
    ]) {
      fireEvent.touchStart(target, finger(100, 100));
      act(() => {
        vi.advanceTimersByTime(HOLD_TO_SELECT_MS * 2);
      });
      expect(document.activeElement).toBe(box);
      fireEvent.touchEnd(target, lifted);
    }
  });
});

describe("keptOn", () => {
  const DONE_Q = "hylla.work@main/question/q-done";
  const keep = (questionId: string, text: string) =>
    kept.setItem(
      `hylla:field-draft:${answerDraftKey(CARD_ID, questionId)}`,
      text,
    );

  it("lists text kept for a question nobody has answered", () => {
    keep(OPEN_Q, "yes, publish");
    expect(keptOn(card())).toEqual([
      {
        questionId: OPEN_Q,
        headline: "may I publish?",
        text: "yes, publish",
      },
    ]);
  });

  // The same words as the answer are the text having landed.
  it("leaves out kept text that is the answer its question now holds", () => {
    keep(DONE_Q, " main ");
    expect(keptOn(card())).toEqual([]);
  });

  it("lists kept text stranded on a question answered with other words", () => {
    keep(DONE_Q, "the release branch");
    expect(keptOn(card())).toEqual([
      {
        questionId: DONE_Q,
        headline: "which branch?",
        text: "the release branch",
      },
    ]);
  });

  it("lists text whose question the card no longer holds, under no headline", () => {
    keep("hylla.work@main/question/q-gone", "typed for a lost question");
    expect(keptOn(card())).toEqual([
      {
        questionId: "hylla.work@main/question/q-gone",
        headline: null,
        text: "typed for a lost question",
      },
    ]);
  });

  it("says the store could not be read, never that nothing is kept", async () => {
    keep(OPEN_Q, "yes, publish");
    await installUnopenedDrafts("the store is locked");
    expect(keptOn(card())).toBe(null);
  });
});

describe("an answer box opened on a kept answer", () => {
  it("puts the caret after the kept text, to carry on from where it stopped", async () => {
    const KEPT = "Fjord, because it is";
    kept.setItem(`hylla:field-draft:${answerDraftKey(CARD_ID, OPEN_Q)}`, KEPT);
    // WebKit leaves the caret before the first word of a box focused by
    // script; jsdom puts it after the last. The start is forced here so a
    // focus that places nothing reads as WebKit's.
    const focus = HTMLTextAreaElement.prototype.focus;
    const spy = vi
      .spyOn(HTMLTextAreaElement.prototype, "focus")
      .mockImplementation(function (this: HTMLTextAreaElement) {
        focus.call(this);
        this.setSelectionRange(0, 0);
      });
    try {
      // A tapped push naming the question opens its box with focus in it.
      render(
        <KanbanCardDetail
          card={card()}
          client={clientWith(vi.fn())}
          focusQuestionId={OPEN_Q}
          onAnswered={vi.fn()}
          onClose={vi.fn()}
          onDeleted={vi.fn()}
          onArchived={vi.fn()}
          onMoved={vi.fn()}
        />,
      );
      const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
      await waitFor(() => expect(document.activeElement).toBe(box));
      expect(box.value).toBe(KEPT);
      expect([box.selectionStart, box.selectionEnd]).toEqual([
        KEPT.length,
        KEPT.length,
      ]);
    } finally {
      spy.mockRestore();
    }
  });
});

describe("retained thread freshness", () => {
  it.each([
    "reply",
    "comment",
  ] as const)("a whitespace-only %s stays kept without sending, then sends real words", async (kind) => {
    const answer = vi.fn().mockResolvedValue(outcome);
    const comment = vi.fn().mockResolvedValue({ node_id: "comment/nonblank" });
    const desk = replyDesktop(answer, vi.fn(), { hylla_card_comment: comment });
    render(
      <KanbanCardDetail
        card={{ ...card(), thread_held: true }}
        client={desk.client}
        person={PERSON}
        recipientsDefault={DEFAULT_TO}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    openPinnedBox();
    if (kind === "comment") {
      fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    }
    const form = screen.getByTestId(
      `kanban-${kind === "reply" ? "answer" : "comment"}-form`,
    );
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: " \n\t " } });
    await act(async () => {
      fireEvent.submit(form);
    });
    expect(answer).not.toHaveBeenCalled();
    expect(comment).not.toHaveBeenCalled();
    expect(box.value).toBe(" \n\t ");
    expect(keptTexts()).toBe(1);
    fireEvent.change(box, { target: { value: "Real words" } });
    await act(async () => {
      fireEvent.submit(form);
    });
    expect(kind === "reply" ? answer : comment).toHaveBeenCalledTimes(1);
    if (kind === "comment") expect(box.value).toBe("");
    expect(keptTexts()).toBe(0);
  });

  it("a comment sent twice before the render sends once and keeps its words until success", async () => {
    let land!: (value: unknown) => void;
    const comment = vi.fn(
      () =>
        new Promise((resolve) => {
          land = resolve;
        }),
    );
    const desk = desktop({ hylla_card_comment: comment });
    render(
      <KanbanCardDetail
        card={{ ...card(), thread_held: true }}
        client={desk.client}
        person={PERSON}
        recipientsDefault={DEFAULT_TO}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    openPinnedBox();
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Send just once" } });
    await act(async () => {
      fireEvent.submit(form);
      fireEvent.submit(form);
      fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
    });
    expect(comment).toHaveBeenCalledTimes(1);
    expect(box.value).toBe("Send just once");
    expect(keptTexts()).toBe(1);
    await act(async () => land({ node_id: "comment/once" }));
    expect(box.value).toBe("");
    expect(keptTexts()).toBe(0);
  });

  it("refuses actual stale comment sends, keeps the input, then sends it once the thread is fresh", async () => {
    const comment = vi.fn().mockResolvedValue({ node_id: "comment/fresh" });
    const desk = desktop({ hylla_card_comment: comment });
    const props = {
      client: desk.client,
      person: PERSON,
      recipientsDefault: DEFAULT_TO,
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const fresh = { ...card(), thread_held: true };
    const view = render(<KanbanCardDetail card={fresh} {...props} />);
    openPinnedBox();
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const box = screen.getByRole("textbox", {
      name: "Comment",
    }) as HTMLTextAreaElement;
    const text = "Keep this comment until the latest thread arrives.";
    fireEvent.change(box, { target: { value: text } });
    const retained = { ...fresh, updated_seq: 5, thread_stale: true };
    view.rerender(<KanbanCardDetail card={retained} {...props} />);

    const notice = screen.getByTestId("kanban-thread-stale");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.closest("[hidden]")).toBeNull();
    expect(notice.textContent).toContain("Sending waits for the latest thread");
    expect(screen.getByRole("textbox", { name: "Comment" })).toBe(box);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send comment" }));
      fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
      fireEvent.submit(screen.getByTestId("kanban-comment-form"));
    });
    expect(comment).not.toHaveBeenCalled();
    expect(desk.calls("hylla_card_comment")).toEqual([]);
    expect(props.onAnswered).not.toHaveBeenCalled();
    expect(box.value).toBe(text);
    expect(keptTexts()).toBe(1);

    view.rerender(
      <KanbanCardDetail
        card={{ ...retained, thread_stale: false }}
        {...props}
      />,
    );
    expect(screen.queryByTestId("kanban-thread-stale")).toBeNull();
    await act(async () => {
      fireEvent.submit(screen.getByTestId("kanban-comment-form"));
    });
    expect(comment).toHaveBeenCalledTimes(1);
    expect(desk.calls("hylla_card_comment")).toEqual([
      {
        request: expect.objectContaining({
          card_id: CARD_ID,
          text,
          to: DEFAULT_TO,
        }),
      },
    ]);
    expect(box.value).toBe("");
    expect(keptTexts()).toBe(0);
  });

  it.each([
    "approve",
    "deny",
  ] as const)("refuses an actual stale settings %s, keeps the reason, then accepts the fresh decision", async (decision) => {
    const answer = vi.fn().mockResolvedValue(DECIDED);
    const desk = desktop({ hylla_card_answer: answer });
    const props = {
      client: desk.client,
      person: PERSON,
      recipientsDefault: DEFAULT_TO,
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const fresh = { ...settingsCard(), thread_held: true };
    const view = render(<KanbanCardDetail card={fresh} {...props} />);
    openPinnedBox();
    const form = screen.getByTestId("kanban-answer-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    const text = `Keep my ${decision} reason.`;
    fireEvent.change(box, { target: { value: text } });
    const retained = { ...fresh, updated_seq: 2, thread_stale: true };
    view.rerender(<KanbanCardDetail card={retained} {...props} />);

    const notice = screen.getByTestId("kanban-thread-stale");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.closest("[hidden]")).toBeNull();
    expect(notice.textContent).toContain("Sending waits for the latest thread");
    const buttonName = decision === "approve" ? "Approve" : "Deny";
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: buttonName }));
      if (decision === "deny") {
        fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
        fireEvent.submit(form);
      }
    });
    expect(answer).not.toHaveBeenCalled();
    expect(desk.calls("hylla_card_answer")).toEqual([]);
    expect(props.onAnswered).not.toHaveBeenCalled();
    expect(within(form).getByRole("textbox")).toBe(box);
    expect(box.value).toBe(text);
    expect(keptTexts()).toBe(1);

    view.rerender(
      <KanbanCardDetail
        card={{ ...retained, thread_stale: false }}
        {...props}
      />,
    );
    expect(screen.queryByTestId("kanban-thread-stale")).toBeNull();
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: buttonName }));
    });
    expect(answer).toHaveBeenCalledExactlyOnceWith({
      request: {
        card_id: SETTINGS_CARD,
        question_id: SETTINGS_QUESTION,
        decision,
        text,
        to: [ASKER, ...DEFAULT_TO],
      },
    });
    expect(props.onAnswered).toHaveBeenCalledTimes(1);
    expect(keptTexts()).toBe(0);
  });

  it("keeps the question and draft visible but blocks a stale retained thread's send until its read lands", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    const props = {
      client: clientWith(answer),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const fresh = { ...card(), thread_held: true };
    const view = render(<KanbanCardDetail card={fresh} {...props} />);
    openPinnedBox();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Keep this draft" } });
    const retained = { ...fresh, updated_seq: 5, thread_stale: true };
    view.rerender(<KanbanCardDetail card={retained} {...props} />);

    expect(
      screen.getByRole("listitem", { name: "may I publish?" }),
    ).toBeTruthy();
    expect(screen.queryByTestId("kanban-thread-loading")).toBeNull();
    expect(screen.getByTestId("kanban-thread-stale").getAttribute("role")).toBe(
      "status",
    );
    expect(screen.getByTestId("kanban-thread-stale").textContent).toContain(
      "Sending waits for the latest thread",
    );
    expect(
      screen.getByTestId("kanban-thread-stale").closest("[hidden]"),
    ).toBeNull();
    expect(
      screen
        .getByRole("button", { name: "Send reply" })
        .getAttribute("aria-disabled"),
    ).toBe("true");
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe("Keep this draft");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
      fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
      fireEvent.submit(screen.getByTestId("kanban-answer-form"));
    });
    expect(answer).not.toHaveBeenCalled();
    expect(props.onAnswered).not.toHaveBeenCalled();
    expect(box.value).toBe("Keep this draft");

    view.rerender(
      <KanbanCardDetail
        card={{ ...retained, thread_stale: false }}
        {...props}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(answer).toHaveBeenCalledExactlyOnceWith(
      CARD_ID,
      OPEN_Q,
      "Keep this draft",
      ["builder"],
    );
    expect(props.onAnswered).toHaveBeenCalledTimes(1);
  });

  it("an actual submit from an unheld thread sends nothing, then a held thread sends the kept draft", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    const props = {
      client: clientWith(answer),
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const fresh = { ...card(), thread_held: true };
    const view = render(<KanbanCardDetail card={fresh} {...props} />);
    openPinnedBox();
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    const form = screen.getByTestId("kanban-answer-form");
    const sendButton = screen.getByRole("button", { name: "Send reply" });
    fireEvent.change(box, {
      target: { value: "Only after the thread read" },
    });
    view.rerender(
      <KanbanCardDetail card={{ ...fresh, thread_held: false }} {...props} />,
    );
    expect(screen.getByTestId("kanban-thread-loading")).toBeTruthy();
    // The thread heading that named the box is absent while loading. The
    // still-mounted form must reject the actual routes, not just hide Send.
    expect(screen.getByTestId("kanban-answer-form")).toBe(form);
    expect(form.contains(box)).toBe(true);
    await act(async () => {
      fireEvent.click(sendButton);
      fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
      fireEvent.submit(form);
    });
    expect(answer).not.toHaveBeenCalled();
    expect(props.onAnswered).not.toHaveBeenCalled();
    expect(box.value).toBe("Only after the thread read");

    view.rerender(<KanbanCardDetail card={fresh} {...props} />);
    expect((screen.getByLabelText(BOX) as HTMLTextAreaElement).value).toBe(
      "Only after the thread read",
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(answer).toHaveBeenCalledExactlyOnceWith(
      CARD_ID,
      OPEN_Q,
      "Only after the thread read",
      ["builder"],
    );
  });

  it("says it still waits for the latest thread, not Loading", () => {
    render(
      <KanbanCardDetail
        card={{ ...card(), thread_held: false }}
        threadWaiting
        client={clientWith(vi.fn())}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    const notice = screen.getByTestId("kanban-card-thread-error");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.textContent).toContain(THREAD_WAITING);
    expect(screen.queryByTestId("kanban-thread-loading")).toBeNull();
  });
});

describe("a card opened on a named question from the light board list", () => {
  it("puts focus in the reply box once the card's own read brings the question", async () => {
    // As the board list holds it: the thread's texts not read yet.
    const light = {
      ...card(),
      thread_held: false,
      questions: card().questions.map((q) => ({ ...q, body: "" })),
    };
    const props = {
      client: clientWith(vi.fn()),
      focusQuestionId: OPEN_Q,
      onAnswered: vi.fn(),
      onClose: vi.fn(),
      onDeleted: vi.fn(),
      onArchived: vi.fn(),
      onMoved: vi.fn(),
    };
    const { rerender } = render(<KanbanCardDetail card={light} {...props} />);
    expect(screen.getByTestId("kanban-thread-loading")).toBeTruthy();
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByTestId("kanban-card-detail"),
      ),
    );
    // The card's own read lands with the thread.
    rerender(<KanbanCardDetail card={card()} {...props} />);
    const box = screen.getByLabelText(BOX) as HTMLTextAreaElement;
    await waitFor(() => expect(document.activeElement).toBe(box));
  });

  // Removed by the computer, no read of the thread is coming: a line that
  // says it is loading would wait for ever. The phone's band says why, once.
  it("on a phone the computer removed, says the thread was not saved here instead of loading for ever", () => {
    const light = {
      ...card(),
      thread_held: false,
      questions: card().questions.map((q) => ({ ...q, body: "" })),
    };
    try {
      render(
        <KanbanCardDetail
          card={light}
          client={clientWith(vi.fn())}
          onAnswered={vi.fn()}
          onClose={vi.fn()}
          onDeleted={vi.fn()}
          onArchived={vi.fn()}
          onMoved={vi.fn()}
        />,
      );
      // Control: before the removal, the thread is on its way.
      const before = screen.queryByText(/Loading this card's thread/) !== null;
      act(() => setLinkRemoved(true));
      expect({
        before,
        loading: screen.queryByText(/Loading this card's thread/),
        unsaved:
          screen
            .queryByText("This card's thread wasn't saved on this device.")
            ?.getAttribute("role") ?? null,
        cause: /removed|pair again/i.test(document.body.textContent ?? ""),
      }).toEqual({
        before: true,
        loading: null,
        unsaved: "status",
        cause: false,
      });
    } finally {
      setLinkRemoved(false);
    }
  });
});

describe("card text as Markdown (DL-464)", () => {
  /** A board card whose every piece of text is written in Markdown. */
  function markdownCard(): KanbanFreeCard {
    const c = boardCard();
    c.body = "The build needs **a name**.\n\n- short\n- easy to say";
    c.questions = [
      {
        id: FIRST_Q,
        author: "orchestrator",
        title: null,
        body: "Use **Fjord**?\nOr `lagom`, see the list.",
        caused_by: null,
        answers: [
          {
            id: "hylla.work@main/answer/md",
            author: "developer",
            body: "**Yes**, Fjord.",
          },
        ],
      },
    ];
    c.comments = [
      {
        id: "hylla.work@main/comment/md",
        author: "planner",
        body: "_Looks_ close.",
      },
    ];
    c.outcomes = [
      {
        id: "hylla.work@main/outcome/md",
        author: "runtime",
        body: "Named **Fjord**.",
      },
    ];
    return c;
  }

  const SWITCHES = [
    "Show this card's text as",
    "Show question by orchestrator as",
    "Show reply by developer as",
    "Show comment by planner as",
    "Show outcome by runtime as",
  ];

  /**
   * Opens what the card opens folded (DL-613): its Details, its answered
   * question and that question's full text, and its outcome.
   */
  function unfoldAll(): void {
    unfold("details");
    unfold("question by orchestrator");
    unfold("outcome");
    fireEvent.click(
      screen.getByRole("button", { name: /^Show full question/ }),
    );
  }

  it("shows every piece rendered, each with its own switch to raw", async () => {
    renderPanel(vi.fn(), markdownCard());
    unfoldAll();
    const panel = screen.getByTestId("kanban-card-detail");
    // Folded text is still on the page, as a reader who opens it finds it.
    await waitFor(() =>
      expect(
        panel.querySelectorAll(
          '[data-card-text="rendered"] [data-streamdown="strong"]',
        ),
      ).toHaveLength(4),
    );
    expect(wordsOf(panel)).not.toContain("**");
    expect(wordsOf(panel)).not.toContain("`lagom`");
    expect(
      panel.querySelector('[data-card-text] [data-streamdown="list-item"]'),
    ).not.toBeNull();
    expect(
      screen.getByRole("heading", { level: 3, name: "Use Fjord?" }),
    ).toBeTruthy();
    for (const name of SWITCHES) {
      const sw = screen.getByRole("group", { name });
      expect(
        within(sw)
          .getByRole("button", { name: "Rendered" })
          .getAttribute("aria-pressed"),
      ).toBe("true");
      expect(
        within(sw)
          .getByRole("button", { name: "Raw" })
          .getAttribute("aria-pressed"),
      ).toBe("false");
    }
  });

  it("offers a title-only question's raw switch only while unfolded", async () => {
    const c = markdownCard();
    c.questions[0].body = "Use **Fjord**?";
    renderPanel(vi.fn(), c);
    expect(
      screen.queryByRole("group", { name: "Show question by orchestrator as" }),
    ).toBeNull();
    unfold("question by orchestrator");
    const sw = screen.getByRole("group", {
      name: "Show question by orchestrator as",
    });
    fireEvent.click(within(sw).getByRole("button", { name: "Raw" }));
    expect(
      document.querySelector(`[data-question-id="${FIRST_Q}"] h3`)?.textContent,
    ).toBe("Use **Fjord**?");
  });

  it("switches one piece to its raw text and back, leaving the others rendered", async () => {
    renderPanel(vi.fn(), markdownCard());
    unfoldAll();
    const comment = (await screen.findByText("planner")).closest("li");
    if (comment === null) throw new Error("no comment");
    await waitFor(() => expect(comment.querySelector("em")).not.toBeNull());
    const sw = screen.getByRole("group", {
      name: "Show comment by planner as",
    });
    fireEvent.click(within(sw).getByRole("button", { name: "Raw" }));
    expect(comment.querySelector('[data-card-text="raw"]')?.textContent).toBe(
      "_Looks_ close.",
    );
    expect(
      within(sw)
        .getByRole("button", { name: "Raw" })
        .getAttribute("aria-pressed"),
    ).toBe("true");
    // The others are untouched.
    expect(
      screen
        .getByTestId("kanban-card-detail")
        .querySelectorAll('[data-card-text="raw"]'),
    ).toHaveLength(1);

    // One switch takes the whole question, its first line and the rest.
    const question = screen.getByRole("group", {
      name: "Show question by orchestrator as",
    });
    fireEvent.click(within(question).getByRole("button", { name: "Raw" }));
    const item = document.querySelector(`[data-question-id="${FIRST_Q}"]`);
    expect(item?.querySelector("h3")?.textContent).toBe("Use **Fjord**?");
    expect(
      [...(item?.querySelectorAll('[data-card-text="raw"]') ?? [])].map(
        (el) => el.textContent,
      ),
    ).toEqual(["Use **Fjord**?", "Or `lagom`, see the list."]);

    fireEvent.click(within(sw).getByRole("button", { name: "Rendered" }));
    await waitFor(() =>
      expect(comment.querySelector("em")?.textContent).toBe("Looks"),
    );
    expect(comment.querySelector('[data-card-text="raw"]')).toBeNull();
  });

  it("names an answer box by its question as shown, never by its marks", async () => {
    const c = markdownCard();
    c.questions[0].answers = [];
    renderPanel(vi.fn(), c);
    expect(
      await screen.findByLabelText("Your reply to: Use Fjord?"),
    ).toBeTruthy();
    expect(screen.queryByLabelText(/\*\*/)).toBeNull();
  });

  it("shows text someone typed as written, Markdown and all, once raw", async () => {
    renderPanel(vi.fn(), markdownCard());
    unfoldAll();
    const body = screen.getByRole("group", {
      name: "Show this card's text as",
    });
    fireEvent.click(within(body).getByRole("button", { name: "Raw" }));
    expect(
      body.parentElement?.parentElement?.querySelector('[data-card-text="raw"]')
        ?.textContent,
    ).toBe("The build needs **a name**.\n\n- short\n- easy to say");
  });
});

/**
 * A comment someone writes while the card is open shows in its thread at the
 * next read, marked new. A reader at the end of the card is taken to it; one
 * reading higher up is offered a button instead, so nothing moves under them.
 */
describe("a growing dock keeps the thread's reading place", () => {
  for (const question of [true, false]) {
    for (const away of [false, true]) {
      it.each(
        away
          ? ["resize only"]
          : [
              "resize only",
              "same-position resize scroll before observer",
              "mechanical clamp with scroll event",
              "mechanical clamp without scroll event",
              "programmatic reveal with scroll event",
              "programmatic reveal without scroll event",
              "body unchanged while dock grows",
              "body grows while dock grows",
              "body shrinks while dock unchanged",
              "body shrinks while dock shrinks",
            ],
      )(`${question ? "question" : "comment end"}, ${away ? "scrolled away" : "visible"}: %s`, (change) => {
        let height = 101;
        let dockHeight = 167;
        let scrollHeight = 603;
        let headingOffset = 89;
        let body: HTMLElement | null = null;
        const callbacks: (() => void)[] = [];
        vi.stubGlobal(
          "ResizeObserver",
          class {
            constructor(callback: ResizeObserverCallback) {
              callbacks.push(() =>
                callback([], this as unknown as ResizeObserver),
              );
            }
            observe() {}
            disconnect() {}
          },
        );
        const rect = (top: number, size: number) => ({
          top,
          bottom: top + size,
          height: size,
          left: 0,
          right: 268,
          width: 268,
          x: 0,
          y: top,
          toJSON() {},
        });
        const bounds = vi
          .spyOn(HTMLElement.prototype, "getBoundingClientRect")
          .mockImplementation(function (this: HTMLElement) {
            if (this.dataset.testid === "kanban-card-body")
              return rect(45, height);
            if (this.hasAttribute("data-card-dock"))
              return rect(45 + height, dockHeight);
            if (this.matches("[data-question-id] h3"))
              return rect(45 + headingOffset - (body?.scrollTop ?? 0), 40);
            return rect(0, 0);
          });
        const client = vi
          .spyOn(HTMLElement.prototype, "clientHeight", "get")
          .mockImplementation(function (this: HTMLElement) {
            return this.dataset.testid === "kanban-card-body" ? height : 0;
          });
        const scroll = vi
          .spyOn(HTMLElement.prototype, "scrollHeight", "get")
          .mockImplementation(function (this: HTMLElement) {
            return this.dataset.testid === "kanban-card-body"
              ? scrollHeight
              : 0;
          });
        try {
          renderPanel(vi.fn(), {
            ...boardCard(),
            questions: question ? boardCard().questions : [],
          });
          body = screen.getByTestId("kanban-card-body");
          let scrollTop = 0;
          Object.defineProperty(body, "scrollTop", {
            configurable: true,
            get: () => scrollTop,
            set: (top: number) => {
              scrollTop = Math.max(0, Math.min(top, scrollHeight - height));
            },
          });
          body.scrollTop = question ? (away ? 200 : 28) : away ? 120 : 502;
          fireEvent.scroll(body);
          const before = body.scrollTop;
          const noCorrection = change.startsWith("body ");
          height = change.startsWith("body unchanged")
            ? 101
            : change.startsWith("body grows")
              ? 121
              : 81;
          dockHeight = change.endsWith("dock unchanged")
            ? 167
            : change.endsWith("dock shrinks")
              ? 147
              : 187;
          if (
            change.startsWith("body unchanged") ||
            change.startsWith("body grows")
          ) {
            // Reflow leaves room for a wrong correction, not a clamped no-op.
            headingOffset += 40;
            scrollHeight += 40;
          }
          const revealBeforeDelivery = change.startsWith("programmatic reveal");
          const clamped = change.startsWith("mechanical clamp");
          if (revealBeforeDelivery) {
            body.scrollTop = 120;
          } else if (clamped) {
            // Reflow shortens content above and below the visible heading.
            // The heading remains inside the content, but its first line is
            // clipped after the browser clamps to the shorter scroll range.
            scrollHeight = question ? 99 : 550;
            if (question) headingOffset = 10;
            body.scrollTop = before;
            expect(body.scrollTop).toBe(question ? 18 : 469);
          }
          if (
            change === "same-position resize scroll before observer" ||
            ((revealBeforeDelivery || clamped) &&
              change.endsWith("with scroll event"))
          ) {
            fireEvent.scroll(body);
          }
          const expected = noCorrection
            ? before
            : revealBeforeDelivery
              ? 120
              : clamped
                ? question
                  ? 10
                  : 469
                : away
                  ? before
                  : question
                    ? 48
                    : 522;
          act(() => {
            for (const callback of callbacks) callback();
          });
          expect(body.scrollTop).toBe(expected);
          if (!away && !revealBeforeDelivery && !noCorrection) {
            if (question) {
              const heading = body.querySelector("[data-question-id] h3");
              if (heading === null) throw new Error("no question heading");
              const visible = body.getBoundingClientRect();
              const accepted = heading.getBoundingClientRect();
              expect(accepted.top).toBeGreaterThanOrEqual(visible.top);
              expect(accepted.bottom).toBeLessThanOrEqual(visible.bottom);
              if (clamped) expect(accepted.top).toBe(visible.top);
            } else {
              expect(body.scrollTop + body.clientHeight).toBe(
                body.scrollHeight,
              );
            }
          }
          // A repeated delivery must keep the same reading place.
          act(() => {
            for (const callback of callbacks) callback();
          });
          expect(body.scrollTop).toBe(expected);
        } finally {
          bounds.mockRestore();
          client.mockRestore();
          scroll.mockRestore();
        }
      });
    }
  }

  it("never scrolls the question's top above the thread's top when the thread nearly folds", () => {
    let height = 101;
    let dockHeight = 167;
    const scrollHeight = 603;
    const headingOffset = 89;
    let body: HTMLElement | null = null;
    const callbacks: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: ResizeObserverCallback) {
          callbacks.push(() => callback([], this as unknown as ResizeObserver));
        }
        observe() {}
        disconnect() {}
      },
    );
    const rect = (top: number, size: number) => ({
      top,
      bottom: top + size,
      height: size,
      left: 0,
      right: 268,
      width: 268,
      x: 0,
      y: top,
      toJSON() {},
    });
    const bounds = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: HTMLElement) {
        if (this.dataset.testid === "kanban-card-body") return rect(45, height);
        if (this.hasAttribute("data-card-dock"))
          return rect(45 + height, dockHeight);
        if (this.matches("[data-question-id] h3"))
          return rect(45 + headingOffset - (body?.scrollTop ?? 0), 40);
        return rect(0, 0);
      });
    const client = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "kanban-card-body" ? height : 0;
      });
    const scroll = vi
      .spyOn(HTMLElement.prototype, "scrollHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "kanban-card-body" ? scrollHeight : 0;
      });
    try {
      renderPanel(vi.fn(), boardCard());
      body = screen.getByTestId("kanban-card-body");
      let scrollTop = 0;
      Object.defineProperty(body, "scrollTop", {
        configurable: true,
        get: () => scrollTop,
        set: (top: number) => {
          scrollTop = Math.max(0, Math.min(top, scrollHeight - height));
        },
      });
      body.scrollTop = 76;
      fireEvent.scroll(body);
      // The reply box folds to its line for a frame: the thread nearly closes.
      height = 9;
      dockHeight = 259;
      act(() => {
        for (const callback of callbacks) callback();
      });
      expect(body.scrollTop).toBe(89);
      // The thread opens again with the question's top still at its top.
      height = 85;
      dockHeight = 183;
      act(() => {
        for (const callback of callbacks) callback();
      });
      expect(body.scrollTop).toBe(89);
      const heading = body.querySelector("[data-question-id] h3");
      if (heading === null) throw new Error("no question heading");
      expect(heading.getBoundingClientRect().top).toBe(
        body.getBoundingClientRect().top,
      );
    } finally {
      bounds.mockRestore();
      client.mockRestore();
      scroll.mockRestore();
    }
  });

  it("keeps the question in view when a row above it shows for a moment and goes", () => {
    let height = 101;
    let dockHeight = 167;
    let scrollHeight = 603;
    let headingOffset = 89;
    let body: HTMLElement | null = null;
    const callbacks: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: ResizeObserverCallback) {
          callbacks.push(() => callback([], this as unknown as ResizeObserver));
        }
        observe() {}
        disconnect() {}
      },
    );
    const rect = (top: number, size: number) => ({
      top,
      bottom: top + size,
      height: size,
      left: 0,
      right: 268,
      width: 268,
      x: 0,
      y: top,
      toJSON() {},
    });
    const bounds = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: HTMLElement) {
        if (this.dataset.testid === "kanban-card-body") return rect(45, height);
        if (this.hasAttribute("data-card-dock"))
          return rect(45 + height, dockHeight);
        if (this.matches("[data-question-id] h3"))
          return rect(45 + headingOffset - (body?.scrollTop ?? 0), 40);
        return rect(0, 0);
      });
    const client = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "kanban-card-body" ? height : 0;
      });
    const scroll = vi
      .spyOn(HTMLElement.prototype, "scrollHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "kanban-card-body" ? scrollHeight : 0;
      });
    const deliver = () =>
      act(() => {
        for (const callback of callbacks) callback();
      });
    try {
      renderPanel(vi.fn(), boardCard());
      body = screen.getByTestId("kanban-card-body");
      let scrollTop = 0;
      Object.defineProperty(body, "scrollTop", {
        configurable: true,
        get: () => scrollTop,
        set: (top: number) => {
          scrollTop = Math.max(0, Math.min(top, scrollHeight - height));
        },
      });
      body.scrollTop = 76;
      fireEvent.scroll(body);
      // The reply's list closes. Until focus is back in the box, the card's
      // author row shows above the question and the "To" row takes the
      // thread's room.
      headingOffset = 133;
      scrollHeight = 647;
      height = 53;
      dockHeight = 215;
      deliver();
      expect(body.scrollTop).toBe(120);
      // The keeper's own scroll is heard.
      fireEvent.scroll(body);
      // Focus is back in the box: both rows go, and the question moves up.
      headingOffset = 89;
      scrollHeight = 603;
      height = 85;
      dockHeight = 183;
      deliver();
      const heading = body.querySelector("[data-question-id] h3");
      if (heading === null) throw new Error("no question heading");
      const shown = body.getBoundingClientRect();
      const question = heading.getBoundingClientRect();
      expect(body.scrollTop).toBe(89);
      expect(question.top).toBeGreaterThanOrEqual(shown.top);
      expect(question.bottom).toBeLessThanOrEqual(shown.bottom);
    } finally {
      bounds.mockRestore();
      client.mockRestore();
      scroll.mockRestore();
    }
  });
});

describe("a comment arriving while the card is open", () => {
  const EARLIER = {
    id: "hylla.work@main/comment/earlier",
    author: "planner",
    body: "Looks close.",
  };
  const ARRIVED = {
    id: "hylla.work@main/comment/arrived",
    author: "builder",
    body: "Built and tested.",
  };
  const OWN = {
    id: "hylla.work@main/comment/own",
    author: "developer",
    body: "My own note.",
  };
  const withComments = (...comments: (typeof EARLIER)[]): KanbanFreeCard => ({
    ...boardCard(),
    comments,
  });
  const props = {
    client: clientWith(vi.fn()),
    onAnswered: vi.fn(),
    onClose: vi.fn(),
    onDeleted: vi.fn(),
    onArchived: vi.fn(),
    onMoved: vi.fn(),
  };

  /** What `scrollIntoView` was asked to show; jsdom lays out nothing. */
  let shown: Element[];
  beforeEach(() => {
    shown = [];
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value(this: HTMLElement) {
        shown.push(this);
      },
    });
  });
  afterEach(() => {
    delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView;
  });

  /** Gives the card's body a size and a place it is scrolled to. */
  function scrolledTo(body: HTMLElement, top: number, height: number): void {
    Object.defineProperty(body, "clientHeight", {
      configurable: true,
      value: 400,
    });
    Object.defineProperty(body, "scrollHeight", {
      configurable: true,
      value: height,
    });
    body.scrollTop = top;
    fireEvent.scroll(body);
  }

  const entry = (body: string) =>
    screen.getByText(body).closest("li") as HTMLElement;
  // A folded comment draws no text, so it is found by its id.
  const entryOf = (id: string) =>
    document.querySelector(`li[data-entry-id="${id}"]`) as HTMLElement;

  describe("light-card thread hydration", () => {
    const hydratedComments = Array.from({ length: 12 }, (_, index) => ({
      id: `hylla.work@main/comment/hydrated-${index}`,
      author: "builder",
      body: `Thread note ${index + 1}: ${"The checked result is ready for review. ".repeat(12).trim()}`,
    }));
    const newest = hydratedComments[hydratedComments.length - 1];

    function openLightCard(height = 400) {
      const light: KanbanFreeCard = {
        ...withComments(),
        questions: [],
      };
      const hydrated: KanbanFreeCard = {
        ...light,
        updated_seq: light.updated_seq + 1,
        comments: hydratedComments,
      };
      const view = render(
        <KanbanCardDetail card={light} threadLoaded={false} {...props} />,
      );
      const body = screen.getByTestId("kanban-card-body");
      scrolledTo(body, 0, height);
      shown = [];
      return {
        body,
        arrive: () =>
          view.rerender(
            <KanbanCardDetail
              card={{ ...hydrated, comments: [...hydratedComments, ARRIVED] }}
              threadLoaded
              {...props}
            />,
          ),
        hydrate: () => {
          Object.defineProperty(body, "scrollHeight", {
            configurable: true,
            value: 2400,
          });
          view.rerender(
            <KanbanCardDetail card={hydrated} threadLoaded {...props} />,
          );
          expect(body.querySelectorAll("[data-entry-new]")).toHaveLength(0);
          expect(
            screen.queryByRole("button", { name: "New comment" }),
          ).toBeNull();
          expect(screen.getByTestId("kanban-card-body")).toBe(body);
          expect(body.querySelectorAll("[data-entry-id]")).toHaveLength(
            hydratedComments.length,
          );
        },
      };
    }

    it.each([
      ["pointerdown", (body: HTMLElement) => fireEvent.pointerDown(body)],
      ["wheel", (body: HTMLElement) => fireEvent.wheel(body, { deltaY: -80 })],
      ["touchstart", (body: HTMLElement) => fireEvent.touchStart(body)],
      [
        "keydown",
        (body: HTMLElement) => fireEvent.keyDown(body, { key: "ArrowUp" }),
      ],
    ] as const)("does not auto-scroll after %s intent on the short bottom-pinned card", (_kind, interact) => {
      const { body, hydrate } = openLightCard();
      const scrollEvents = vi.fn();
      body.addEventListener("scroll", scrollEvents);
      try {
        expect(body.scrollHeight - body.clientHeight - body.scrollTop).toBe(0);
        interact(body);
        expect(body.scrollTop).toBe(0);
        expect(scrollEvents).not.toHaveBeenCalled();

        hydrate();

        expect(scrollEvents).not.toHaveBeenCalled();
        expect(body.scrollTop).toBe(0);
        expect(shown).toEqual([]);
        expect(
          screen.queryByRole("button", { name: "New comment" }),
        ).toBeNull();
      } finally {
        body.removeEventListener("scroll", scrollEvents);
      }
    });

    function openCachedThreadWithFoldGeometry(
      delayedScroll = false,
      client = props.client,
    ) {
      const cached = { ...withComments(...hydratedComments), questions: [] };
      const shared = {
        ...props,
        client,
        person: PERSON,
        recipientsDefault: DEFAULT_TO,
      };
      const view = render(
        <KanbanCardDetail card={cached} threadLoaded={false} {...shared} />,
      );
      const body = screen.getByTestId("kanban-card-body");
      const details = screen.getByTestId("kanban-card-details");
      const detailsText = within(details).getByText(cached.body);
      let top = 0;
      const total = () =>
        (detailsText.closest("[hidden]") === null ? 2064 : 1196) +
        (body.querySelector(`[data-entry-id="${ARRIVED.id}"]`) === null
          ? 0
          : 250);
      const clamp = (value: number) =>
        Math.max(0, Math.min(value, total() - body.clientHeight));
      Object.defineProperties(body, {
        clientHeight: { configurable: true, value: 385 },
        scrollHeight: { configurable: true, get: total },
        // jsdom has no layout: the real Details fold drives the browser's clamp.
        scrollTop: {
          configurable: true,
          get: () => {
            top = clamp(top);
            return top;
          },
          set: (value: number) => {
            top = clamp(value);
          },
        },
      });
      Object.defineProperty(entry(newest.body), "offsetHeight", {
        configurable: true,
        value: 700,
      });
      Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
        configurable: true,
        value(this: HTMLElement) {
          shown.push(this);
          body.scrollTop =
            this.dataset.entryId === ARRIVED.id
              ? body.scrollHeight - body.clientHeight
              : 253;
          // Native reveals dispatch scroll too; they are not reader input.
          if (!delayedScroll) fireEvent.scroll(body);
        },
      });
      shown = [];
      return {
        body,
        details,
        ready: () =>
          view.rerender(
            <KanbanCardDetail card={cached} threadLoaded {...shared} />,
          ),
        ownArrives: () =>
          view.rerender(
            <KanbanCardDetail
              card={{ ...cached, comments: [...hydratedComments, OWN] }}
              threadLoaded
              {...shared}
            />,
          ),
        arrive: () =>
          view.rerender(
            <KanbanCardDetail
              card={{ ...cached, comments: [...hydratedComments, ARRIVED] }}
              threadLoaded
              {...props}
            />,
          ),
        readerScrollToEnd: () => {
          body.scrollTop = body.scrollHeight - body.clientHeight;
          fireEvent.scroll(body);
        },
      };
    }

    it("cancels deferred opening reveal on a reader scroll before readiness and keeps the bottom through Details shrink", () => {
      const { body, details, ready, readerScrollToEnd } =
        openCachedThreadWithFoldGeometry();
      expect(body.scrollHeight).toBe(2064);
      readerScrollToEnd();
      expect(body.scrollTop).toBe(1679);

      ready();

      expect(
        within(details).getByRole("button", { name: "Show details" }),
      ).toBeTruthy();
      expect(body.scrollHeight).toBe(1196);
      expect(shown).toEqual([]);
      expect(body.scrollTop).toBe(811);
      expect(body.scrollTop + body.clientHeight).toBe(body.scrollHeight);
      expect(body.querySelectorAll("[data-entry-new]")).toHaveLength(0);
      ready();
      expect(shown).toEqual([]);
      expect(body.scrollTop).toBe(811);
    });

    it("a no-op dock pin cannot claim a reader's delayed scroll before readiness", () => {
      const callbacks: (() => void)[] = [];
      vi.stubGlobal(
        "ResizeObserver",
        class {
          constructor(callback: ResizeObserverCallback) {
            callbacks.push(() =>
              callback([], this as unknown as ResizeObserver),
            );
          }
          observe() {}
          disconnect() {}
        },
      );
      let height = 385;
      let dockHeight = 100;
      vi.spyOn(
        HTMLElement.prototype,
        "getBoundingClientRect",
      ).mockImplementation(function (this: HTMLElement) {
        return {
          top: 0,
          bottom: 0,
          left: 0,
          right: 0,
          width: 0,
          x: 0,
          y: 0,
          height: this.hasAttribute("data-card-dock") ? dockHeight : height,
          toJSON() {},
        };
      });
      const { body, details, ready } = openCachedThreadWithFoldGeometry(true);
      const text = within(details).getByText(boardCard().body);
      let top = 0;
      const total = () =>
        (text.closest("[hidden]") === null ? 2064 : 1196) - (dockHeight - 100);
      const clamp = (value: number) =>
        Math.max(0, Math.min(value, total() - height));
      const writes: number[] = [];
      Object.defineProperties(body, {
        clientHeight: { configurable: true, get: () => height },
        scrollHeight: { configurable: true, get: total },
        scrollTop: {
          configurable: true,
          get: () => (top = clamp(top)),
          set: (value: number) => {
            top = clamp(value);
            writes.push(top);
          },
        },
      });
      // The reader's native write precedes its queued scroll event.
      body.scrollTop = total() - height;
      act(() => {
        for (const callback of callbacks) callback();
      });
      // A simultaneous layout change leaves the bottom at the same position.
      height -= 85;
      dockHeight += 85;
      act(() => {
        for (const callback of callbacks) callback();
      });
      expect(writes).toEqual([1679, 1679]);
      fireEvent.scroll(body);

      ready();

      expect(shown).toEqual([]);
      expect(body.scrollTop).toBe(811);
      expect(body.scrollTop + body.clientHeight).toBe(body.scrollHeight);
      ready();
      expect(shown).toEqual([]);
      expect(body.scrollTop).toBe(811);
    });

    it("still reveals the tall initial comment once with no reader input when its own reveal dispatches scroll", () => {
      const { body, ready } = openCachedThreadWithFoldGeometry();
      expect(body.scrollTop).toBe(0);

      ready();

      expect(shown).toEqual([entry(newest.body)]);
      expect(body.scrollTop).toBe(253);
      expect(body.querySelectorAll("[data-entry-new]")).toHaveLength(0);
      expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
      ready();
      expect(shown).toEqual([entry(newest.body)]);
      expect(body.scrollTop).toBe(253);
    });

    it("follows a genuine later arrival after the readiness fold without another reader scroll to repin", () => {
      const { body, ready, arrive, readerScrollToEnd } =
        openCachedThreadWithFoldGeometry();
      readerScrollToEnd();
      ready();
      shown = [];

      arrive();

      expect(shown).toEqual([entry(ARRIVED.body)]);
      expect(entry(ARRIVED.body).hasAttribute("data-entry-new")).toBe(true);
      expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
      expect(body.scrollTop + body.clientHeight).toBe(body.scrollHeight);
    });

    it("allows an own-comment reveal after the opening reveal's delayed scroll", async () => {
      const frames: FrameRequestCallback[] = [];
      vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
        frames.push(run);
        return frames.length;
      });
      vi.stubGlobal("cancelAnimationFrame", vi.fn());
      const desk = desktop({
        hylla_card_comment: () => ({ node_id: OWN.id }),
      });
      const { body, ready, ownArrives } = openCachedThreadWithFoldGeometry(
        true,
        desk.client,
      );
      ready();
      expect(shown).toEqual([entry(newest.body)]);
      expect(body.scrollTop).toBe(253);
      openPinnedBox();
      fireEvent.change(screen.getByLabelText("Comment"), {
        target: { value: OWN.body },
      });
      await act(async () => {
        fireEvent.submit(screen.getByTestId("kanban-comment-form"));
      });
      fireEvent.scroll(body);
      shown = [];
      ownArrives();
      act(() => {
        for (const run of frames.splice(0)) run(0);
      });
      expect(shown).toEqual([entry(OWN.body)]);
      expect(entry(OWN.body).hasAttribute("data-entry-new")).toBe(false);
    });

    it("adopts the Details hydration baseline without replacing its body", () => {
      const { hydrate } = openLightCard();
      const details = screen.getByTestId("kanban-card-details");
      const text = within(details).getByText(boardCard().body);
      expect(
        within(details).getByRole("button", { name: "Hide details" }),
      ).toBeTruthy();
      hydrate();
      expect(screen.getByTestId("kanban-card-details")).toBe(details);
      expect(within(details).getByText(boardCard().body)).toBe(text);
      expect(
        within(details).getByRole("button", { name: "Show details" }),
      ).toBeTruthy();
    });

    it.each([
      false,
      true,
    ])("preserves an intentional Details fold through readiness: %s", (reopen) => {
      const { hydrate } = openLightCard();
      const details = screen.getByTestId("kanban-card-details");
      fireEvent.click(
        within(details).getByRole("button", { name: "Hide details" }),
      );
      if (reopen)
        fireEvent.click(
          within(details).getByRole("button", { name: "Show details" }),
        );
      hydrate();
      expect(screen.getByTestId("kanban-card-details")).toBe(details);
      expect(
        within(details).getByRole("button", {
          name: reopen ? "Hide details" : "Show details",
        }),
      ).toBeTruthy();
    });

    it.each([
      "none",
      "wheel",
      "open",
      "fold",
    ] as const)("adopts cached history baseline, preserving explicit folds: %s", (input) => {
      const cached = { ...withComments(...hydratedComments), questions: [] };
      const view = render(
        <KanbanCardDetail card={cached} threadLoaded={false} {...props} />,
      );
      const old = entry(hydratedComments[0].body);
      const latest = entry(newest.body);
      if (input === "wheel")
        fireEvent.wheel(screen.getByTestId("kanban-card-body"));
      if (input === "open") {
        fireEvent.click(
          within(old).getByRole("button", { name: "Hide comment by builder" }),
        );
        fireEvent.click(
          within(old).getByRole("button", { name: "Show comment by builder" }),
        );
      }
      if (input === "fold")
        fireEvent.click(
          within(latest).getByRole("button", {
            name: "Hide comment by builder",
          }),
        );
      view.rerender(<KanbanCardDetail card={cached} threadLoaded {...props} />);
      expect(entry(hydratedComments[0].body)).toBe(old);
      expect(entry(newest.body)).toBe(latest);
      expect(
        within(old).getByRole("button", {
          name:
            input === "open"
              ? "Hide comment by builder"
              : "Show comment by builder",
        }),
      ).toBeTruthy();
      expect(
        within(latest).getByRole("button", {
          name:
            input === "fold"
              ? "Show comment by builder"
              : "Hide comment by builder",
        }),
      ).toBeTruthy();
    });

    it("reveals the first full thread once before any animation frame, without marking history New", () => {
      const frames = vi.fn();
      vi.stubGlobal("requestAnimationFrame", frames);
      const { hydrate, arrive } = openLightCard();
      hydrate();
      expect(shown).toEqual([entry(newest.body)]);
      expect(entry(newest.body).hasAttribute("data-entry-new")).toBe(false);
      expect(
        within(entryOf(hydratedComments[0].id)).getByRole("button", {
          name: "Show comment by builder",
        }),
      ).toBeTruthy();
      expect(
        within(entry(newest.body)).getByRole("button", {
          name: "Hide comment by builder",
        }),
      ).toBeTruthy();
      shown = [];
      arrive();
      expect(shown).not.toContain(entry(newest.body));
    });

    it("sets the history fold baseline even after body input before readiness", () => {
      const { body, hydrate } = openLightCard();
      fireEvent.wheel(body);
      hydrate();
      expect(
        within(entryOf(hydratedComments[0].id)).getByRole("button", {
          name: "Show comment by builder",
        }),
      ).toBeTruthy();
      expect(shown).toEqual([]);
    });

    it("follows a true later arrival only after the full-thread baseline, when pinned", () => {
      const { body, hydrate, arrive } = openLightCard();
      hydrate();
      scrolledTo(body, 2000, 2400);
      shown = [];
      arrive();
      expect(shown).toContain(entry(ARRIVED.body));
      expect(entry(ARRIVED.body).hasAttribute("data-entry-new")).toBe(true);
    });

    it.each([
      ["pointerdown", (body: HTMLElement) => fireEvent.pointerDown(body)],
      ["wheel", (body: HTMLElement) => fireEvent.wheel(body)],
      ["touchstart", (body: HTMLElement) => fireEvent.touchStart(body)],
      [
        "keydown",
        (body: HTMLElement) => fireEvent.keyDown(body, { key: "ArrowUp" }),
      ],
    ] as const)("follows a true later arrival after %s when the reader repins", (_kind, interact) => {
      const { body, hydrate, arrive } = openLightCard();
      hydrate();
      interact(body);
      scrolledTo(body, 2000, 2400);
      shown = [];
      arrive();
      expect(shown).toContain(entry(ARRIVED.body));
      expect(entry(ARRIVED.body).hasAttribute("data-entry-new")).toBe(true);
      expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
    });

    it("does not follow hydration when the reader is already unpinned", () => {
      const { body, hydrate } = openLightCard(1000);
      fireEvent.wheel(body);
      expect(body.scrollHeight - body.clientHeight - body.scrollTop).toBe(600);

      hydrate();

      expect(body.scrollTop).toBe(0);
      expect(shown).toEqual([]);
      expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
    });

    it("still lets the reader explicitly jump to a true later comment when unpinned", () => {
      const { body, hydrate, arrive } = openLightCard(1000);
      fireEvent.wheel(body);
      hydrate();
      arrive();
      expect(shown).toEqual([]);

      fireEvent.click(screen.getByRole("button", { name: "New comment" }));

      const arrived = entry(ARRIVED.body);
      expect(shown).toContain(arrived);
      expect(document.activeElement).toBe(arrived);
      expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
    });
  });

  it("shows it marked New and brings it into view when the reader was at the end", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 600, 1000);
    shown = [];

    view.rerender(
      <KanbanCardDetail
        card={withComments(EARLIER, OWN, ARRIVED)}
        {...props}
      />,
    );

    const arrived = entry(ARRIVED.body);
    expect(within(arrived).getByText("New")).toBeTruthy();
    expect(arrived.hasAttribute("data-entry-new")).toBe(true);
    // Already there when the card opened, or his own: not news.
    for (const old of [EARLIER.body, OWN.body]) {
      expect(entry(old).hasAttribute("data-entry-new")).toBe(false);
      expect(within(entry(old)).queryByText("New")).toBeNull();
    }
    expect(shown).toContain(arrived);
    expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
    // Said where the card says its other news, so a screen reader hears it.
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "New comment from builder.",
    );
  });

  it("keeps following the end while a stale held thread adds temporary room", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 600, 1000);
    shown = [];
    Object.defineProperty(body, "scrollHeight", {
      configurable: true,
      value: 1104,
    });
    view.rerender(
      <KanbanCardDetail
        card={{ ...withComments(EARLIER), thread_stale: true }}
        {...props}
      />,
    );
    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(shown).toContain(entry(ARRIVED.body));
    expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
  });

  it("remeasures the end after a fresh thread's layout changes", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 600, 1000);
    Object.defineProperty(body, "scrollHeight", {
      configurable: true,
      value: 1104,
    });
    view.rerender(<KanbanCardDetail card={withComments(EARLIER)} {...props} />);
    shown = [];
    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(shown).toEqual([]);
    expect(screen.getByRole("button", { name: "New comment" })).toBeTruthy();
  });

  it.each([
    "comment",
    "reply",
  ] as const)("a dock pin's delayed scroll preserves a pending %s reveal", async (action) => {
    let height = 500;
    let dockHeight = 100;
    const callbacks: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: ResizeObserverCallback) {
          callbacks.push(() => callback([], this as unknown as ResizeObserver));
        }
        observe() {}
        disconnect() {}
      },
    );
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      frames.push(run);
      return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const rect = (top: number, size: number) => ({
      top,
      bottom: top + size,
      height: size,
      left: 0,
      right: 300,
      width: 300,
      x: 0,
      y: top,
      toJSON() {},
    });
    const bounds = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: HTMLElement) {
        if (this.dataset.testid === "kanban-card-body") return rect(0, height);
        if (this.hasAttribute("data-card-dock"))
          return rect(height, dockHeight);
        if (this.matches("[data-question-id] h3"))
          return rect(
            960 - (screen.queryByTestId("kanban-card-body")?.scrollTop ?? 0),
            40,
          );
        return rect(0, 0);
      });
    const client = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "kanban-card-body" ? height : 0;
      });
    const scroll = vi
      .spyOn(HTMLElement.prototype, "scrollHeight", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.testid === "kanban-card-body" ? 1000 : 0;
      });
    let resolveComment!: (value: { node_id: string }) => void;
    let resolveReply!: (value: CardAnswerOutcome) => void;
    const comment = vi.fn(
      () =>
        new Promise<{ node_id: string }>((resolve) => {
          resolveComment = resolve;
        }),
    );
    const reply = vi.fn(
      () =>
        new Promise<CardAnswerOutcome>((resolve) => {
          resolveReply = resolve;
        }),
    );
    const desk = desktop({
      hylla_card_comment: comment,
      hylla_card_answer: reply,
    });
    const initial =
      action === "comment"
        ? { ...withComments(EARLIER), questions: [] }
        : boardCard();
    const shared = {
      ...props,
      client: desk.client,
      person: PERSON,
      recipientsDefault: DEFAULT_TO,
    };
    try {
      const view = render(<KanbanCardDetail card={initial} {...shared} />);
      const body = screen.getByTestId("kanban-card-body");
      body.scrollTop = 500;
      fireEvent.scroll(body);
      openPinnedBox();
      fireEvent.change(
        screen.getByLabelText(
          action === "comment"
            ? "Comment"
            : "Your reply to: Which name should the release use?",
        ),
        {
          target: { value: OWN.body },
        },
      );
      await act(async () => {
        fireEvent.click(
          screen.getByRole("button", {
            name: action === "comment" ? "Send comment" : "Send reply",
          }),
        );
      });
      expect(action === "comment" ? comment : reply).toHaveBeenCalledOnce();
      height = 400;
      dockHeight = 200;
      act(() => {
        for (const callback of callbacks) callback();
      });
      expect(body.scrollTop).toBe(600);
      fireEvent.scroll(body);
      shown = [];
      if (action === "comment") {
        await act(async () => resolveComment({ node_id: OWN.id }));
        view.rerender(
          <KanbanCardDetail
            card={{ ...initial, comments: [EARLIER, OWN] }}
            {...shared}
          />,
        );
      } else {
        await act(async () => resolveReply(boardOutcome));
      }
      act(() => {
        for (const run of frames.splice(0)) run(0);
      });
      expect(shown).toContain(
        action === "comment"
          ? entry(OWN.body)
          : screen.getByTestId("kanban-answer-sent"),
      );
    } finally {
      bounds.mockRestore();
      client.mockRestore();
      scroll.mockRestore();
    }
  });

  it.each([
    false,
    true,
  ])("a queued own-comment reveal respects later body intent: %s", async (interact) => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      frames.push(run);
      return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const desk = desktop({
      hylla_card_comment: () => ({ node_id: OWN.id }),
    });
    const shared = {
      ...props,
      client: desk.client,
      person: PERSON,
      recipientsDefault: DEFAULT_TO,
    };
    const initial = { ...withComments(EARLIER), questions: [] };
    const view = render(<KanbanCardDetail card={initial} {...shared} />);
    openPinnedBox();
    fireEvent.change(screen.getByLabelText("Comment"), {
      target: { value: OWN.body },
    });
    await act(async () => {
      fireEvent.submit(screen.getByTestId("kanban-comment-form"));
    });
    view.rerender(
      <KanbanCardDetail
        card={{ ...initial, comments: [EARLIER, OWN] }}
        {...shared}
      />,
    );
    const body = screen.getByTestId("kanban-card-body");
    shown = [];
    if (interact) fireEvent.pointerDown(body);
    act(() => {
      for (const run of frames.splice(0)) run(0);
    });
    expect(shown.includes(entry(OWN.body))).toBe(!interact);
  });

  it.each([
    "none",
    "pointerdown",
    "wheel",
    "touchstart",
    "keydown",
  ] as const)("a pending own-comment save preserves action-start intent: %s", async (input) => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      frames.push(run);
      return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    let resolveSave!: (value: { node_id: string }) => void;
    const saved = new Promise<{ node_id: string }>((resolve) => {
      resolveSave = resolve;
    });
    const save = vi.fn(() => saved);
    const desk = desktop({ hylla_card_comment: save });
    const shared = {
      ...props,
      client: desk.client,
      person: PERSON,
      recipientsDefault: DEFAULT_TO,
    };
    const initial = { ...withComments(EARLIER), questions: [] };
    const view = render(<KanbanCardDetail card={initial} {...shared} />);
    openPinnedBox();
    fireEvent.change(screen.getByLabelText("Comment"), {
      target: { value: OWN.body },
    });
    await act(async () => {
      fireEvent.submit(screen.getByTestId("kanban-comment-form"));
    });
    expect(save).toHaveBeenCalledOnce();
    const body = screen.getByTestId("kanban-card-body");
    if (input !== "none") fireEvent(body, new Event(input, { bubbles: true }));
    shown = [];
    await act(async () => resolveSave({ node_id: OWN.id }));
    view.rerender(
      <KanbanCardDetail
        card={{ ...initial, comments: [EARLIER, OWN] }}
        {...shared}
      />,
    );
    act(() => {
      for (const run of frames.splice(0)) run(0);
    });
    expect(shown.includes(entry(OWN.body))).toBe(input === "none");
    expect(entry(OWN.body).hasAttribute("data-entry-new")).toBe(false);
  });

  it.each(
    (["reply", "approve", "deny"] as const).flatMap((action) =>
      (["none", "pointerdown", "wheel", "touchstart", "keydown"] as const).map(
        (input) => ({ action, input }),
      ),
    ),
  )("a pending $action preserves action-start intent: $input", async ({
    action,
    input,
  }) => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      frames.push(run);
      return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    let resolveSave!: (value: CardAnswerOutcome) => void;
    const pending = new Promise<CardAnswerOutcome>((resolve) => {
      resolveSave = resolve;
    });
    const save = vi.fn(() => pending);
    const desk = desktop({
      hylla_card_answer: save,
      hylla_card_decide: save,
    });
    render(
      <KanbanCardDetail
        card={action === "reply" ? boardCard() : settingsCard()}
        {...props}
        client={desk.client}
        person={PERSON}
        recipientsDefault={DEFAULT_TO}
      />,
    );
    openPinnedBox();
    if (action === "reply")
      fireEvent.change(
        screen.getByLabelText(
          "Your reply to: Which name should the release use?",
        ),
        { target: { value: "Fjord" } },
      );
    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", {
          name:
            action === "reply"
              ? "Send reply"
              : action === "approve"
                ? "Approve"
                : "Deny",
        }),
      );
    });
    expect(save).toHaveBeenCalledOnce();
    const body = screen.getByTestId("kanban-card-body");
    if (input !== "none") fireEvent(body, new Event(input, { bubbles: true }));
    shown = [];
    await act(async () => resolveSave(boardOutcome));
    const sentLine = screen.getByTestId("kanban-answer-sent");
    act(() => {
      for (const run of frames.splice(0)) run(0);
    });
    expect(shown.includes(sentLine), `${action}: ${input}`).toBe(
      input === "none",
    );
  });

  // The thread, the box and the keyboard settle after the first frame, and
  // WebKit moves the body's scroll as they do: one reveal is not enough.
  it("keeps the reply's sent line in view while the card settles, until the reader acts", async () => {
    const observed: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: ResizeObserverCallback) {
          observed.push(() => callback([], this as unknown as ResizeObserver));
        }
        observe() {}
        disconnect() {}
      },
    );
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      frames.push(run);
      return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const desk = desktop({ hylla_card_answer: () => boardOutcome });
    render(
      <KanbanCardDetail
        card={boardCard()}
        {...props}
        client={desk.client}
        person={PERSON}
        recipientsDefault={DEFAULT_TO}
      />,
    );
    openPinnedBox();
    fireEvent.change(
      screen.getByLabelText(
        "Your reply to: Which name should the release use?",
      ),
      { target: { value: "Fjord" } },
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    const sentLine = screen.getByTestId("kanban-answer-sent");
    const body = screen.getByTestId("kanban-card-body");
    act(() => {
      for (const run of frames.splice(0)) run(0);
    });
    expect(shown).toContain(sentLine);
    // The layout moves after the first reveal: the line is brought back.
    shown = [];
    act(() => {
      for (const callback of observed) callback();
    });
    expect(shown, "after a layout change").toContain(sentLine);
    // A scroll the reader did not make, which the card cannot tell from one.
    shown = [];
    body.scrollTop = 40;
    fireEvent.scroll(body);
    expect(shown, "after a scroll nobody made").toContain(sentLine);
    // The reader's own touch: from then on, the body is theirs.
    fireEvent.touchStart(body);
    shown = [];
    act(() => {
      for (const callback of observed) callback();
    });
    body.scrollTop = 0;
    fireEvent.scroll(body);
    act(() => {
      for (const run of frames.splice(0)) run(0);
    });
    expect(shown, "after the reader's touch").not.toContain(sentLine);
  });

  it("opens a ready card on its last comment before any animation frame", () => {
    render(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(shown).toContain(entry(ARRIVED.body));
    expect(entryOf(EARLIER.id).hasAttribute("data-entry-new")).toBe(false);
    expect(entry(ARRIVED.body).hasAttribute("data-entry-new")).toBe(false);
  });

  it("resets intent and the full-thread baseline when the same card closes and reopens", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    fireEvent.pointerDown(screen.getByTestId("kanban-card-body"));
    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(entry(ARRIVED.body).hasAttribute("data-entry-new")).toBe(true);
    view.rerender(<KanbanCardDetail card={null} {...props} />);
    shown = [];
    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(shown).toContain(entry(ARRIVED.body));
    expect(entry(ARRIVED.body).hasAttribute("data-entry-new")).toBe(false);
    expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 600, 1000);
    shown = [];
    const later = {
      ...ARRIVED,
      id: "later-after-reopen",
      body: "A later note.",
    };
    view.rerender(
      <KanbanCardDetail
        card={withComments(EARLIER, ARRIVED, later)}
        {...props}
      />,
    );
    expect(shown).toContain(entry(later.body));
  });

  it("releases the scroller when the card closes", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    scrolledTo(screen.getByTestId("kanban-card-body"), 600, 1000);
    view.rerender(<KanbanCardDetail card={null} {...props} />);
    expect(screen.queryByTestId("kanban-card-body")).toBeNull();
  });

  it("keeps a reader's upward scroll while the held thread is stale", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 600, 1000);
    view.rerender(
      <KanbanCardDetail
        card={{ ...withComments(EARLIER), thread_stale: true }}
        {...props}
      />,
    );
    scrolledTo(body, 0, 1104);
    shown = [];
    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(shown).toEqual([]);
    expect(screen.getByRole("button", { name: "New comment" })).toBeTruthy();
  });

  it("offers a New comment button to a reader higher up, and takes them there on a press", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 0, 1000);
    shown = [];

    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );

    const arrived = entry(ARRIVED.body);
    expect(within(arrived).getByText("New")).toBeTruthy();
    expect(shown).toEqual([]);
    const jump = screen.getByRole("button", { name: "New comment" });
    expect(jump.textContent).toBe("New comment ↓");

    fireEvent.click(jump);
    expect(shown).toContain(arrived);
    expect(document.activeElement).toBe(arrived);
    expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
  });

  it("drops the button once the reader scrolls down to the comment", () => {
    const view = render(
      <KanbanCardDetail card={withComments(EARLIER)} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    scrolledTo(body, 0, 1000);
    view.rerender(
      <KanbanCardDetail card={withComments(EARLIER, ARRIVED)} {...props} />,
    );
    expect(screen.getByRole("button", { name: "New comment" })).toBeTruthy();

    act(() => scrolledTo(body, 600, 1000));
    expect(screen.queryByRole("button", { name: "New comment" })).toBeNull();
  });

  it("a tapped comment push lands on that comment", async () => {
    render(
      <KanbanCardDetail
        card={withComments(EARLIER, ARRIVED)}
        {...props}
        focusQuestionId={ARRIVED.id}
      />,
    );
    const arrived = entry(ARRIVED.body);
    await waitFor(() => expect(document.activeElement).toBe(arrived));
    expect(shown).toContain(arrived);
  });
});
