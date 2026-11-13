// @vitest-environment jsdom

/**
 * Sub-cards on the board's main view (developer, card "Board UI Fixes",
 * 2026-11-12): never drawn on a column, at any width and under any filter or
 * search. A card's details say how many sub-cards sit directly under it; the
 * opened card lists them (`KanbanCardDetail.nesting.test.tsx`).
 */

import { judge } from "@/a11y.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NO_FILTER, viewBoard } from "./boardView";
import { KanbanBoardView } from "./KanbanBoardView";

beforeEach(stubDraftStorage);
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const card = (
  id: string,
  column: string,
  parent?: string,
  title = `Card ${id}`,
): KanbanFreeCard => ({
  id,
  title,
  column,
  branch: null,
  body: "",
  version: `${id}-v`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...(parent === undefined ? {} : { parent }),
});

/** A board; `separate` is the stored view choice, which no longer counts. */
function board(cards: KanbanFreeCard[], separate = false): KanbanBoard {
  return {
    columns: [
      { name: "ready", label: "Ready", position: 0 },
      { name: "doing", label: "Doing", position: 1 },
      { name: "done", label: "Done", position: 2 },
    ],
    runs: [],
    cards: [],
    free_cards: cards,
    sub_cards_separate: separate,
  };
}

/** A parent in Ready, two sub-cards under it, and one under the first of them. */
const FAMILY = (): KanbanFreeCard[] => [
  card("p", "ready"),
  card("c", "done", "p"),
  card("d", "doing", "p"),
  card("g", "doing", "c"),
];

const drawnIds = (): string[] =>
  [...document.querySelectorAll("[data-board-card-id]")].map(
    (e) => e.getAttribute("data-board-card-id") ?? "",
  );

/** The "Sub-cards" value in a card's opened details. */
function subCardsIn(title: string): string | null | undefined {
  fireEvent.click(
    screen.getByRole("button", { name: `Show details of ${title}` }),
  );
  return document.querySelector("[data-card-data] [data-card-data-sub-cards]")
    ?.textContent;
}

describe("sub-cards on the board's main view", () => {
  it("draws no sub-card on any column, whatever the stored view says", () => {
    for (const separate of [false, true]) {
      const { unmount } = render(
        <KanbanBoardView board={board(FAMILY(), separate)} runId={null} />,
      );
      expect(drawnIds()).toEqual(["p"]);
      expect(document.querySelector("[data-sub-card-row]")).toBeNull();
      expect(screen.queryByRole("list", { name: /Sub-cards of/ })).toBeNull();
      unmount();
    }
  });

  it("counts in each column's header only the cards the column shows", () => {
    render(<KanbanBoardView board={board(FAMILY())} runId={null} />);
    expect(screen.getByTestId("kanban-count-ready").textContent).toBe("1");
    expect(screen.getByTestId("kanban-count-doing").textContent).toBe("0");
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
  });

  it("draws no sub-card while a filter or search lets it through, nor when handed one to show", () => {
    const whole = board(FAMILY());
    // The text matches every card's title; only the parent is drawn.
    const view = viewBoard(whole, null, "board", {
      ...NO_FILTER,
      text: "Card",
    });
    expect(view.shown).toBe(1);
    expect(view.total).toBe(1);
    const one = render(
      <KanbanBoardView board={whole} shown={view.board} runId={null} />,
    );
    expect(drawnIds()).toEqual(["p"]);
    one.unmount();
    render(<KanbanBoardView board={whole} shown={whole} runId={null} />);
    expect(drawnIds()).toEqual(["p"]);
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
  });

  it("says in a card's details how many sub-cards sit directly under it", () => {
    render(<KanbanBoardView board={board(FAMILY())} runId={null} />);
    // "c" and "d" are under "p"; "g" is under "c", not under "p" directly.
    expect(subCardsIn("Card p")).toBe("2");
    const row = document.querySelector("[data-card-data] dl") as HTMLElement;
    expect(row.textContent).toContain("Sub-cards2");
  });

  it("shows no Sub-cards row for a card with none", () => {
    render(
      <KanbanBoardView board={board([card("p", "ready")])} runId={null} />,
    );
    expect(subCardsIn("Card p")).toBeUndefined();
    expect(
      (document.querySelector("[data-card-data] dl") as HTMLElement)
        .textContent,
    ).not.toContain("Sub-cards");
  });

  it("does not count an archived sub-card", () => {
    const b = board([card("p", "ready"), card("c", "done", "p")]);
    b.archived_cards = [{ ...card("old", "done", "p"), archived: true }];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(subCardsIn("Card p")).toBe("1");
  });

  it("draws no sub-card whose parent is archived or not on the board", () => {
    const b = board([card("c", "done", "p"), card("lost", "ready", "gone")]);
    b.archived_cards = [{ ...card("p", "ready"), archived: true }];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(drawnIds()).toEqual([]);
  });

  it("passes axe with sub-cards on the board and a card's details open", async () => {
    const { container } = render(
      <KanbanBoardView
        board={board(FAMILY())}
        runId={null}
        onOpenCard={vi.fn()}
      />,
    );
    await judge(container);
    fireEvent.click(
      screen.getByRole("button", { name: "Show details of Card p" }),
    );
    await judge(container);
  });
});
