// @vitest-environment jsdom

import type { KanbanBoard } from "@/lib/hylla";
import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { boardNewsCount } from "./boardNews";
import { openOn } from "./seen";

const input = process.env.HYLLA_SERVED_CREATE_NEWS_PATH;

// The stdio integration owns the producer; ordinary unit runs have no served data.
it.skipIf(input === undefined)(
  "an actual served empty-to create adds no Board news",
  () => {
    const reads = JSON.parse(readFileSync(input as string, "utf8")) as {
      before: KanbanBoard;
      after: KanbanBoard;
      news: KanbanBoard;
    };
    for (const board of [reads.before, reads.after, reads.news]) {
      expect(Array.isArray(board.free_cards)).toBe(true);
      expect(Array.isArray(board.cards)).toBe(true);
    }
    expect(reads.after.free_cards.length).toBe(
      reads.before.free_cards.length + 1,
    );
    const quiet = reads.after.free_cards.find((card) =>
      card.id.endsWith("/quiet-create"),
    );
    expect(quiet).toBeDefined();
    if (quiet === undefined) throw new Error("served quiet card is missing");
    expect(openOn(quiet)).toEqual([]);
    const count = (board: KanbanBoard) =>
      boardNewsCount(board, new Set(), new Set());
    expect(count(reads.after)).toBe(count(reads.before));
    const question = reads.news.free_cards.find((card) =>
      card.id.endsWith("/question-create"),
    );
    expect(question).toBeDefined();
    if (question === undefined)
      throw new Error("served question control is missing");
    expect(openOn(question).length).toBeGreaterThan(0);
    expect(count(reads.news)).toBeGreaterThan(count(reads.after));
  },
);
