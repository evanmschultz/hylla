import { describe, expect, it } from "vitest";
import { historyApart, isBoardChange } from "./history";
import type { KanbanEntry, KanbanFreeCard } from "./types";

const COMMENT: KanbanEntry = {
  id: "c1",
  kind: "comment",
  author: "builder",
  body: "Built it.",
  sent_at: "2026-10-11T17:00:00Z",
};
const MOVE: KanbanEntry = {
  id: "h1",
  kind: "board_change",
  change: { action: "moved", from: "todo", to: "doing" },
  author: "orch",
  body: "Moved from todo to doing.",
  sent_at: "2026-10-11T17:10:00Z",
};
const PIN: KanbanEntry = {
  id: "h2",
  kind: "board_change",
  change: { action: "pinned" },
  author: "orch",
  body: "Pinned.",
  sent_at: "2026-10-11T17:20:00Z",
};

function card(
  comments: KanbanEntry[],
  history?: KanbanEntry[],
): KanbanFreeCard {
  return {
    id: "k",
    title: "Card",
    column: "doing",
    branch: null,
    body: "",
    version: "v1",
    author: "orch",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments,
    ...(history === undefined ? {} : { history }),
    questions: [],
    outcomes: [],
  };
}

describe("historyApart", () => {
  it("hands back the same card when its comments hold no board change", () => {
    const c = card([COMMENT], [MOVE]);
    expect(historyApart(c)).toBe(c);
  });

  it("hands back the same card when the sender gave it no comment list", () => {
    const bare = { id: "card-1", archived: false } as unknown as KanbanFreeCard;
    expect(historyApart(bare)).toBe(bare);
  });

  it("moves each board change out of the comments, in the order written", () => {
    const apart = historyApart(card([MOVE, COMMENT, PIN]));
    expect(apart.comments).toEqual([COMMENT]);
    expect(apart.history).toEqual([MOVE, PIN]);
  });

  it("keeps a line once when the history already holds it", () => {
    const apart = historyApart(card([COMMENT, MOVE, PIN], [MOVE]));
    expect(apart.history?.map((e) => e.id)).toEqual(["h1", "h2"]);
  });

  it("lays a moved line among the held history by when it was written", () => {
    const apart = historyApart(card([COMMENT, MOVE], [PIN]));
    expect(apart.history?.map((e) => e.id)).toEqual(["h1", "h2"]);
  });

  it("keeps the adds a light card's history carries, with their empty text", () => {
    const ADD: KanbanEntry = {
      id: "h3",
      kind: "board_change",
      change: { action: "recipients", added: ["developer"], removed: [] },
      author: "orch",
      body: "",
      to: ["developer"],
      sent_at: "2026-10-11T17:30:00Z",
      notify: true,
      receipts: [],
    };
    const listed = { ...card([COMMENT], [ADD]), thread_held: false };
    expect(historyApart(listed).history).toEqual([ADD]);
    const older = { ...card([COMMENT, ADD]), thread_held: false };
    expect(historyApart(older).history).toEqual([ADD]);
    expect(historyApart(card([COMMENT])).history).toBeUndefined();
  });

  it("knows a line from a desktop that sends no kind by the change it records", () => {
    const { kind: _kind, ...bare } = MOVE;
    expect(isBoardChange(bare)).toBe(true);
    const { kind: _k, ...said } = COMMENT;
    expect(isBoardChange(said)).toBe(false);
  });
});
