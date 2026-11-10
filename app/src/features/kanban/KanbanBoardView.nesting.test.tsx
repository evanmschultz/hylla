// @vitest-environment jsdom

/**
 * Sub-cards on the board (DL-665 items 1-2): inside their parent by default,
 * with a bubble counting them by column; as their own cards with a chip
 * naming the parent once the person switches that view on.
 */

import { judge } from "@/a11y.test-support";
import { fieldDraftKey, writeFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
  it("shows a standalone sub-card's kind once in its shared header", () => {
    const b: KanbanBoard = {
      ...board(
        [card("p", "ready"), { ...card("c", "done", "p"), kind: "note" }],
        true,
      ),
      card_kinds: [{ name: "note", label: "Note", colour: "grey" }],
    };
    render(<KanbanBoardView board={b} runId={null} />);
    const tile = document
      .querySelector('[data-board-card-id="c"]')
      ?.closest("[data-card-header]") as HTMLElement;
    expect(tile).not.toBeNull();
    expect(within(tile).getAllByText("Note")).toHaveLength(1);
    expect(tile.querySelector('[data-card-kind-colour="grey"]')).not.toBeNull();
    expect(
      screen.getByRole("button", {
        name: "Open Card c, under Card p, kind Note",
      }),
    ).toBeTruthy();
  });
  it("keeps an asking child visible when its parent collapses ordinary children", () => {
    const asking = {
      ...card("ask", "ready", "p"),
      questions: [{ id: "q", answers: [] }],
    } as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), asking, card("quiet", "done", "p")])}
        runId={null}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Collapse sub-cards of Card p" }),
    );
    expect(
      screen.queryByRole("button", { name: /Open Card quiet/ }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Open Card ask" })).toBeTruthy();
    expect(screen.getByText("1 open question")).toBeTruthy();
  });
  it("keeps a collapsed child's unread cue visible before it is ever expanded", () => {
    const asking = {
      ...card("ask", "ready", "p"),
      questions: [{ id: "q", answers: [] }],
    } as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), asking])}
        runId={null}
        seen={new Set()}
      />,
    );
    const row = document.querySelector(
      '[data-sub-card-row="ask"]',
    ) as HTMLElement;
    expect(row.querySelector("[data-unseen]")).not.toBeNull();
    const open = screen.getByRole("button", {
      name: "Open Card ask, sub-card in Ready, 1 open question, new",
    });
    expect(open.className).toContain("font-bold");
  });
  it("keeps a child with only an unsent draft visible when its parent collapses (DL-701 item 7)", () => {
    writeFieldDraft(fieldDraftKey("board-comment", "drafty"), "Not sent yet");
    writeFieldDraft(
      fieldDraftKey("board-answer", "deep", "q"),
      "An answer not sent yet",
    );
    render(
      <KanbanBoardView
        board={board([
          card("p", "ready"),
          card("drafty", "ready", "p"),
          card("middle", "doing", "p"),
          card("deep", "done", "middle"),
          card("quiet", "done", "p"),
        ])}
        runId={null}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Collapse sub-cards of Card p" }),
    );
    const kept = screen.getByRole("list", {
      name: "Attention in sub-cards of Card p",
    });
    expect(
      within(kept)
        .getAllByRole("button", { name: /^Open / })
        .map((b) => b.textContent),
    ).toEqual(["Card drafty", "Card middle"]);
    expect(within(kept).getByText("Unsent draft")).toBeTruthy();
    expect(within(kept).getByText(/Unsent draft in sub-cards/)).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: /Open Card quiet/ }),
    ).toBeNull();
  });
  it("moves a tile, a nested row and a kept row from their own state chips", async () => {
    const onMoveCard = vi.fn().mockResolvedValue("moved");
    const asking = {
      ...card("ask", "ready", "p"),
      questions: [{ id: "q", answers: [] }],
    } as unknown as KanbanFreeCard;
    const onOpenCard = vi.fn();
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), asking])}
        runId={null}
        onMoveCard={onMoveCard}
        onOpenCard={onOpenCard}
      />,
    );
    fireEvent.change(
      screen.getByRole("combobox", { name: "State of Card p" }),
      {
        target: { value: "done" },
      },
    );
    await waitFor(() =>
      expect(onMoveCard).toHaveBeenCalledWith(
        expect.objectContaining({ id: "p" }),
        { column: "done", before: null },
      ),
    );
    fireEvent.change(
      screen.getByRole("combobox", { name: "State of Card ask" }),
      { target: { value: "doing" } },
    );
    await waitFor(() =>
      expect(onMoveCard).toHaveBeenLastCalledWith(
        expect.objectContaining({ id: "ask" }),
        { column: "doing", before: null },
      ),
    );
    // Folded: the asking child is kept, and moves and opens from there.
    fireEvent.click(
      screen.getByRole("button", { name: "Collapse sub-cards of Card p" }),
    );
    fireEvent.change(
      screen.getByRole("combobox", { name: "State of Card ask" }),
      { target: { value: "done" } },
    );
    await waitFor(() => expect(onMoveCard).toHaveBeenCalledTimes(3));
    expect(onMoveCard).toHaveBeenLastCalledWith(
      expect.objectContaining({ id: "ask" }),
      { column: "done", before: null },
    );
    const open = screen.getByRole("button", { name: "Open Card ask" });
    fireEvent.click(open);
    expect(onOpenCard).toHaveBeenCalledWith("ask", open);
    // Every move came back "moved": no row says it was not moved.
    expect(screen.queryByRole("alert")).toBeNull();
  });
  it("opens nothing, and throws nothing, where the board has no opener", () => {
    const asking = {
      ...card("ask", "ready", "p"),
      questions: [{ id: "q", answers: [] }],
    } as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), asking, card("c", "done", "p")])}
        runId={null}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^Open Card p/ }));
    fireEvent.click(screen.getByRole("button", { name: /^Open Card c/ }));
    fireEvent.click(
      screen.getByRole("button", { name: "Collapse sub-cards of Card p" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Open Card ask" }));
    expect(screen.getByRole("button", { name: /^Open Card p/ })).toBeTruthy();
  });
  it("paints each tile's bar in its column's colour and draws no empty count", () => {
    const b = board([card("p", "ready"), { ...card("solo", "doing") }]);
    b.columns = b.columns.map((c) =>
      c.name === "ready" ? { ...c, colour: "blue" } : c,
    );
    render(<KanbanBoardView board={b} runId={null} />);
    const bar = (id: string) =>
      document
        .querySelector(`[data-board-card-id="${id}"]`)
        ?.closest("[data-card-header]")?.parentElement as HTMLElement;
    expect(bar("p").style.borderLeftColor).toBe(
      "var(--board-colour-blue, var(--muted-foreground))",
    );
    expect(bar("solo").style.borderLeftColor).toBe("var(--muted-foreground)");
    expect(document.querySelector("[data-sub-card-counts]")).toBeNull();
  });
  it("keeps a child visible when this device cannot read its drafts", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => {
        throw new Error("unavailable");
      },
      get length() {
        throw new Error("unavailable");
      },
    });
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), card("c", "done", "p")])}
        runId={null}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Collapse sub-cards of Card p" }),
    );
    expect(
      within(
        screen.getByRole("list", { name: "Attention in sub-cards of Card p" }),
      ).getByRole("button", { name: "Open Card c" }),
    ).toBeTruthy();
  });
  it("names only a draft below, with no count of questions", () => {
    writeFieldDraft(fieldDraftKey("board-comment", "deep"), "Not sent");
    render(
      <KanbanBoardView
        board={board([
          card("p", "ready"),
          card("mid", "ready", "p"),
          card("deep", "done", "mid"),
        ])}
        runId={null}
      />,
    );
    expect(
      screen.getByText(
        "Unsent draft in sub-cards (or draft status unavailable)",
      ),
    ).toBeTruthy();
  });
  it("says a refused move on a nested row in words", async () => {
    const onMoveCard = vi.fn().mockResolvedValue("refused");
    render(
      <KanbanBoardView
        board={board([card("p", "ready"), card("c", "ready", "p")])}
        runId={null}
        onMoveCard={onMoveCard}
      />,
    );
    for (const name of ["State of Card p", "State of Card c"]) {
      fireEvent.change(screen.getByRole("combobox", { name }), {
        target: { value: "done" },
      });
      await waitFor(() =>
        expect(
          screen
            .getAllByRole("alert")
            .some((a) => a.textContent?.includes("not moved")),
        ).toBe(true),
      );
    }
    expect(screen.getAllByRole("alert")).toHaveLength(2);
  });
  it("names attention below in exact words, and counts only what is open or written", () => {
    writeFieldDraft(fieldDraftKey("board-comment", "blank"), "   ");
    writeFieldDraft(fieldDraftKey("board-answer", "blank", "q"), "  ");
    const answered = {
      ...card("answered", "done", "mid"),
      questions: [{ id: "q", answers: [{}] }],
    } as unknown as KanbanFreeCard;
    const twice = {
      ...card("twice", "done", "mid"),
      questions: [
        { id: "a", answers: [] },
        { id: "b", answers: [] },
      ],
    } as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([
          card("p", "ready"),
          card("mid", "ready", "p"),
          answered,
          twice,
          card("blank", "done", "mid"),
        ])}
        runId={null}
      />,
    );
    expect(screen.getByText("2 open questions in sub-cards")).toBeTruthy();
    expect(screen.queryByText(/Unsent draft in sub-cards/)).toBeNull();
  });
  it("says one open question in the singular, beside a draft below", () => {
    writeFieldDraft(fieldDraftKey("board-comment", "deep"), "Not sent");
    const asking = {
      ...card("ask", "done", "mid"),
      questions: [{ id: "q", answers: [] }],
    } as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([
          card("p", "ready"),
          card("mid", "ready", "p"),
          asking,
          card("deep", "done", "mid"),
        ])}
        runId={null}
      />,
    );
    expect(
      screen.getByText(
        "1 open question in sub-cards · Unsent draft in sub-cards (or draft status unavailable)",
      ),
    ).toBeTruthy();
  });
  it("counts each card once below a stored loop, never a row's own", () => {
    const asking = (id: string, parent: string) =>
      ({
        ...card(id, "ready", parent),
        questions: [{ id: `q-${id}`, answers: [] }],
      }) as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([asking("a", "b"), asking("b", "a")])}
        runId={null}
      />,
    );
    expect(
      screen.getAllByText("1 open question in sub-cards").length,
    ).toBeGreaterThan(0);
    expect(screen.queryByText(/2 open questions in sub-cards/)).toBeNull();
  });
  it("keeps a route to a grandchild's open question when the root collapses", () => {
    const asking = {
      ...card("grandchild", "done", "child"),
      questions: [{ id: "deep-question", answers: [] }],
    } as unknown as KanbanFreeCard;
    render(
      <KanbanBoardView
        board={board([
          card("root", "ready"),
          card("child", "ready", "root"),
          asking,
        ])}
        runId={null}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Collapse sub-cards of Card root" }),
    );
    expect(
      screen.getByRole("button", { name: /Open Card child/ }),
    ).toBeTruthy();
    expect(screen.getByText(/1 open question in sub-cards/)).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: /Open Card grandchild/ }),
    ).toBeNull();
  });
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
        .getAllByRole("button", { name: /^Open / })
        .map((b) => b.textContent),
    ).toEqual(["Card c2", "Card c1", "Card c3"]);
    // Not tiles of their own: never in their own column, never moved by drag.
    expect(column("done").querySelector("[data-sub-card-id]")).toBeNull();
    expect(document.querySelectorAll("[data-board-card-id]")).toHaveLength(1);
    // Counts describe tiles visible in this column, not rows under another.
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
    expect(screen.getByTestId("kanban-count-doing").textContent).toBe("0");
    expect(screen.getByTestId("kanban-count-ready").textContent).toBe("1");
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

  it("shows only a tile's direct sub-cards; a sub-card's own are counted on its row (DL-684 item 6)", () => {
    const long = "x".repeat(300);
    render(
      <KanbanBoardView
        board={board([
          card("a", "ready"),
          card("b", "ready", "a", long),
          card("c", "done", "b"),
        ])}
        runId={null}
      />,
    );
    const tile = document.querySelector('[data-board-tile="a"]') as HTMLElement;
    expect(
      [...tile.querySelectorAll("[data-sub-card-id]")].map((e) =>
        e.getAttribute("data-sub-card-id"),
      ),
    ).toEqual(["b"]);
    expect(document.querySelector('[data-sub-cards="b"]')).toBeNull();
    const row = screen.getByRole("button", {
      name: `Open ${long}, sub-card in Ready, 1 sub-card: 1 in Done`,
    });
    expect(row.className).toContain("truncate");
    fireEvent.click(screen.getByRole("button", { name: `Expand ${long}` }));
    expect(
      row
        .closest("[data-sub-card-row]")
        ?.querySelector("[data-sub-card-counts]"),
    ).not.toBeNull();
    expect(row.className).toContain("wrap-anywhere");
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("0");
  });

  it("gives a sub-card's row its own marks, said in its name too (DL-684 item 4)", () => {
    const child: KanbanFreeCard = {
      ...card("c", "done", "p"),
      pinned: true,
      kind: "attention",
      colour: "red",
      attachments: [
        { attachment_id: "f1" } as NonNullable<
          KanbanFreeCard["attachments"]
        >[number],
      ],
      questions: [
        {
          id: "q1",
          author: "orchestrator",
          title: "Which?",
          body: "Which?",
          answers: [],
        } as unknown as KanbanFreeCard["questions"][number],
      ],
    };
    const b: KanbanBoard = {
      ...board([card("p", "ready"), child]),
      card_kinds: [{ name: "attention", label: "Attention", colour: "red" }],
    };
    render(
      <KanbanBoardView
        board={b}
        runId={null}
        marks={new Map([["c", "comment" as const]])}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Expand Card c" }));
    const row = screen
      .getByRole("button", {
        name: "Open Card c, sub-card in Done, pinned, found in a comment, 1 open question, 1 linked file, kind Attention, colour red",
      })
      .closest("[data-sub-card-row]") as HTMLElement;
    expect(row.querySelector("[data-pinned-mark]")).not.toBeNull();
    expect(row.querySelector('[data-match-mark="comment"]')).not.toBeNull();
    expect(row.querySelector("[data-open-questions]")?.textContent).toBe(
      "1 open",
    );
    expect(
      row.querySelector('[data-testid="kanban-card-files"]'),
    ).not.toBeNull();
    expect(row.querySelector("[data-card-kind-mark]")?.textContent).toBe(
      "Attention",
    );
    expect(
      row.querySelector("[data-card-colour]")?.getAttribute("data-card-colour"),
    ).toBe("red");
  });

  it("stands a sub-card on its own, with its parent's chip, while the parent is archived, hidden or filtered out (DL-684 item 6)", () => {
    const parentChip = (id: string) =>
      document.querySelector(`[data-board-card-id="${id}"] [data-parent-chip]`)
        ?.textContent;
    // Archived.
    const archived = board([card("c", "done", "p")]);
    archived.archived_cards = [{ ...card("p", "ready"), archived: true }];
    const one = render(<KanbanBoardView board={archived} runId={null} />);
    expect(parentChip("c")).toBe("Under Card p");
    one.unmount();
    // In a hidden column.
    const hidden = board([card("p", "ready"), card("c", "done", "p")]);
    hidden.columns = hidden.columns.map((c) =>
      c.name === "ready" ? { ...c, hidden: true } : c,
    );
    const two = render(<KanbanBoardView board={hidden} runId={null} />);
    expect(parentChip("c")).toBe("Under Card p");
    two.unmount();
    // Filtered out of the view.
    const whole = board([card("p", "ready"), card("c", "done", "p")]);
    render(
      <KanbanBoardView
        board={whole}
        shown={{ ...whole, free_cards: [whole.free_cards[1]] }}
        runId={null}
      />,
    );
    expect(parentChip("c")).toBe("Under Card p");
    expect(screen.getByTestId("kanban-count-done").textContent).toBe("1");
  });

  it("wraps a long parent chip rather than cutting it (narrow screens)", () => {
    const long = `Parent ${"word ".repeat(30)}end`;
    render(
      <KanbanBoardView
        board={board(
          [card("p", "ready", undefined, long), card("c", "done", "p")],
          true,
        )}
        runId={null}
      />,
    );
    const chip = document.querySelector("[data-parent-chip]") as HTMLElement;
    expect(chip.textContent).toBe(`Under ${long}`);
    expect(chip.className).toContain("wrap-anywhere");
    expect(chip.className).not.toContain("truncate");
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
    expect(document.querySelector('[data-sub-cards="p"]')).not.toBeNull();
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
