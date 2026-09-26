// @vitest-environment jsdom

import type { KanbanBoard } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { layoutBoard } from "./board";
import { KanbanBoardView } from "./KanbanBoardView";

afterEach(cleanup);

/** Columns no compiled list ever named, declared out of name order. */
function board(cardColumns: string[]): KanbanBoard {
  return {
    columns: [
      { name: "intake", position: 0 },
      { name: "triage", position: 1 },
      { name: "shipped", position: 2 },
    ],
    runs: [{ id: "hylla.work@main/run/r1", run_id: "r1", workflow: "wf" }],
    cards: cardColumns.map((column, i) => ({
      id: `hylla.work@main/card/r1:s${i}`,
      run_id: "r1",
      step_key: `s${i}`,
      column,
      comments: [],
      questions: [],
      outcomes: [],
    })),
    free_cards: [],
  };
}

describe("StepCard", () => {
  it("is a named button that opens its card, badging comments and OPEN questions only", () => {
    const b = board(["triage"]);
    b.cards[0].comments = [{ id: "c1", author: "a", body: "x" }];
    b.cards[0].questions = [
      { id: "q1", author: "a", body: "open?", answers: [] },
      {
        id: "q2",
        author: "a",
        body: "done?",
        answers: [{ id: "a1", author: "d", body: "yes" }],
      },
    ];
    const onOpenCard = vi.fn();
    render(<KanbanBoardView board={b} runId="r1" onOpenCard={onOpenCard} />);

    const button = screen.getByRole("button", { name: /Open card s0/ });
    expect(screen.getByLabelText("1 comments")).toBeTruthy();
    expect(screen.getByLabelText("1 open questions")).toBeTruthy();
    fireEvent.click(button);
    expect(onOpenCard).toHaveBeenCalledWith(b.cards[0].id, button);
  });
});

describe("KanbanBoardView", () => {
  it("renders a declared column absent from any compiled list, in declared order, with its cards", () => {
    render(<KanbanBoardView board={board(["triage", "triage"])} runId="r1" />);

    const sections = document.querySelectorAll("section[data-column]");
    expect([...sections].map((s) => s.getAttribute("data-column"))).toEqual([
      "intake",
      "triage",
      "shipped",
    ]);
    const triage = document.querySelector('[data-column="triage"]');
    expect(triage).not.toBeNull();
    expect(
      within(triage as HTMLElement)
        .getAllByText(/^s\d$/)
        .map((e) => e.textContent),
    ).toEqual(["s0", "s1"]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("an undeclared card column renders an alert naming the column, never drops the card", () => {
    render(<KanbanBoardView board={board(["triage", "limbo"])} runId="r1" />);

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("limbo");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(within(alert).getByText("s1")).toBeTruthy();
    expect(document.querySelector('[data-column="limbo"]')).toBeNull();
  });

  it("shows only the selected run's cards", () => {
    const b = board(["triage"]);
    b.cards.push({ ...b.cards[0], id: "x", run_id: "r2", step_key: "other" });
    render(<KanbanBoardView board={b} runId="r1" />);
    expect(screen.queryByText("other")).toBeNull();
  });
});

describe("layoutBoard", () => {
  it("groups by declared column and separates undeclared ones", () => {
    const layout = layoutBoard(board(["shipped", "limbo", "limbo"]), "r1");
    expect(layout.columns.map((c) => [c.name, c.cards.length])).toEqual([
      ["intake", 0],
      ["triage", 0],
      ["shipped", 1],
    ]);
    expect(layout.undeclared.map((u) => [u.column, u.cards.length])).toEqual([
      ["limbo", 2],
    ]);
  });
});
