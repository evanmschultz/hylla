// @vitest-environment jsdom
/**
 * A board change redraws only the cards it changed (card
 * phone-board-redraws-everything-slow-2026-11-12). Every card drawn again on
 * each read made the phone slow on a large board. The bound is a count of
 * cards drawn, never a time.
 */

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { KanbanBoardView } from "./KanbanBoardView";

// Counts each board card drawn: a tile counts its files once per draw. The
// real count still runs.
const drawn = vi.hoisted(() => ({ headers: [] as string[] }));
vi.mock("./board", async (original) => {
  const real = await original<typeof import("./board")>();
  return {
    ...real,
    attachmentCount: (card: Parameters<typeof real.attachmentCount>[0]) => {
      drawn.headers.push(card.id);
      return real.attachmentCount(card);
    },
  };
});

afterEach(cleanup);

const COLUMNS = ["backlog", "ready", "running"];
const CARDS = 30;

function card(i: number): KanbanFreeCard {
  const id = `k${i}`;
  return {
    id,
    title: `Title ${id}`,
    column: COLUMNS[i % COLUMNS.length],
    branch: null,
    body: "",
    version: `${id}-v1`,
    author: "orch",
    created_seq: i + 1,
    topped_seq: i + 1,
    updated_seq: i + 1,
    comments: [],
    questions: [],
    outcomes: [],
  };
}

/** A read of the board: new columns, as each read brings, around `cards`. */
function read(cards: KanbanFreeCard[]): KanbanBoard {
  return {
    columns: COLUMNS.map((name, position) => ({
      name,
      position,
      order: cards.filter((c) => c.column === name).map((c) => c.id),
    })),
    runs: [],
    cards: [],
    free_cards: cards,
  };
}

/** The board as the page draws it, with its handlers made anew each draw. */
function page(board: KanbanBoard) {
  return (
    <KanbanBoardView
      board={board}
      runId={null}
      onOpenCard={() => {}}
      onMoveCard={async () => "moved" as const}
    />
  );
}

describe("KanbanBoardView draws again only what changed", () => {
  it("a read that changed one card draws only that card", () => {
    const cards = Array.from({ length: CARDS }, (_, i) => card(i));
    const view = render(page(read(cards)));
    expect(new Set(drawn.headers).size).toBe(CARDS);

    drawn.headers = [];
    const next = [...cards];
    next[4] = { ...cards[4], title: "Changed", updated_seq: 999 };
    act(() => view.rerender(page(read(next))));
    expect(drawn.headers).toEqual(["k4"]);
  });

  it("a read that changed one card draws no card under a parent it left alone", () => {
    // Cards 0-9 are parents, each with three sub-cards; card 40 stands alone.
    const cards = Array.from({ length: 41 }, (_, i) =>
      i >= 10 && i < 40 ? { ...card(i), parent: `k${i % 10}` } : card(i),
    );
    const view = render(page(read(cards)));

    drawn.headers = [];
    const next = [...cards];
    next[40] = { ...cards[40], title: "Changed", updated_seq: 999 };
    act(() => view.rerender(page(read(next))));
    expect(drawn.headers).toEqual(["k40"]);
  });

  it("a read that changed nothing draws no card", () => {
    const cards = Array.from({ length: CARDS }, (_, i) => card(i));
    const view = render(page(read(cards)));

    drawn.headers = [];
    act(() => view.rerender(page(read([...cards]))));
    expect(drawn.headers).toEqual([]);
  });

  it("reads the theme's colours once per colour, not once per card", () => {
    const cards = Array.from({ length: CARDS }, (_, i) => card(i));
    const computed = vi.spyOn(window, "getComputedStyle");
    const watch = vi.spyOn(MutationObserver.prototype, "observe");
    try {
      render(page(read(cards)));
      // The colours are read where a card's details say them: every card's
      // details open at once. Found by attribute: a role query reads styles.
      for (const toggle of document.querySelectorAll<HTMLElement>(
        "[data-card-data-toggle]",
      ))
        fireEvent.click(toggle);
      expect(document.querySelectorAll("[data-card-data]")).toHaveLength(CARDS);
      // Three columns, so at most three colours to look up, and one watch on
      // the theme for every card.
      expect(computed.mock.calls.length).toBeLessThanOrEqual(COLUMNS.length);
      const onTheme = watch.mock.calls.filter(
        ([target]) => target === document.documentElement,
      );
      expect(onTheme.length).toBe(1);
    } finally {
      computed.mockRestore();
      watch.mockRestore();
    }
  });

  it("an Alt+arrow press draws no card again, only the line where it will land", () => {
    vi.useFakeTimers();
    try {
      const cards = Array.from({ length: CARDS }, (_, i) => card(i));
      render(page(read(cards)));
      const tile = document.querySelector(
        '[data-board-card-id="k3"]',
      ) as HTMLElement;
      drawn.headers = [];
      for (let i = 0; i < 3; i++) {
        fireEvent.keyDown(tile, { key: "ArrowUp", altKey: true });
        act(() => vi.advanceTimersByTime(100));
      }
      // The presses did plan a move, and drew it as a line.
      expect(document.querySelector("[data-drop-line]")).not.toBeNull();
      expect(drawn.headers).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a card moved within its column draws no other card", () => {
    const cards = Array.from({ length: CARDS }, (_, i) => card(i));
    const view = render(page(read(cards)));

    drawn.headers = [];
    // Each column's order changes; no card's own fields do.
    act(() => view.rerender(page(read([...cards].reverse()))));
    expect(drawn.headers).toEqual([]);
  });
});
