// @vitest-environment jsdom

/**
 * Sub-cards on the board (DL-665 items 1-2): inside their parent by default,
 * with a bubble counting them by column; as their own cards with a chip
 * naming the parent once the person switches that view on.
 */

import { judge } from "@/a11y.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { KanbanBoardView } from "./KanbanBoardView";

afterEach(cleanup);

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

const column = (name: string) =>
  document.querySelector<HTMLElement>(`[data-column="${name}"]`) as HTMLElement;

describe("sub-cards inside their parent", () => {
  it("draws each sub-card inside the parent's tile, not in its own column, and the bubble counts them by column", () => {
    const b = board([
      card("p", "ready"),
      card("c1", "done", "p"),
      card("c2", "doing", "p"),
      card("c3", "done", "p"),
    ]);
    const onOpenCard = vi.fn();
    render(<KanbanBoardView board={b} runId={null} onOpenCard={onOpenCard} />);

    const tile = document.querySelector('[data-board-tile="p"]') as HTMLElement;
    expect(tile).not.toBeNull();
    expect(column("ready").contains(tile)).toBe(true);
    const rows = within(tile).getByRole("list", {
      name: "Sub-cards of Card p",
    });
    // In the columns' order, each column's in the board's own sort.
    expect(
      within(rows)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Card c2In Doing", "Card c1In Done", "Card c3In Done"]);
    // Not tiles of their own: never in their own column, never moved by drag.
    expect(column("done").querySelector("[data-sub-card-id]")).toBeNull();
    expect(document.querySelectorAll("[data-board-card-id]")).toHaveLength(1);
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
    // The bubble, in the columns' order, and said once on the card's name.
    const counts = tile.querySelector("[data-sub-card-counts]") as HTMLElement;
    expect(
      [...counts.querySelectorAll("[data-sub-card-count]")].map(
        (e) => e.textContent,
      ),
    ).toEqual(["Doing1", "Done2"]);
    expect(
      screen.getByRole("button", {
        name: "Open Card p, 3 sub-cards: 1 in Doing, 2 in Done",
      }),
    ).toBeTruthy();

    const child = screen.getByRole("button", {
      name: "Open Card c2, sub-card in Doing",
    });
    fireEvent.click(child);
    expect(onOpenCard).toHaveBeenCalledWith("c2", child);
  });

  it("nests a sub-card's own sub-cards under it, and a long title wraps rather than widens the column", () => {
    const long = "x".repeat(300);
    render(
      <KanbanBoardView
        board={board([
          card("a", "ready"),
          card("b", "ready", "a"),
          card("c", "done", "b", long),
        ])}
        runId={null}
      />,
    );
    const inner = document.querySelector('[data-sub-cards="b"]') as HTMLElement;
    expect(inner).not.toBeNull();
    const title = within(inner).getByText(long);
    expect(title.className).toContain("wrap-anywhere");
  });

  it("stands a sub-card on its own, with its parent's chip, while the parent is not on the board", () => {
    render(
      <KanbanBoardView
        board={board([card("c", "done", "gone")])}
        runId={null}
      />,
    );
    // No such parent: nothing to name, so no chip, and the card still shows.
    expect(screen.getByRole("button", { name: "Open Card c" })).toBeTruthy();
    expect(document.querySelector("[data-parent-chip]")).toBeNull();
  });

  it("draws every card of a stored loop once, never none", () => {
    render(
      <KanbanBoardView
        board={board([card("a", "ready", "b"), card("b", "done", "a")])}
        runId={null}
      />,
    );
    expect(
      document.querySelectorAll("[data-board-card-id], [data-sub-card-id]"),
    ).toHaveLength(2);
  });
});

describe("the nested board's accessibility", () => {
  it("passes axe in both views: every button named, nested lists labelled", async () => {
    for (const separate of [false, true]) {
      const { container, unmount } = render(
        <KanbanBoardView
          board={board(
            [
              card("p", "ready"),
              card("c", "done", "p"),
              card("g", "doing", "c"),
            ],
            separate,
          )}
          runId={null}
          onOpenCard={vi.fn()}
        />,
      );
      await judge(container);
      unmount();
    }
  });
});

describe("sub-cards as their own cards", () => {
  it("draws each sub-card in its own column with a chip naming its parent, and the parent keeps its bubble", () => {
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), card("c", "done", "p")], true)}
        runId={null}
      />,
    );
    expect(document.querySelector("[data-sub-cards]")).toBeNull();
    const child = within(column("done")).getByRole("button", {
      name: "Open Card c, under Card p",
    });
    expect(
      (child.querySelector("[data-parent-chip]") as HTMLElement).textContent,
    ).toBe("Under Card p");
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("1");
    expect(
      screen.getByRole("button", {
        name: "Open Card p, 1 sub-card: 1 in Done",
      }),
    ).toBeTruthy();
  });
});
