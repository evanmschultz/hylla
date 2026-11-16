import type { KanbanFreeCard } from "@/lib/hylla";
import { fireEvent, within } from "@testing-library/react";

/**
 * A board card with two open questions, a follow-up to the first, and one
 * answered that follows up a question on another card.
 */

export const BOARD_ID = "hylla.work@main/card/release";
export const FIRST_Q = "hylla.work@main/question/name";
export const FOLLOW_Q = "hylla.work@main/question/title-bar";

export function boardCard(): KanbanFreeCard {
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

/** The board card with its first question the only open one. */
export function oneAsk(): KanbanFreeCard {
  const shown = boardCard();
  return {
    ...shown,
    questions: shown.questions.filter((q) => q.id !== FOLLOW_Q),
  };
}

/**
 * Presses the first question's Reply: with two open questions the pinned box
 * takes none until the reader picks one.
 */
export function replyFirst(): void {
  const item = document.querySelector<HTMLElement>(
    `[data-question-id="${FIRST_Q}"]`,
  );
  if (item === null) throw new Error("the first question is not drawn");
  fireEvent.click(within(item).getByRole("button", { name: "Reply" }));
}
