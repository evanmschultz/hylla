// @vitest-environment jsdom

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { ArrowDown01Icon, ArrowUp01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { layoutBoard } from "./board";
import { NO_FILTER, viewBoard } from "./boardView";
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
      author: "runtime",
      created_seq: i + 1,
      topped_seq: i + 1,
      updated_seq: i + 1,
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
      {
        id: "q1",
        author: "a",
        title: null,
        body: "open?",
        caused_by: null,
        answers: [],
      },
      {
        id: "q2",
        author: "a",
        title: null,
        body: "done?",
        caused_by: null,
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

  it("counts no line of the card's history as a comment", () => {
    const b = board(["triage"]);
    b.cards[0].comments = [{ id: "c1", author: "a", body: "x" }];
    b.cards[0].history = [
      { id: "h1", kind: "board_change", author: "a", body: "Moved." },
      { id: "h2", kind: "board_change", author: "a", body: "Pinned." },
    ];
    render(<KanbanBoardView board={b} runId="r1" />);
    expect(screen.getByLabelText("1 comments")).toBeTruthy();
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
    // Newest first: s1 was written after s0.
    expect(
      within(triage as HTMLElement)
        .getAllByText(/^s\d$/)
        .map((e) => e.textContent),
    ).toEqual(["s1", "s0"]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("heads and names each column by its declared label, and one with none by its readable id", () => {
    const b = board(["triage"]);
    b.columns = [
      { name: "waiting_on_human", label: "Waiting on you", position: 0 },
      { name: "needs_a-second look", label: null, position: 1 },
      { name: "triage", position: 2 },
    ];
    render(<KanbanBoardView board={b} runId="r1" />);

    expect(
      [...document.querySelectorAll("[data-column-label]")].map(
        (e) => e.textContent,
      ),
    ).toEqual(["Waiting on you", "Needs a second look", "Triage"]);
    // The id stays the selector and the join key; the words are the name.
    const waiting = screen.getByRole("region", { name: "Waiting on you" });
    expect(waiting.getAttribute("data-column")).toBe("waiting_on_human");
    expect(document.body.textContent).not.toContain("waiting_on_human");
    expect(screen.getByTestId("kanban-count-triage").textContent).toBe("1");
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

function freeCard(id: string, column: string, seq = 1): KanbanFreeCard {
  return {
    id,
    title: `Title ${id}`,
    column,
    branch: null,
    body: "",
    version: `${id}-v1`,
    author: "orch",
    created_seq: seq,
    topped_seq: seq,
    updated_seq: seq,
    comments: [],
    questions: [
      {
        id: `${id}-q`,
        author: "orch",
        title: null,
        body: "which?",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
  };
}

describe("BoardCard", () => {
  it("sits in its declared column beside the run's steps, whatever run is selected", () => {
    const b = board(["triage"]);
    b.free_cards = [freeCard("k1", "triage")];
    const onOpenCard = vi.fn();
    render(<KanbanBoardView board={b} runId="r1" onOpenCard={onOpenCard} />);

    const triage = document.querySelector(
      '[data-column="triage"]',
    ) as HTMLElement;
    const button = within(triage).getByRole("button", {
      name: "Open Title k1, 1 open question",
    });
    expect(button.getAttribute("data-board-card-id")).toBe("k1");
    // A board card is not a step: step selectors never pick it up.
    expect(button.hasAttribute("data-card-id")).toBe(false);
    expect(within(triage).getByText("s0")).toBeTruthy();
    expect(screen.getByTestId("kanban-count-triage").textContent).toBe("2");
    fireEvent.click(button);
    expect(onOpenCard).toHaveBeenCalledWith("k1", button);
  });

  // Item 3 of card 2b257405: who made a card is heard after its name; seen in
  // its details (card "Board UI Fixes").
  it("says who made it in its details, and a screen reader hears it after the name", () => {
    const b = board(["triage"]);
    b.free_cards = [{ ...freeCard("k1", "triage"), author: "planner" }];
    render(<KanbanBoardView board={b} runId={null} />);
    const button = screen.getByRole("button", {
      name: "Open Title k1, 1 open question",
    });
    expect(
      screen.getByRole("button", {
        name: "Open Title k1, 1 open question",
        description: "by planner",
      }),
    ).toBe(button);
    expect(document.querySelector("[data-card-author]")).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "Show card data of Title k1" }),
    );
    expect(document.querySelector("[data-card-author]")?.textContent).toBe(
      "planner",
    );
  });

  describe('its details (card "Board UI Fixes")', () => {
    function shown(): HTMLElement {
      const b = board(["triage"]);
      b.columns = [
        {
          name: "triage",
          label: "Waiting on you",
          position: 0,
          colour: "purple",
        },
      ];
      b.free_cards = [
        {
          ...freeCard("k1", "triage"),
          sent_at: "2026-10-24T13:55:00Z",
          kind: "note",
        },
      ];
      b.card_kinds = [{ name: "note", label: "Note", colour: "grey" }];
      render(
        <KanbanBoardView
          board={b}
          runId={null}
          seen={new Set()}
          onMoveCard={vi.fn()}
        />,
      );
      return document.querySelector("[data-board-card-tile]") as HTMLElement;
    }
    const toggle = () =>
      screen.getByRole("button", { name: /card data of Title k1$/ });
    /** The arrow's own drawing, to tell up from down by what is drawn. */
    const drawn = (icon: typeof ArrowUp01Icon) =>
      renderToStaticMarkup(<HugeiconsIcon icon={icon} />).match(
        / d="[^"]+"/,
      )?.[0] as string;

    it("point down while closed, as the data opens below, and up while open", () => {
      shown();
      expect(drawn(ArrowDown01Icon)).not.toBe(drawn(ArrowUp01Icon));
      const arrow = () =>
        toggle().querySelector("[data-fold-arrow]")?.outerHTML ?? "";
      expect(arrow()).toContain(drawn(ArrowDown01Icon));
      fireEvent.click(toggle());
      expect(arrow()).toContain(drawn(ArrowUp01Icon));
    });

    it("are closed by default, behind a named down arrow button at the card's foot", () => {
      const tile = shown();
      const button = toggle();
      expect(button.tagName).toBe("BUTTON");
      expect(button.getAttribute("aria-label")).toBe(
        "Show card data of Title k1",
      );
      expect(button.getAttribute("title")).toBe("Show card data");
      expect(button.getAttribute("aria-expanded")).toBe("false");
      expect(button.querySelector("[data-fold-arrow]")).not.toBeNull();
      // The touch size every board button keeps.
      expect(button.getAttribute("data-size")).toBe("icon-touch");
      // Drawn small so the foot row stays low; its pseudo-element keeps the
      // 44 px target, which the end-to-end board test measures.
      const classes = button.className.split(" ");
      expect(classes).toContain("size-7");
      expect(classes).not.toContain("size-(--touch-target)");
      expect(classes).toContain("after:-inset-2");
      expect(tile.lastElementChild?.contains(button)).toBe(true);
      expect(tile.querySelector("[data-card-data]")).toBeNull();
      expect(within(tile).queryByText("Waiting on you")).toBeNull();
    });

    it("open on the button and close on it again, named for what it does", () => {
      const tile = shown();
      fireEvent.click(toggle());
      const button = toggle();
      expect(button.getAttribute("aria-expanded")).toBe("true");
      expect(button.getAttribute("aria-label")).toBe(
        "Hide card data of Title k1",
      );
      const data = tile.querySelector("[data-card-data]") as HTMLElement;
      expect(button.getAttribute("aria-controls")).toBe(data.id);
      const facts = [...data.querySelectorAll("dt")].map((d) => d.textContent);
      expect(facts).toEqual(["Column", "By", "Written"]);
      expect(within(data).getByText("orch")).toBeTruthy();
      expect(data.querySelector("time")?.getAttribute("dateTime")).toBe(
        "2026-10-24T13:55:00Z",
      );
      fireEvent.click(button);
      expect(toggle().getAttribute("aria-expanded")).toBe("false");
      expect(tile.querySelector("[data-card-data]")).toBeNull();
    });

    it("say the column in words beside its colour, never as a select or a menu", () => {
      const tile = shown();
      fireEvent.click(toggle());
      const column = tile.querySelector(
        "[data-card-data-column]",
      ) as HTMLElement;
      expect(column.textContent).toBe("Waiting on you");
      expect(
        (column.querySelector("[data-card-data-colour]") as HTMLElement).style
          .backgroundColor,
      ).toContain("purple");
      expect(tile.querySelector("select")).toBeNull();
      expect(within(tile).queryByRole("combobox")).toBeNull();
      expect(within(tile).queryByRole("listbox")).toBeNull();
      expect(within(tile).queryByRole("menu")).toBeNull();
      expect(tile.querySelector("[aria-haspopup]")).toBeNull();
    });

    it("leave the card's face to its title, with its bubble at the tile's corner", () => {
      const tile = shown();
      // No state chip shares the title's line.
      expect(tile.querySelector("[data-state-chip]")).toBeNull();
      expect(tile.querySelector("[data-card-header]")).toBeNull();
      const title = screen.getByRole("button", { name: /^Open Title k1/ });
      expect(title.className).toContain("w-full");
      // The bubble sits on the tile itself, not inside the title.
      const bubble = tile.querySelector("[data-unseen]") as HTMLElement;
      expect(bubble.parentElement).toBe(tile);
      expect(bubble.className).toContain("-top-1");
      expect(bubble.className).toContain("-right-1");
      expect(tile.className).toContain("relative");
      // The kind keeps its colour on the face; the open question asks there.
      expect(
        tile.querySelector('[data-card-kind-colour="grey"]'),
      ).not.toBeNull();
      expect(tile.querySelector("[data-open-questions]")).not.toBeNull();
    });

    it("are closed again on every new draw, never remembered per card", () => {
      shown();
      fireEvent.click(toggle());
      cleanup();
      shown();
      expect(toggle().getAttribute("aria-expanded")).toBe("false");
    });
  });

  // jsdom lays nothing out, so this holds the class contract only; the real
  // app's narrow side board is where the title is seen inside the card.
  it("keeps an unbroken long title inside the card, breaking it anywhere", () => {
    const b = board(["triage"]);
    b.free_cards = [{ ...freeCard("k1", "triage"), title: "a".repeat(120) }];
    render(<KanbanBoardView board={b} runId={null} />);
    const title = screen.getByText("a".repeat(120));
    expect(title.classList.contains("max-w-full")).toBe(true);
    expect(title.classList.contains("wrap-anywhere")).toBe(true);
  });

  it("a run's step card says who made it too", () => {
    render(<KanbanBoardView board={board(["triage"])} runId="r1" />);
    const button = screen.getByRole("button", {
      name: /Open card s0/,
      description: "by runtime",
    });
    expect(button.querySelector("[data-card-author]")?.textContent).toBe(
      "by runtime",
    );
  });

  it("shows with no run selected", () => {
    const b = board(["triage"]);
    b.free_cards = [freeCard("k1", "shipped")];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(screen.queryByText("s0")).toBeNull();
    expect(
      within(
        document.querySelector('[data-column="shipped"]') as HTMLElement,
      ).getByText("Title k1"),
    ).toBeTruthy();
  });

  it("in an undeclared column is named in the alert, never dropped", () => {
    const b = board([]);
    b.free_cards = [freeCard("k1", "limbo")];
    render(<KanbanBoardView board={b} runId="r1" />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("limbo");
    expect(within(alert).getByText("Title k1")).toBeTruthy();
  });
});

describe("order and filters", () => {
  /** Board-card titles in one column, top to bottom. */
  function titlesIn(column: string): string[] {
    const section = document.querySelector(
      `[data-column="${column}"]`,
    ) as HTMLElement;
    return [...section.querySelectorAll("[data-board-card-id]")].map(
      (e) => e.getAttribute("data-board-card-id") ?? "",
    );
  }

  it("puts the newest card first in every column by default, whatever the id order", () => {
    const b = board([]);
    // Ids sort a, b, c; the writes ran c, a, b.
    b.free_cards = [
      freeCard("a", "triage", 20),
      freeCard("b", "triage", 30),
      freeCard("c", "triage", 10),
    ];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(titlesIn("triage")).toEqual(["b", "a", "c"]);
  });

  it("shows only the chosen column, and still refuses an undeclared one the filter hides", () => {
    const b = board(["triage", "limbo"]);
    b.free_cards = [freeCard("k1", "intake")];
    const shown = viewBoard(b, "r1", "newest", {
      ...NO_FILTER,
      column: "intake",
    }).board;
    render(
      <KanbanBoardView
        board={b}
        shown={shown}
        onlyColumn="intake"
        runId="r1"
      />,
    );
    expect(
      [...document.querySelectorAll("section[data-column]")].map((s) =>
        s.getAttribute("data-column"),
      ),
    ).toEqual(["intake"]);
    expect(titlesIn("intake")).toEqual(["k1"]);
    const alert = screen.getByRole("alert");
    expect(within(alert).getByText("s1")).toBeTruthy();
  });
});

describe("pin, archive and hidden columns", () => {
  it("a pinned card says so, seen and heard", () => {
    const b = board([]);
    b.free_cards = [{ ...freeCard("k1", "triage"), pinned: true }];
    render(<KanbanBoardView board={b} runId={null} />);
    const button = screen.getByRole("button", { name: /^Open Title k1/ });
    expect(button.getAttribute("aria-label")).toContain(", pinned");
    expect(button.querySelector("[data-pinned-mark]")).not.toBeNull();
  });

  it("a hidden column is not on the board", () => {
    const b = board([]);
    b.columns[1] = { ...b.columns[1], hidden: true };
    b.free_cards = [freeCard("k1", "triage")];
    render(<KanbanBoardView board={b} runId={null} />);
    expect(document.querySelector('[data-column="triage"]')).toBeNull();
    expect(screen.queryByText("Title k1")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // What the lane holds and how it restores is `ArchivedLane.test.tsx`'s;
  // the strip owes only where it goes, and when.
  it("the Archived lane shows last when the person shows it, and not under one column", () => {
    const b = board([]);
    const lane = (
      <section aria-label="Archived" data-archived-lane="">
        lane
      </section>
    );
    const { rerender } = render(
      <KanbanBoardView board={b} runId={null} archivedLane={lane} />,
    );
    expect(screen.queryByRole("region", { name: "Archived" })).toBeNull();

    b.archived_lane_shown = true;
    rerender(<KanbanBoardView board={b} runId={null} archivedLane={lane} />);
    const sections = [...document.querySelectorAll("section")];
    const shown = screen.getByRole("region", { name: "Archived" });
    expect(sections.slice(-1)[0]).toBe(shown);
    expect(shown.closest("[data-column-strip]")).not.toBeNull();

    rerender(
      <KanbanBoardView
        board={b}
        runId={null}
        onlyColumn="triage"
        archivedLane={lane}
      />,
    );
    expect(screen.queryByRole("region", { name: "Archived" })).toBeNull();
  });
});

describe("moving a card", () => {
  function twoColumns(): KanbanBoard {
    const b = board([]);
    b.free_cards = [
      { ...freeCard("a", "intake", 3), position: 0 },
      { ...freeCard("b", "intake", 2), position: 1 },
      { ...freeCard("c", "intake", 1), position: 2 },
    ];
    return b;
  }

  describe("by key", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());
    /** The keys rest: the presses so far are made. */
    const rest = () => act(() => vi.advanceTimersByTime(1000));

    it("Alt with an arrow key moves the focused card once the keys rest, and its name says how", () => {
      const b = twoColumns();
      const onMoveCard = vi.fn();
      render(
        <KanbanBoardView board={b} runId={null} onMoveCard={onMoveCard} />,
      );
      const button = screen.getByRole("button", { name: /^Open Title c/ });
      expect(
        screen.getByRole("button", {
          name: /^Open Title c/,
          description: /Alt and the arrow keys move it/,
        }),
      ).toBe(button);
      fireEvent.keyDown(button, { key: "ArrowUp", altKey: true });
      // Drawn where it will land before the move is made.
      expect(onMoveCard).not.toHaveBeenCalled();
      const line = document.querySelector("[data-drop-line]");
      expect(line?.nextElementSibling?.textContent).toContain("Title b");
      rest();
      expect(onMoveCard).toHaveBeenLastCalledWith(b.free_cards[2], {
        column: "intake",
        before: "b",
      });
      expect(document.querySelector("[data-drop-line]")).toBeNull();
      fireEvent.keyDown(button, { key: "ArrowRight", altKey: true });
      rest();
      expect(onMoveCard).toHaveBeenLastCalledWith(b.free_cards[2], {
        column: "triage",
        before: null,
      });
      // An arrow alone still scrolls and moves nothing.
      fireEvent.keyDown(button, { key: "ArrowUp" });
      rest();
      expect(onMoveCard).toHaveBeenCalledTimes(2);
    });

    it("a run of presses is one move, to where they all leave the card", () => {
      const b = twoColumns();
      const onMoveCard = vi.fn();
      render(
        <KanbanBoardView board={b} runId={null} onMoveCard={onMoveCard} />,
      );
      const button = screen.getByRole("button", { name: /^Open Title c/ });
      for (let n = 0; n < 5; n += 1) {
        fireEvent.keyDown(button, { key: "ArrowUp", altKey: true });
        act(() => vi.advanceTimersByTime(100));
      }
      fireEvent.keyDown(button, { key: "ArrowRight", altKey: true });
      expect(onMoveCard).not.toHaveBeenCalled();
      rest();
      expect(onMoveCard).toHaveBeenCalledTimes(1);
      expect(onMoveCard).toHaveBeenCalledWith(b.free_cards[2], {
        column: "triage",
        before: null,
      });
    });

    it("an arrow that leads nowhere says so instead of moving", () => {
      const b = twoColumns();
      const onMoveCard = vi.fn();
      const onNotMoved = vi.fn();
      render(
        <KanbanBoardView
          board={b}
          runId={null}
          onMoveCard={onMoveCard}
          onNotMoved={onNotMoved}
        />,
      );
      const button = screen.getByRole("button", { name: /^Open Title a/ });
      fireEvent.keyDown(button, { key: "ArrowUp", altKey: true });
      rest();
      expect(onMoveCard).not.toHaveBeenCalled();
      expect(onNotMoved).toHaveBeenCalledWith("“Title a” can't move that way.");
    });
  });

  /**
   * Lays the strip out: columns 200px wide side by side, cards 40px tall,
   * the strip showing `width` px of them.
   */
  function layOut(width = 1000): void {
    const rect = (left: number, top: number, w: number, h: number) =>
      ({
        left,
        top,
        right: left + w,
        bottom: top + h,
        width: w,
        height: h,
        x: left,
        y: top,
        toJSON: () => ({}),
      }) as DOMRect;
    const strip = document.querySelector<HTMLElement>("[data-column-strip]");
    if (strip !== null)
      strip.getBoundingClientRect = () => rect(0, 0, width, 600);
    document.querySelectorAll("section[data-column]").forEach((s, i) => {
      (s as HTMLElement).getBoundingClientRect = () =>
        rect(i * 220, 0, 200, 600);
      s.querySelectorAll("[data-board-card-id]").forEach((c, j) => {
        (c as HTMLElement).getBoundingClientRect = () =>
          rect(i * 220, 40 + j * 50, 200, 40);
      });
    });
  }

  it("a mouse drag drops the card where the pointer lets go, and opens nothing", () => {
    const b = twoColumns();
    const onMoveCard = vi.fn();
    const onOpenCard = vi.fn();
    render(
      <KanbanBoardView
        board={b}
        runId={null}
        onMoveCard={onMoveCard}
        onOpenCard={onOpenCard}
      />,
    );
    layOut();
    const card = screen.getByRole("button", { name: /^Open Title c/ });
    const at = { pointerId: 1, pointerType: "mouse", button: 0 };
    fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
    fireEvent.pointerMove(window, { ...at, clientX: 60, clientY: 100 });
    fireEvent.pointerMove(window, { ...at, clientX: 60, clientY: 45 });
    // On the body: a panel with a transform would pin "fixed" to itself.
    expect(document.querySelector("[data-drag-ghost]")?.parentElement).toBe(
      document.body,
    );
    expect(document.querySelector("[data-drop-line]")).not.toBeNull();
    fireEvent.pointerUp(window, { ...at, clientX: 60, clientY: 45 });
    fireEvent.click(card);
    expect(onMoveCard).toHaveBeenCalledWith(b.free_cards[2], {
      column: "intake",
      before: "a",
    });
    expect(onOpenCard).not.toHaveBeenCalled();
    expect(document.querySelector("[data-drag-ghost]")).toBeNull();
  });

  it("a drop outside every column, or Escape, puts the card back", () => {
    const b = twoColumns();
    const onMoveCard = vi.fn();
    render(<KanbanBoardView board={b} runId={null} onMoveCard={onMoveCard} />);
    layOut();
    const card = screen.getByRole("button", { name: /^Open Title c/ });
    const at = { pointerId: 1, pointerType: "mouse", button: 0 };
    fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
    fireEvent.pointerMove(window, { ...at, clientX: 210, clientY: 150 });
    fireEvent.pointerUp(window, { ...at, clientX: 210, clientY: 150 });
    fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
    fireEvent.pointerMove(window, { ...at, clientX: 300, clientY: 150 });
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.pointerUp(window, { ...at, clientX: 300, clientY: 150 });
    expect(onMoveCard).not.toHaveBeenCalled();
    expect(document.querySelector("[data-drag-ghost]")).toBeNull();
  });

  // Real app: held over the side rail beside the strip, a card landed in a
  // column the strip had scrolled out of sight.
  it("a drop past the strip's edge, over a column it hides, puts the card back", () => {
    const b = twoColumns();
    const onMoveCard = vi.fn();
    render(<KanbanBoardView board={b} runId={null} onMoveCard={onMoveCard} />);
    // The strip shows the first column and 30px of the second.
    layOut(250);
    const card = screen.getByRole("button", { name: /^Open Title c/ });
    const at = { pointerId: 1, pointerType: "mouse", button: 0 };
    fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
    fireEvent.pointerMove(window, { ...at, clientX: 300, clientY: 150 });
    // The card under the pointer says letting go puts it back.
    expect(document.querySelector("[data-drag-ghost]")?.textContent).toContain(
      "Let go to put it back.",
    );
    fireEvent.pointerUp(window, { ...at, clientX: 300, clientY: 150 });
    expect(onMoveCard).not.toHaveBeenCalled();
    // In the part of it the strip shows, the second column takes the card.
    fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
    fireEvent.pointerMove(window, { ...at, clientX: 240, clientY: 150 });
    fireEvent.pointerUp(window, { ...at, clientX: 240, clientY: 150 });
    expect(onMoveCard).toHaveBeenCalledTimes(1);
    const second = document
      .querySelectorAll("section[data-column]")[1]
      ?.getAttribute("data-column");
    expect(second).toBeTruthy();
    expect(onMoveCard.mock.calls[0][1]).toMatchObject({ column: second });
  });

  it("held inside a side of the strip the card turns it; held past it, nothing turns", () => {
    vi.useFakeTimers();
    try {
      const b = twoColumns();
      render(<KanbanBoardView board={b} runId={null} onMoveCard={vi.fn()} />);
      layOut(250);
      const strip = document.querySelector<HTMLElement>("[data-column-strip]");
      if (strip === null) throw new Error("no strip");
      let left = 0;
      Object.defineProperty(strip, "scrollLeft", {
        configurable: true,
        get: () => left,
        set: (v: number) => {
          left = v;
        },
      });
      const card = screen.getByRole("button", { name: /^Open Title c/ });
      const at = { pointerId: 1, pointerType: "mouse", button: 0 };
      fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
      fireEvent.pointerMove(window, { ...at, clientX: 300, clientY: 150 });
      act(() => {
        vi.advanceTimersByTime(300);
      });
      expect(left).toBe(0);
      fireEvent.pointerMove(window, { ...at, clientX: 240, clientY: 150 });
      act(() => {
        vi.advanceTimersByTime(300);
      });
      expect(left).toBeGreaterThan(0);
      fireEvent.keyDown(window, { key: "Escape" });
    } finally {
      vi.useRealTimers();
    }
  });

  it("a click with no drag still opens the card", () => {
    const b = twoColumns();
    const onMoveCard = vi.fn();
    const onOpenCard = vi.fn();
    render(
      <KanbanBoardView
        board={b}
        runId={null}
        onMoveCard={onMoveCard}
        onOpenCard={onOpenCard}
      />,
    );
    layOut();
    const card = screen.getByRole("button", { name: /^Open Title c/ });
    const at = { pointerId: 1, pointerType: "mouse", button: 0 };
    fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
    fireEvent.pointerMove(window, { ...at, clientX: 52, clientY: 151 });
    fireEvent.pointerUp(window, { ...at, clientX: 52, clientY: 151 });
    fireEvent.click(card, { detail: 1 });
    expect(onOpenCard).toHaveBeenCalledTimes(1);
    expect(onOpenCard).toHaveBeenCalledWith("c", card);
    expect(onMoveCard).not.toHaveBeenCalled();
  });

  describe("a press opens the card it began on", () => {
    const mouse = { pointerId: 1, pointerType: "mouse", button: 0 };
    const at = { clientX: 50, clientY: 150 };
    /** A pointer's click: a browser counts it, where a key's click is 0. */
    const pointerClick = { detail: 1 };

    function setUp(onOpenCard = vi.fn(), pressed = "c") {
      const b = twoColumns();
      const view = render(
        <KanbanBoardView
          board={b}
          runId={null}
          onMoveCard={vi.fn()}
          onOpenCard={onOpenCard}
        />,
      );
      layOut();
      const card = screen.getByRole("button", {
        name: new RegExp(`^Open Title ${pressed}`),
      });
      const list = card.closest("[data-board-card-tile]")?.parentElement;
      if (list == null) throw new Error("no column list");
      return { b, view, card, list, onOpenCard };
    }

    /** The board read again with card c changed and topped, drawn first. */
    function cToTop(b: KanbanBoard): KanbanBoard {
      return {
        ...b,
        free_cards: b.free_cards.map((c) =>
          c.id === "c"
            ? { ...c, topped_seq: 4, updated_seq: 4, position: 0 }
            : { ...c, position: (c.position ?? 0) + 1 },
        ),
      };
    }

    /**
     * A card view drawn where the board was, as the phone draws it, with a
     * Back button and a reply box: what a stray click must not reach.
     */
    function drawOpenCard() {
      const back = vi.fn();
      const reply = vi.fn();
      const view = document.createElement("div");
      const backButton = document.createElement("button");
      backButton.textContent = "Back";
      backButton.addEventListener("click", back);
      const box = document.createElement("textarea");
      box.setAttribute("aria-label", "Reply");
      box.addEventListener("mousedown", reply);
      box.addEventListener("click", reply);
      view.append(backButton, box);
      document.body.append(view);
      return { backButton, box, back, reply, remove: () => view.remove() };
    }

    // Gate run, WebKit: a board read during the press topped a card above
    // the pressed one; React moved the pressed tile's node to redraw the
    // order, and WebKit sent no click for that press, so nothing opened.
    it("a tile the board moves during the press opens on release, though no click comes", () => {
      const { b, view, card, list, onOpenCard } = setUp(vi.fn(), "a");
      const tile = card.closest("[data-board-card-tile]");
      const watch = new MutationObserver(() => {});
      watch.observe(list, { childList: true });
      fireEvent.pointerDown(card, { ...mouse, ...at });
      view.rerender(
        <KanbanBoardView
          board={cToTop(b)}
          runId={null}
          onMoveCard={vi.fn()}
          onOpenCard={onOpenCard}
        />,
      );
      // The same node, taken out and put back above its old place.
      const removed = watch.takeRecords().flatMap((r) => [...r.removedNodes]);
      watch.disconnect();
      expect(removed).toContain(tile);
      expect(screen.getByRole("button", { name: /^Open Title a/ })).toBe(card);
      const tiles = [...list.querySelectorAll("[data-board-card-id]")];
      expect(tiles.map((t) => t.getAttribute("data-board-card-id"))).toEqual([
        "c",
        "a",
        "b",
      ]);
      fireEvent.pointerUp(list, { ...mouse, ...at });
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("a", card);
      // A late click opens nothing more and reaches nothing else.
      const reached = vi.fn();
      document.addEventListener("click", reached);
      try {
        fireEvent.click(list, pointerClick);
        expect(onOpenCard).toHaveBeenCalledTimes(1);
        expect(reached).not.toHaveBeenCalled();
      } finally {
        document.removeEventListener("click", reached);
      }
    });

    it("the click a release opens with reaches nothing drawn where the tile was", () => {
      const opened = drawOpenCard();
      const onOpenCard = vi.fn();
      const reached = vi.fn();
      try {
        const { card } = setUp(onOpenCard);
        fireEvent.pointerDown(card, { ...mouse, ...at });
        fireEvent.pointerUp(card, { ...mouse, ...at });
        expect(onOpenCard).toHaveBeenCalledTimes(1);
        document.addEventListener("click", reached);
        // The card view now sits under the pointer and takes the click.
        expect(fireEvent.click(opened.backButton, pointerClick)).toBe(false);
        expect(opened.back).not.toHaveBeenCalled();
        expect(reached).not.toHaveBeenCalled();
        expect(onOpenCard).toHaveBeenCalledTimes(1);
        // One click only: the next is the person's own.
        fireEvent.click(opened.backButton, pointerClick);
        expect(opened.back).toHaveBeenCalledTimes(1);
      } finally {
        document.removeEventListener("click", reached);
        opened.remove();
      }
    });

    it("a finger's tap opens on release, and its late click reaches neither Back nor the reply box", () => {
      vi.useFakeTimers();
      const opened = drawOpenCard();
      try {
        const { card, onOpenCard } = setUp();
        const touch = { pointerId: 2, pointerType: "touch", button: 0 };
        fireEvent.pointerDown(card, { ...touch, ...at });
        fireEvent.pointerUp(card, { ...touch, ...at });
        expect(onOpenCard).toHaveBeenCalledTimes(1);
        expect(onOpenCard).toHaveBeenCalledWith("c", card);
        // WebKit sends a tap's mouse events and click a while after the lift.
        act(() => vi.advanceTimersByTime(300));
        expect(fireEvent.mouseDown(opened.box, pointerClick)).toBe(false);
        fireEvent.mouseUp(opened.box, pointerClick);
        fireEvent.click(opened.box, pointerClick);
        expect(opened.reply).not.toHaveBeenCalled();
        expect(onOpenCard).toHaveBeenCalledTimes(1);
        // The same on Back, for a tap whose click lands there.
        fireEvent.pointerDown(card, { ...touch, ...at });
        fireEvent.pointerUp(card, { ...touch, ...at });
        act(() => vi.advanceTimersByTime(300));
        fireEvent.click(opened.backButton, pointerClick);
        expect(opened.back).not.toHaveBeenCalled();
        expect(onOpenCard).toHaveBeenCalledTimes(2);
      } finally {
        opened.remove();
        vi.useRealTimers();
      }
    });

    it("a finger that scrolls, is cancelled, or long-presses into a drag opens nothing", () => {
      vi.useFakeTimers();
      try {
        const { card, list, onOpenCard } = setUp();
        const touch = { pointerId: 2, pointerType: "touch", button: 0 };
        // Scrolled past the slop, then lifted.
        fireEvent.pointerDown(card, { ...touch, ...at });
        fireEvent.pointerMove(window, { ...touch, clientX: 50, clientY: 120 });
        fireEvent.pointerUp(list, { ...touch, clientX: 50, clientY: 120 });
        // Cancelled by the browser's own scroll, before any move it reports.
        fireEvent.pointerDown(card, { ...touch, ...at });
        fireEvent.pointerCancel(window, { ...touch, ...at });
        fireEvent.click(list, pointerClick);
        // Held into a drag, then let go where it began.
        fireEvent.pointerDown(card, { ...touch, ...at });
        act(() => vi.advanceTimersByTime(600));
        expect(document.querySelector("[data-drag-ghost]")).not.toBeNull();
        fireEvent.pointerUp(window, { ...touch, ...at });
        act(() => vi.advanceTimersByTime(200));
        fireEvent.click(card, pointerClick);
        expect(onOpenCard).not.toHaveBeenCalled();
      } finally {
        vi.useRealTimers();
      }
    });

    it("a new press ends the last release's swallow: its own click opens as usual", () => {
      const { card, onOpenCard } = setUp();
      const other = screen.getByRole("button", { name: /^Open Title a/ });
      fireEvent.pointerDown(card, { ...mouse, ...at });
      fireEvent.pointerUp(card, { ...mouse, ...at });
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      // No click came for that press; the next press is a new one.
      fireEvent.pointerDown(other, { ...mouse, ...at });
      fireEvent.pointerUp(other, { ...mouse, ...at });
      fireEvent.click(other, pointerClick);
      expect(onOpenCard).toHaveBeenCalledTimes(2);
      expect(onOpenCard).toHaveBeenLastCalledWith("a", other);
    });

    // Gate run: two cards from other writers came in above the pressed tile
    // during the press, the pointer came up over another tile, and the
    // click went to the column list, so nothing opened.
    it("a card drawn above the tile during the press still opens the pressed card", () => {
      const { b, view, card, list, onOpenCard } = setUp();
      fireEvent.pointerDown(card, { ...mouse, ...at });
      const moved: KanbanBoard = {
        ...b,
        free_cards: [
          { ...freeCard("n", "intake", 4), position: 0 },
          ...b.free_cards.map((c, i) => ({ ...c, position: i + 1 })),
        ],
      };
      view.rerender(
        <KanbanBoardView
          board={moved}
          runId={null}
          onMoveCard={vi.fn()}
          onOpenCard={onOpenCard}
        />,
      );
      const tiles = [...list.querySelectorAll("[data-board-card-id]")];
      expect(tiles.map((t) => t.getAttribute("data-board-card-id"))).toEqual([
        "n",
        "a",
        "b",
        "c",
      ]);
      fireEvent.pointerUp(list, { ...mouse, ...at });
      // Opened by the release; its click, on the column, opens nothing more.
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      fireEvent.click(list, pointerClick);
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("c", card);
    });

    it("a click that lands on another tile opens the pressed card, once", () => {
      const { card, onOpenCard } = setUp();
      const other = screen.getByRole("button", { name: /^Open Title a/ });
      fireEvent.pointerDown(card, { ...mouse, ...at });
      fireEvent.pointerUp(other, { ...mouse, ...at });
      fireEvent.click(other, pointerClick);
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("c", card);
    });

    it("a plain press and release opens the card exactly once", () => {
      const { card, onOpenCard } = setUp();
      fireEvent.pointerDown(card, { ...mouse, ...at });
      fireEvent.pointerUp(card, { ...mouse, ...at });
      fireEvent.click(card, pointerClick);
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("c", card);
    });

    it("a drag that moves the card opens nothing, wherever its click lands", () => {
      const { card, list, onOpenCard } = setUp();
      fireEvent.pointerDown(card, { ...mouse, ...at });
      fireEvent.pointerMove(window, { ...mouse, clientX: 60, clientY: 45 });
      fireEvent.pointerUp(list, { ...mouse, clientX: 60, clientY: 45 });
      fireEvent.click(list, pointerClick);
      fireEvent.click(card, pointerClick);
      expect(onOpenCard).not.toHaveBeenCalled();
    });

    it("Enter or Space on a focused tile, or a screen reader's click, opens it", () => {
      const { card, onOpenCard } = setUp();
      card.focus();
      // A key's click on a button, and VoiceOver's, come with no press.
      fireEvent.click(card, { detail: 0 });
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      // A key's click right after a press, whose click never came, still
      // opens: only a pointer's click is the press's own.
      fireEvent.pointerDown(card, { ...mouse, ...at });
      fireEvent.pointerUp(card, { ...mouse, ...at });
      expect(onOpenCard).toHaveBeenCalledTimes(2);
      fireEvent.click(card, { detail: 0 });
      expect(onOpenCard).toHaveBeenCalledTimes(3);
      expect(onOpenCard).toHaveBeenLastCalledWith("c", card);
    });

    it("a cancelled press, or a finger that scrolls, opens nothing", () => {
      const { card, list, onOpenCard } = setUp();
      fireEvent.pointerDown(card, { ...mouse, ...at });
      fireEvent.pointerCancel(window, { ...mouse, ...at });
      fireEvent.click(list, pointerClick);
      const touch = { pointerId: 2, pointerType: "touch", button: 0 };
      fireEvent.pointerDown(card, { ...touch, ...at });
      fireEvent.pointerMove(window, { ...touch, clientX: 50, clientY: 100 });
      fireEvent.pointerUp(list, { ...touch, clientX: 50, clientY: 100 });
      fireEvent.click(list, pointerClick);
      expect(onOpenCard).not.toHaveBeenCalled();
    });

    // The release opens the card from a pointerup listener on the window,
    // past the capture phase, so any window pointerup listener in the
    // capture phase sees the board as the press left it, whenever it was
    // added. The in-place spec reads the board at the press that way.
    it("a window pointerup listener in the capture phase sees the press before the card opens", () => {
      const opened = vi.fn();
      const seen: { early?: number; late?: number } = {};
      const early = () => {
        seen.early = opened.mock.calls.length;
      };
      const late = () => {
        seen.late = opened.mock.calls.length;
      };
      window.addEventListener("pointerup", early, true);
      try {
        const { card } = setUp(opened);
        window.addEventListener("pointerup", late, true);
        fireEvent.pointerDown(card, { ...mouse, ...at });
        fireEvent.pointerUp(card, { ...mouse, ...at });
        fireEvent.click(card, pointerClick);
        expect(opened).toHaveBeenCalledTimes(1);
        expect(seen).toEqual({ early: 0, late: 0 });
      } finally {
        window.removeEventListener("pointerup", early, true);
        window.removeEventListener("pointerup", late, true);
      }
    });

    it("a finger's tap opens the card it began on", () => {
      const { card, list, onOpenCard } = setUp();
      const touch = { pointerId: 2, pointerType: "touch", button: 0 };
      fireEvent.pointerDown(card, { ...touch, ...at });
      fireEvent.pointerUp(list, { ...touch, ...at });
      fireEvent.click(list, pointerClick);
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("c", card);
    });

    it("a secondary press opens nothing; a press with Ctrl or Cmd opens only when its click comes", () => {
      const { card, onOpenCard } = setUp();
      fireEvent.pointerDown(card, { ...mouse, ...at, button: 2 });
      fireEvent.pointerUp(card, { ...mouse, ...at, button: 2 });
      fireEvent.contextMenu(card);
      expect(onOpenCard).not.toHaveBeenCalled();
      // Ctrl on a Mac makes a context menu and no click.
      fireEvent.pointerDown(card, { ...mouse, ...at, ctrlKey: true });
      fireEvent.contextMenu(card, { ctrlKey: true });
      fireEvent.pointerUp(card, { ...mouse, ...at, ctrlKey: true });
      expect(onOpenCard).not.toHaveBeenCalled();
      fireEvent.pointerDown(card, { ...mouse, ...at, metaKey: true });
      fireEvent.pointerUp(card, { ...mouse, ...at, metaKey: true });
      fireEvent.click(card, { ...pointerClick, metaKey: true });
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("c", card);
    });
  });

  it("a finger drags only after a long press; a quick swipe scrolls", () => {
    vi.useFakeTimers();
    try {
      const b = twoColumns();
      const onMoveCard = vi.fn();
      render(
        <KanbanBoardView board={b} runId={null} onMoveCard={onMoveCard} />,
      );
      layOut();
      const card = screen.getByRole("button", { name: /^Open Title c/ });
      const at = { pointerId: 2, pointerType: "touch", button: 0 };
      // A swipe: moved before the press is long, so no drag.
      fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
      fireEvent.pointerMove(window, { ...at, clientX: 50, clientY: 100 });
      act(() => vi.advanceTimersByTime(1000));
      fireEvent.pointerUp(window, { ...at, clientX: 50, clientY: 100 });
      expect(document.querySelector("[data-drag-ghost]")).toBeNull();
      // A long press, then the move.
      fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
      act(() => vi.advanceTimersByTime(600));
      expect(document.querySelector("[data-drag-ghost]")).not.toBeNull();
      fireEvent.pointerMove(window, { ...at, clientX: 300, clientY: 30 });
      fireEvent.pointerUp(window, { ...at, clientX: 300, clientY: 30 });
      expect(onMoveCard).toHaveBeenCalledTimes(1);
      expect(onMoveCard).toHaveBeenCalledWith(b.free_cards[2], {
        column: "triage",
        before: null,
      });
    } finally {
      vi.useRealTimers();
    }
  });

  // Seen on the simulator: a long press let go where it began opened the
  // card, since WebKit's click came after the drag had stopped taking it.
  it("a long press let go in place opens nothing, even when its click comes late; a later tap opens", () => {
    vi.useFakeTimers();
    try {
      const b = twoColumns();
      const onMoveCard = vi.fn();
      const onOpenCard = vi.fn();
      render(
        <KanbanBoardView
          board={b}
          runId={null}
          onMoveCard={onMoveCard}
          onOpenCard={onOpenCard}
        />,
      );
      layOut();
      const card = screen.getByRole("button", { name: /^Open Title c/ });
      const at = { pointerId: 3, pointerType: "touch", button: 0 };
      fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
      act(() => vi.advanceTimersByTime(600));
      expect(document.querySelector("[data-drag-ghost]")).not.toBeNull();
      fireEvent.pointerUp(window, { ...at, clientX: 50, clientY: 150 });
      act(() => vi.advanceTimersByTime(150));
      fireEvent.click(card);
      expect(onOpenCard).not.toHaveBeenCalled();
      expect(onMoveCard).not.toHaveBeenCalled();
      // A plain tap after it opens the card.
      act(() => vi.advanceTimersByTime(50));
      fireEvent.pointerDown(card, { ...at, clientX: 50, clientY: 150 });
      fireEvent.pointerUp(window, { ...at, clientX: 50, clientY: 150 });
      fireEvent.click(card, { detail: 1 });
      expect(onOpenCard).toHaveBeenCalledTimes(1);
      expect(onOpenCard).toHaveBeenCalledWith("c", card);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a card offers no move where moving is off", () => {
    const b = twoColumns();
    render(<KanbanBoardView board={b} runId={null} />);
    expect(screen.queryByText(/Alt and the arrow keys/)).toBeNull();
  });
});

describe("a card's history on the board", () => {
  const MOVE = {
    id: "h-move",
    kind: "board_change" as const,
    change: { action: "moved", from: "intake", to: "triage" },
    author: "orch",
    body: "Moved from intake to triage.",
  };
  const EDIT = {
    id: "h-edit",
    kind: "board_change" as const,
    change: { action: "edited" },
    author: "orch",
    body: "Renamed from Old to Title k1 and edited the text.",
  };
  function tile(card: KanbanFreeCard): HTMLElement {
    const b = board([]);
    b.free_cards = [card];
    render(<KanbanBoardView board={b} runId={null} seen={new Set()} />);
    return document.querySelector("[data-board-card-tile]") as HTMLElement;
  }
  const quiet = (): KanbanFreeCard => ({
    ...freeCard("k1", "triage"),
    questions: [],
  });

  it.each([
    ["a move", MOVE],
    ["an edit", EDIT],
  ])("marks nothing new for %s someone else made", (_, line) => {
    const shown = tile({ ...quiet(), history: [line] });
    expect(document.querySelector("[data-attention]")).toBeNull();
    const open = within(shown).getByRole("button", { name: /^Open Title k1/ });
    expect(open.getAttribute("aria-label")).not.toContain(", new");
    expect(within(shown).queryByLabelText(/comments?$/)).toBeNull();
  });

  it("marks a comment someone else wrote new, as the control", () => {
    tile({
      ...quiet(),
      comments: [{ id: "c1", author: "orch", body: "Built it." }],
      history: [MOVE],
    });
    expect(document.querySelector("[data-attention]")).not.toBeNull();
  });

  const recipients = (
    author: string,
    added: string[],
    removed: string[] = [],
  ) => ({
    id: "h-to",
    kind: "board_change" as const,
    change: { action: "recipients", added, removed },
    author,
    body: "",
  });

  it("marks the card new when someone else adds the developer to it, with no comment count", () => {
    const shown = tile({
      ...quiet(),
      history: [recipients("orch", ["developer"])],
    });
    expect(document.querySelector("[data-attention]")).not.toBeNull();
    const open = within(shown).getByRole("button", { name: /^Open Title k1/ });
    expect(open.getAttribute("aria-label")).toContain(", new");
    expect(within(shown).queryByLabelText(/comments?$/)).toBeNull();
  });

  it.each([
    ["someone else is added", recipients("orch", ["valv"])],
    ["the developer adds himself", recipients("developer", ["developer"])],
    ["the developer is taken off", recipients("orch", [], ["developer"])],
  ])("marks nothing new when %s", (_, line) => {
    tile({ ...quiet(), history: [line] });
    expect(document.querySelector("[data-attention]")).toBeNull();
  });

  it("marks nothing once the add is seen", () => {
    const b = board([]);
    b.free_cards = [
      { ...quiet(), history: [recipients("orch", ["developer"])] },
    ];
    render(<KanbanBoardView board={b} runId={null} seen={new Set(["h-to"])} />);
    expect(document.querySelector("[data-attention]")).toBeNull();
  });
});

describe("layoutBoard", () => {
  it("groups by declared column and separates undeclared ones", () => {
    const b = board(["shipped", "limbo", "limbo"]);
    b.free_cards = [freeCard("k1", "intake"), freeCard("k2", "limbo")];
    const layout = layoutBoard(b, "r1");
    expect(
      layout.columns.map((c) => [c.name, c.cards.length, c.boardCards.length]),
    ).toEqual([
      ["intake", 0, 1],
      ["triage", 0, 0],
      ["shipped", 1, 0],
    ]);
    expect(
      layout.undeclared.map((u) => [
        u.column,
        u.cards.length,
        u.boardCards.length,
      ]),
    ).toEqual([["limbo", 2, 1]]);
  });
});
