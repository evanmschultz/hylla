// @vitest-environment jsdom

/**
 * A card archived and restored brings nothing old back as news: what was seen
 * before the archive stays seen, while a fresh entry still marks the card.
 * Each read forgets ids the way the board page does, from the active cards
 * alone, so an archived card is absent from it as a deleted one is.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { GONE_KEPT } from "@/modules/notices/text";
import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { KanbanBoardView } from "./KanbanBoardView";
import {
  countCommentsOnce,
  forgetClosed,
  markSeen,
  openOn,
  seenQuestions,
} from "./seen";

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  endPairing();
  vi.unstubAllGlobals();
});

const COMMENT: KanbanEntry = {
  id: "hylla.work@main/comment/old",
  author: "builder",
  body: "Built it.",
};
const ADD: KanbanEntry = {
  id: "hylla.work@main/comment/add-old",
  kind: "board_change",
  change: { action: "recipients", added: ["developer"], removed: [] },
  author: "orchestrator",
  body: "",
};
const FRESH: KanbanEntry = {
  id: "hylla.work@main/comment/fresh",
  author: "builder",
  body: "Written after the restore.",
};

const card = (
  key: string,
  comments: KanbanEntry[] = [],
  history: KanbanEntry[] = [],
): KanbanFreeCard => ({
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
  comments,
  questions: [],
  outcomes: [],
  history,
});

const boardOf = (free_cards: KanbanFreeCard[]): KanbanBoard => ({
  columns: [{ name: "backlog", position: 0 }],
  runs: [],
  cards: [],
  free_cards,
});

/** One read as the board page takes it. */
function read(board: KanbanBoard): void {
  countCommentsOnce(board);
  forgetClosed(new Set([...board.cards, ...board.free_cards].flatMap(openOn)));
}

function marked(board: KanbanBoard): number {
  render(<KanbanBoardView board={board} runId={null} seen={seenQuestions()} />);
  const n = document.querySelectorAll("[data-attention]").length;
  cleanup();
  return n;
}

const OTHER = card("other");
const KEPT = card("kept", [COMMENT], [ADD]);

/** The card read with nothing on it, then its comment and add seen. */
function seenThenArchived(): void {
  read(boardOf([OTHER, card("kept")]));
  read(boardOf([OTHER, KEPT]));
  markSeen(openOn(KEPT));
  expect(marked(boardOf([OTHER, KEPT]))).toBe(0);
  // Archived: one read without it.
  read(boardOf([OTHER]));
}

describe("a card archived and restored", () => {
  it("marks nothing seen before the archive", () => {
    seenThenArchived();
    const restored = boardOf([OTHER, KEPT]);
    read(restored);
    expect(marked(restored)).toBe(0);
  });

  it("marks a fresh entry on it, and only that one", () => {
    seenThenArchived();
    const restored = boardOf([OTHER, card("kept", [COMMENT, FRESH], [ADD])]);
    read(restored);
    const seen = seenQuestions();
    expect(
      restored.free_cards.flatMap(openOn).filter((id) => !seen.has(id)),
    ).toEqual([FRESH.id]);
    expect(marked(restored)).toBe(1);
  });
});

describe("the limit of what a restore keeps", () => {
  // Stated, not wanted: a card that is gone cannot be told as archived or
  // deleted, so of the ids off the board only the `GONE_KEPT` most recently
  // first seen are kept, whenever they left.
  it("shows a restored card's old entries as new once more ids than the bound left after it", () => {
    seenThenArchived();
    const later = Array.from(
      { length: GONE_KEPT },
      (_, i) => `hylla.work@main/comment/swept-${i}`,
    );
    markSeen(later);
    read(boardOf([OTHER]));

    const restored = boardOf([OTHER, KEPT]);
    read(restored);
    expect(marked(restored)).toBe(1);
  });
});

describe("a card deleted", () => {
  it("does not keep its seen ids once more ids than the bound are gone", () => {
    read(boardOf([OTHER, card("kept")]));
    read(boardOf([OTHER, KEPT]));
    markSeen(openOn(KEPT));
    // Deleted, then more ids seen and gone than the bound keeps.
    const later = Array.from(
      { length: GONE_KEPT },
      (_, i) => `hylla.work@main/comment/later-${i}`,
    );
    markSeen(later);
    read(boardOf([OTHER]));
    const seen = seenQuestions();
    expect(seen.has(COMMENT.id)).toBe(false);
    expect(seen.has(ADD.id)).toBe(false);
    expect(seen.size).toBe(GONE_KEPT);
  });
});
