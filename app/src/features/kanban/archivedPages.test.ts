import type { KanbanArchivedPage, KanbanFreeCard } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import {
  type ArchivedRead,
  NOTHING_READ,
  without,
  withPage,
} from "./archivedPages";

function card(n: number): KanbanFreeCard {
  return {
    id: `c${n}`,
    title: `Card ${n}`,
    column: "done",
    branch: null,
    body: "",
    version: `v${n}`,
    author: "orchestrator",
    created_seq: n,
    topped_seq: n,
    updated_seq: n,
    comments: [],
    questions: [],
    outcomes: [],
    archived: true,
    thread_held: false,
  };
}

/** A lane newest first, paged `size` at a time from after the cursor's card. */
function pager(lane: KanbanFreeCard[], size: number) {
  return (cursor: string | null): KanbanArchivedPage => {
    const from =
      cursor === null ? 0 : lane.findIndex((c) => c.id === cursor) + 1;
    const cards = lane.slice(from, from + size);
    return {
      at: 1,
      cards,
      next: from + size < lane.length ? cards[cards.length - 1].id : null,
      total: lane.length,
    };
  };
}

const ids = (r: ArchivedRead) => r.cards.map((c) => c.id);

/** "Show more" until the lane says nothing is left, at most `limit` times. */
function readOn(r: ArchivedRead, page: ReturnType<typeof pager>, limit = 20) {
  let read = r;
  for (let i = 0; i < limit && read.unread.length > 0; i += 1) {
    const from = read.unread[0];
    read = withPage(read, from, page(from.cursor));
  }
  return read;
}

describe("the Archived lane's pages", () => {
  it("two stretches archived elsewhere one after the other are both read, in order", () => {
    const lane = [1, 2, 3, 4, 5].map(card);
    const page = pager(lane, 2);
    let r = withPage(NOTHING_READ, null, page(null));
    r = withPage(r, r.unread[0], page(r.unread[0].cursor));
    expect(ids(r)).toEqual(["c1", "c2", "c3", "c4"]);
    lane.unshift(card(10), card(11), card(12));
    lane.unshift(card(20), card(21), card(22));
    // Each top read again ends above what was read before it.
    r = withPage(r, null, page(null));
    lane.unshift(card(30), card(31), card(32));
    r = withPage(r, null, page(null));
    expect(r.unread).toHaveLength(3);
    r = readOn(r, page);
    expect(ids(r)).toEqual(lane.map((c) => c.id));
    expect(r.total).toBe(lane.length);
    expect(r.unread).toEqual([]);
  });

  it("a page that runs past the cards read into the stretch below reads on from there", () => {
    const lane = [1, 2, 3].map(card);
    const page = pager(lane, 2);
    let r = withPage(NOTHING_READ, null, page(null));
    expect(ids(r)).toEqual(["c1", "c2"]);
    lane.unshift(card(10), card(11));
    r = withPage(r, null, pager(lane, 2)(null));
    // c11, c10 on top; c1 c2 read; c3 below.
    const big = pager(lane, 4);
    r = withPage(r, r.unread[0], big(r.unread[0].cursor));
    r = readOn(r, big);
    expect(ids(r)).toEqual(lane.map((c) => c.id));
  });

  // Else "Show more" would read again cards already shown, and could add none.
  it("after a page that read into the stretch below, Show more reads on past it", () => {
    const lane = [1, 2, 3, 4, 5].map(card);
    let r = withPage(NOTHING_READ, null, pager(lane, 2)(null));
    lane.unshift(card(11), card(10));
    r = withPage(r, null, pager(lane, 2)(null));
    expect(r.unread.map((u) => u.cursor)).toEqual(["c10", "c2"]);
    r = withPage(r, r.unread[0], pager(lane, 3)("c10"));
    expect(ids(r)).toEqual(["c11", "c10", "c1", "c2", "c3"]);
    expect(r.unread).toEqual([{ cursor: "c3", after: "c3" }]);
  });

  it("a card that leaves keeps the stretch below it in its place", () => {
    const lane = [1, 2, 3, 4].map(card);
    const page = pager(lane, 2);
    let r = withPage(NOTHING_READ, null, page(null));
    // Restored: the desktop's cursor still starts below where c2 was.
    r = without(r, "c2");
    expect(r.unread[0].after).toBe("c1");
    expect(r.total).toBe(3);
    r = readOn(r, page);
    expect(ids(r)).toEqual(["c1", "c3", "c4"]);
  });
});
