// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type {
  CardAnswerOutcome,
  KanbanFreeCard,
  KanbanQuestion,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

/**
 * With two or more open questions on a card the pinned box takes none until
 * the reader picks one, or the card was opened onto one, and says so. With
 * one open question the box starts on it.
 */

const CARD = "hylla.work@main/card/two-asks";
const FIRST = "hylla.work@main/question/first";
const SECOND = "hylla.work@main/question/second";
const HINT = "Press Reply on the question you are answering.";

const outcome: CardAnswerOutcome = {
  answer_id: "hylla.work@main/answer/sent",
  run_id: null,
  step_key: null,
  run_status: null,
};

function question(id: string, title: string, answered = false): KanbanQuestion {
  return {
    id,
    author: "orchestrator",
    title,
    body: "",
    caused_by: null,
    sent_at: "2026-11-14T10:00:00Z",
    answers: answered
      ? [{ id: `${id}/answer`, author: "developer", body: "Done." }]
      : [],
  };
}

function cardWith(questions: KanbanQuestion[]): KanbanFreeCard {
  return {
    id: CARD,
    title: "Two asks",
    column: "waiting_on_human",
    branch: null,
    body: "A card with asks.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions,
    outcomes: [],
  };
}

const BOTH = () => [
  question(FIRST, "Which colour?"),
  question(SECOND, "Which name?"),
];

function show(card: KanbanFreeCard, focusQuestionId: string | null = null) {
  const answer = vi.fn().mockResolvedValue(outcome);
  const props = {
    boardCards: [card],
    person: "developer",
    recipientsDefault: ["lead"],
    client: replyDesktop(answer).client,
    focusQuestionId,
    onAnswered: vi.fn(),
    onClose: vi.fn(),
    onDeleted: vi.fn(),
    onArchived: vi.fn(),
    onMoved: vi.fn(),
  };
  const view = render(<KanbanCardDetail card={card} {...props} />);
  const reread = (next: KanbanFreeCard) =>
    view.rerender(<KanbanCardDetail card={next} {...props} />);
  return { answer, reread };
}

const hint = () => document.querySelector("[data-pick-question-hint]");
const replyForm = () => screen.queryByTestId("kanban-answer-form");
const commentBox = () => screen.queryByTestId("kanban-comment-form");

function item(id: string): HTMLElement {
  const found = screen
    .getByTestId("kanban-questions")
    .querySelector<HTMLElement>(`[data-question-id="${id}"]`);
  if (found === null) throw new Error(`question ${id} is not drawn`);
  return found;
}

function boxLabel(): string {
  const label = screen
    .getByTestId("kanban-answer-form")
    .querySelector("[data-composer-head] label");
  return label?.textContent ?? "";
}

describe("the pinned box with several open questions", () => {
  it("takes none, shows the comment box and says to press Reply", () => {
    show(cardWith(BOTH()));
    openPinnedBox();
    expect(replyForm()).toBeNull();
    expect(commentBox()).not.toBeNull();
    expect(hint()?.textContent).toBe(HINT);
  });

  it("starts on the one open question, with no hint", () => {
    show(cardWith([question(FIRST, "Which colour?")]));
    openPinnedBox();
    expect(boxLabel()).toBe("Your reply to: Which colour?");
    expect(hint()).toBeNull();
  });

  it("shows the comment box and no hint with no open question", () => {
    show(cardWith([]));
    openPinnedBox();
    expect(replyForm()).toBeNull();
    expect(commentBox()).not.toBeNull();
    expect(hint()).toBeNull();
  });

  it("takes the question whose Reply was pressed, and the hint goes", () => {
    show(cardWith(BOTH()));
    fireEvent.click(
      within(item(SECOND)).getByRole("button", { name: "Reply" }),
    );
    expect(boxLabel()).toBe("Your reply to: Which name?");
    expect(hint()).toBeNull();
  });

  it("goes back to none, with the hint, on Comment instead", () => {
    show(cardWith(BOTH()));
    fireEvent.click(
      within(item(SECOND)).getByRole("button", { name: "Reply" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    expect(replyForm()).toBeNull();
    expect(hint()?.textContent).toBe(HINT);
  });

  it("takes the question the card was opened onto", () => {
    show(cardWith(BOTH()), SECOND);
    openPinnedBox();
    expect(boxLabel()).toBe("Your reply to: Which name?");
    expect(hint()).toBeNull();
  });

  it("starts on the open one when the other is already answered", () => {
    show(
      cardWith([
        question(FIRST, "Which colour?", true),
        question(SECOND, "Which name?"),
      ]),
    );
    openPinnedBox();
    expect(boxLabel()).toBe("Your reply to: Which name?");
    expect(hint()).toBeNull();
  });

  it("moves to the one left open once a reply to the other is sent here", async () => {
    const { answer } = show(cardWith(BOTH()));
    fireEvent.click(within(item(FIRST)).getByRole("button", { name: "Reply" }));
    fireEvent.change(screen.getByLabelText(/^Your reply to:/), {
      target: { value: "Blue" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(answer).toHaveBeenCalledTimes(1);
    expect(boxLabel()).toBe("Your reply to: Which name?");
    expect(hint()).toBeNull();
  });

  it("stays on the question being typed for when the board is read again", () => {
    const { reread } = show(cardWith(BOTH()));
    fireEvent.click(
      within(item(SECOND)).getByRole("button", { name: "Reply" }),
    );
    fireEvent.change(screen.getByLabelText(/^Your reply to:/), {
      target: { value: "Fjord" },
    });
    reread({ ...cardWith(BOTH()), version: "v2", updated_seq: 2 });
    expect(boxLabel()).toBe("Your reply to: Which name?");
    expect(
      (screen.getByLabelText(/^Your reply to:/) as HTMLTextAreaElement).value,
    ).toBe("Fjord");
    expect(hint()).toBeNull();
  });
});
