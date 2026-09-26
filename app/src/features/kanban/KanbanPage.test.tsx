// @vitest-environment jsdom

import type { HyllaClient, KanbanBoard } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import KanbanPage from "./KanbanPage";
import { POLL_INTERVAL_MS } from "./useWorkflowEvents";

afterEach(cleanup);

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
        comments: [],
        questions: [
          {
            id: Q_ID,
            author: "builder",
            body: "may I publish?",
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
      kanbanCardAnswer,
      workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
    } as unknown as HyllaClient;

    render(<KanbanPage client={client} />);
    const cardButton = await screen.findByRole("button", {
      name: "Open card draft",
    });
    fireEvent.click(cardButton);

    const box = await screen.findByLabelText("Answer: may I publish?");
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
        expect(screen.queryByLabelText("Answer: may I publish?")).toBeNull(),
      beforeNextPoll,
    );
    expect(screen.getByRole("dialog").textContent).toContain("answered");

    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Open card draft" }),
    );
  });
});

describe("KanbanPage unknown run status", () => {
  it("says the status is unknown instead of showing the run as in-flight", async () => {
    const client = {
      kanbanBoard: vi.fn(async () => board(false)),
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
