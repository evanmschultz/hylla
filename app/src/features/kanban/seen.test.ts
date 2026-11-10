// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { KanbanBoard, KanbanFreeCard, KanbanQuestion } from "@/lib/hylla";
import { boardNewsCount, clearBoardNews } from "./boardNews";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  cardWatermark,
  countCommentsOnce,
  forgetClosed,
  markSeen,
  openOn,
  seenQuestions,
  unseenIdsOn,
  unseenOn,
} from "./seen";

function question(id = "question"): KanbanQuestion {
  return {
    id,
    author: "orch",
    title: "Which?",
    body: "Choose",
    caused_by: null,
    answers: [],
  };
}

function card(seq: number): KanbanFreeCard {
  return {
    id: "watermark-card",
    title: "Card",
    column: "todo",
    branch: null,
    body: "Detail",
    version: "same-uuid",
    author: "orch",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: seq,
    touched_seq: seq,
    questions: [],
    outcomes: [],
    comments: [{ id: `comment-${seq}`, author: "orch", body: "Words" }],
    header: {
      id: "watermark-card",
      title: "Card",
      column: "todo",
      parent: null,
      run_id: null,
      step_key: null,
      author: "orch",
      version: "same-uuid",
      pinned: false,
      manual_order_key: null,
      manual_order_seq: null,
      activity_seq: seq,
      created_seq: 1,
      topped_seq: 1,
      updated_seq: seq,
      touched_seq: seq,
      kind: null,
      colour: null,
      archived: false,
      comment_count: 1,
      last_other_comment_seq: seq,
      open_question_count: 0,
      last_open_question_seq: null,
      attachment_count: 0,
      unreceived_count: 0,
      last_change: seq,
    },
  };
}

function boardOf(...cards: KanbanFreeCard[]): KanbanBoard {
  return { columns: [], runs: [], cards: [], free_cards: cards };
}

function asking(seq: number): KanbanFreeCard {
  const detail = card(seq);
  return {
    ...detail,
    questions: [question(`question-${seq}`)],
    header: {
      ...detail.header!,
      open_question_count: 1,
      last_open_question_seq: seq,
    },
  };
}

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => vi.unstubAllGlobals());

describe("header seen watermarks", () => {
  it("marks shown detail, stays clear on reopen, and lights for a new comment", () => {
    const detail = card(10);
    expect(unseenOn(detail, new Set())).toBe(true);
    markSeen(openOn(detail));
    expect(seenQuestions().has(cardWatermark(detail))).toBe(true);
    expect(seenQuestions().has("comment-10")).toBe(true);
    expect(unseenOn(detail, seenQuestions())).toBe(false);
    markSeen(openOn(detail));
    expect(unseenOn(detail, seenQuestions())).toBe(false);
    expect(unseenOn(card(11), seenQuestions())).toBe(true);
    expect(openOn({ ...detail, header_only: true })).toEqual([]);
  });

  it("lights for a new unanswered question and clears when its detail opens", () => {
    markSeen(openOn(card(10)));
    const next = asking(11);
    expect(unseenOn(next, seenQuestions())).toBe(true);
    markSeen(openOn(next));
    expect(unseenOn(next, seenQuestions())).toBe(false);
    const answered = {
      ...next,
      header: { ...next.header!, open_question_count: 0 },
    };
    expect(unseenOn(answered, seenQuestions())).toBe(false);
  });

  it("absorbs initial header comments but leaves open questions lit", () => {
    const comments = { ...card(10), header_only: true };
    const open = { ...asking(11), id: "other-card", header_only: true };
    countCommentsOnce(boardOf(comments, open));
    expect(unseenOn(comments, seenQuestions())).toBe(false);
    expect(unseenIdsOn(open, seenQuestions())).toEqual([
      "card-open-question:other-card:11",
    ]);
    expect(
      [...seenQuestions()].some((id) => id.startsWith("card-shown:")),
    ).toBe(false);
    countCommentsOnce(boardOf(card(12)));
    expect(unseenOn(card(12), seenQuestions())).toBe(true);
  });

  it("does not mark a newer header seen through stale detail or general activity", () => {
    const old = card(10);
    const newer = card(11);
    const stale = { ...old, header: newer.header };
    markSeen(openOn(stale));
    expect(unseenOn(newer, seenQuestions())).toBe(true);
    expect(openOn({ ...newer, thread_held: false })).toEqual([]);
    const wrongVersion = { ...newer, version: "old-version" };
    expect(
      openOn(wrongVersion).some((id) => id.startsWith("card-shown:")),
    ).toBe(false);
    markSeen(openOn(newer));
    markSeen(openOn(old));
    expect(unseenOn(newer, seenQuestions())).toBe(false);
  });

  it("prunes shown and baseline watermarks when their cards leave the full board", () => {
    const current = card(10);
    countCommentsOnce(boardOf(current));
    markSeen(openOn(current));
    forgetClosed([{ ...current, header_only: true }]);
    expect(
      [...seenQuestions()].filter((id) => id.startsWith("card-")),
    ).toHaveLength(2);
    forgetClosed([]);
    expect(seenQuestions().size).toBe(0);
  });

  it("ignores developer comments, edits, moves and outcomes for bubbles and the Board dot", () => {
    const detail = asking(10);
    const board = boardOf(detail);
    const unseen = new Set<string>();
    const cleared = new Set(unseenIdsOn(detail, unseen));
    clearBoardNews(board, unseen);
    const unrelated = {
      ...detail,
      updated_seq: 20,
      touched_seq: 20,
      comments: [
        ...detail.comments,
        { id: "mine", author: "developer", body: "Mine" },
      ],
      outcomes: [{ id: "outcome", author: "orch", body: "Done" }],
      header: {
        ...detail.header!,
        updated_seq: 20,
        touched_seq: 20,
        comment_count: 2,
        column: "done",
      },
    };
    expect(unseenIdsOn(unrelated, unseen)).toEqual(unseenIdsOn(detail, unseen));
    expect(boardNewsCount(boardOf(unrelated), unseen, cleared)).toBe(0);
    markSeen(openOn(detail));
    expect(unseenOn(unrelated, seenQuestions())).toBe(false);
    expect(boardNewsCount(boardOf(card(21)), unseen, cleared)).toBe(1);
    expect(boardNewsCount(boardOf(asking(22)), unseen, cleared)).toBe(1);
  });

  it("does not light a developer-only header despite its comment count", () => {
    const detail = card(10);
    const own = {
      ...detail,
      header_only: true,
      comments: [],
      header: { ...detail.header!, last_other_comment_seq: null },
    };
    expect(unseenOn(own, new Set())).toBe(false);
    expect(boardNewsCount(boardOf(own), new Set(), new Set())).toBe(0);
  });

  it("keeps ordinary item-id semantics on legacy detail without a header", () => {
    const detail = asking(10);
    const legacy = { ...detail, header: undefined };
    expect(unseenOn(legacy, new Set())).toBe(true);
    markSeen(openOn(legacy));
    expect(unseenOn(legacy, seenQuestions())).toBe(false);
    const own = {
      ...legacy,
      questions: [],
      comments: [{ id: "mine", author: "developer", body: "Mine" }],
    };
    expect(unseenOn(own, new Set())).toBe(false);
  });
});
