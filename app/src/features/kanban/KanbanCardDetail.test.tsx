// @vitest-environment jsdom

import type { CardAnswerOutcome, HyllaClient, KanbanCard } from "@/lib/hylla";
import { HyllaClientError } from "@/lib/hylla";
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
import { KanbanCardDetail } from "./KanbanCardDetail";

afterEach(cleanup);

const CARD_ID = "hylla.work@main/card/r1:draft";
const OPEN_Q = "hylla.work@main/question/q-open";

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
        body: "which branch?",
        answers: [
          {
            id: "hylla.work@main/answer/a1",
            author: "developer",
            body: "main",
          },
        ],
      },
      { id: OPEN_Q, author: "builder", body: "may I publish?", answers: [] },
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

const outcome: CardAnswerOutcome = {
  answer_id: "hylla.work@main/answer/g1",
  run_id: "r1",
  step_key: "draft",
  run_status: "completed",
};

function clientWith(
  kanbanCardAnswer: HyllaClient["kanbanCardAnswer"],
): HyllaClient {
  return { kanbanCardAnswer } as unknown as HyllaClient;
}

function renderPanel(answer: HyllaClient["kanbanCardAnswer"]) {
  const onAnswered = vi.fn();
  const onClose = vi.fn();
  render(
    <KanbanCardDetail
      card={card()}
      client={clientWith(answer)}
      onAnswered={onAnswered}
      onClose={onClose}
    />,
  );
  return { onAnswered, onClose };
}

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
    expect(
      within(panel).getByLabelText("Answer: may I publish?"),
    ).toBeTruthy();
  });

  it("focuses the answer box when it opens", async () => {
    renderPanel(vi.fn());
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByLabelText("Answer: may I publish?"),
      ),
    );
  });

  it("submitting calls the client with card, question and text, then reports the answer", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    const { onAnswered } = renderPanel(answer);

    fireEvent.change(screen.getByLabelText("Answer: may I publish?"), {
      target: { value: "yes, publish" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });

    expect(answer).toHaveBeenCalledWith(CARD_ID, OPEN_Q, "yes, publish");
    expect(onAnswered).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status").textContent).toContain("completed");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("Ctrl+Enter in the answer box submits it", async () => {
    const answer = vi.fn().mockResolvedValue(outcome);
    renderPanel(answer);
    const box = screen.getByLabelText("Answer: may I publish?");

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
    const box = screen.getByLabelText("Answer: may I publish?");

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
      fireEvent.keyDown(screen.getByLabelText("Answer: may I publish?"), {
        key: "Enter",
        ctrlKey: true,
      });
    });
    expect(answer).not.toHaveBeenCalled();
  });
});
