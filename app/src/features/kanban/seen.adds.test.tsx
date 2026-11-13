// @vitest-environment jsdom

/**
 * Adds of the developer to a card that were made before this device first
 * learned about add lines are not news: no card marks for them, on a device
 * that counted its comments long ago as on a new one. Only an add made after
 * that first read marks its card.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { KanbanBoardView } from "./KanbanBoardView";
import { countCommentsOnce, openOn, seenQuestions } from "./seen";

const COMMENTS_COUNTED = "hylla:board-seen-comments-counted";

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  endPairing();
  vi.unstubAllGlobals();
});

const addLine = (key: string): KanbanEntry => ({
  id: `hylla.work@main/comment/add-${key}`,
  kind: "board_change",
  change: { action: "recipients", added: ["developer"], removed: [] },
  author: "orchestrator",
  body: "",
});

const card = (key: string, history?: KanbanEntry[]): KanbanFreeCard => ({
  id: `hylla.work@main/card/${key}`,
  title: `Card ${key}`,
  column: "backlog",
  branch: null,
  body: "",
  version: `${key}-v`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...(history === undefined ? {} : { history }),
});

const KEYS = Array.from({ length: 40 }, (_, i) => `k${i}`);

/** 40 cards, each with one add of the developer made before this read. */
const withOldAdds = (): KanbanBoard => ({
  columns: [{ name: "backlog", position: 0 }],
  runs: [],
  cards: [],
  free_cards: KEYS.map((k) => card(k, [addLine(k)])),
});

/** The same cards as a copy saved before light cards carried any history. */
const withoutHistory = (): KanbanBoard => ({
  ...withOldAdds(),
  free_cards: KEYS.map((k) => card(k)),
});

/** Marks shown on the board, read the way the board page reads them. */
function marked(board: KanbanBoard): number {
  render(<KanbanBoardView board={board} runId={null} seen={seenQuestions()} />);
  const n = document.querySelectorAll("[data-attention]").length;
  cleanup();
  return n;
}

function unseenIds(board: KanbanBoard): string[] {
  const seen = seenQuestions();
  return board.free_cards.flatMap(openOn).filter((id) => !seen.has(id));
}

/** One more add, on card k7, made after the first read. */
function freshAddOnOne(board: KanbanBoard): KanbanBoard {
  return {
    ...board,
    free_cards: board.free_cards.map((c) =>
      c.id.endsWith("/k7")
        ? { ...c, history: [...(c.history ?? []), addLine("k7-fresh")] }
        : c,
    ),
  };
}

describe("adds of the developer made before this device learned of them", () => {
  it("mark nothing on a device that counted its comments before", () => {
    localStorage.setItem(COMMENTS_COUNTED, "1");
    const board = withOldAdds();

    countCommentsOnce(board);

    expect(unseenIds(board)).toEqual([]);
    expect(marked(board)).toBe(0);
  });

  it("then a fresh add marks only its card, once", () => {
    localStorage.setItem(COMMENTS_COUNTED, "1");
    countCommentsOnce(withOldAdds());

    const next = freshAddOnOne(withOldAdds());
    countCommentsOnce(next);

    expect(unseenIds(next)).toEqual(["hylla.work@main/comment/add-k7-fresh"]);
    expect(marked(next)).toBe(1);
  });

  it("mark nothing when a saved copy without history shows before the desktop's read", () => {
    localStorage.setItem(COMMENTS_COUNTED, "1");
    countCommentsOnce(withoutHistory(), false);
    expect(marked(withoutHistory())).toBe(0);

    const read = withOldAdds();
    countCommentsOnce(read, true);

    expect(unseenIds(read)).toEqual([]);
    expect(marked(read)).toBe(0);
    // Counted on that read: an add after it is news.
    const next = freshAddOnOne(read);
    countCommentsOnce(next, true);
    expect(marked(next)).toBe(1);
  });

  it("mark nothing on a device reading its first board", () => {
    const board = withOldAdds();

    countCommentsOnce(board);

    expect(unseenIds(board)).toEqual([]);
    expect(marked(board)).toBe(0);
  });

  it("mark nothing after a pairing ends and a new one reads its board", () => {
    localStorage.setItem(COMMENTS_COUNTED, "1");
    countCommentsOnce(withOldAdds());
    endPairing();

    const next = freshAddOnOne(withOldAdds());
    countCommentsOnce(next);

    expect(unseenIds(next)).toEqual([]);
    expect(marked(next)).toBe(0);
  });
});
