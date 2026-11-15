import { describe, expect, it } from "vitest";
import {
  drawnFrom,
  earlierFrom,
  stageFrom,
  THREAD_FIRST,
  THREAD_PIECE,
} from "./threadStaging";

const thread = (n: number) =>
  Array.from({ length: n }, (_, i) => ({ id: `c-${i}` }));

describe("which comments a thread draws first", () => {
  it.each([0, 1, THREAD_FIRST])("draws a thread of %i whole", (n) => {
    const comments = thread(n);
    expect(stageFrom(comments, null)).toBeNull();
    expect(drawnFrom(comments, stageFrom(comments, null))).toEqual(comments);
  });

  it.each([
    THREAD_FIRST + 1,
    200,
  ])("draws only the last THREAD_FIRST of %i, in order", (n) => {
    const comments = thread(n);
    const from = stageFrom(comments, null);
    expect(from).toBe(`c-${n - THREAD_FIRST}`);
    expect(drawnFrom(comments, from)).toEqual(comments.slice(-THREAD_FIRST));
  });

  it("draws a long thread whole when one of its comments is linked", () => {
    const comments = thread(200);
    expect(stageFrom(comments, "c-5")).toBeNull();
    expect(stageFrom(comments, "c-199")).toBeNull();
  });

  it("stages a long thread when the link names something else", () => {
    expect(stageFrom(thread(200), "q-1")).toBe("c-170");
  });

  it("keeps a comment that came after the first draw", () => {
    const comments = thread(201);
    expect(drawnFrom(comments, "c-170")).toEqual(comments.slice(170));
  });

  it("draws the whole thread when its first drawn comment is gone", () => {
    const comments = thread(200);
    expect(drawnFrom(comments, "gone")).toEqual(comments);
  });
});

describe("the earlier comments come in pieces", () => {
  it("adds the next piece just above the drawn rows", () => {
    expect(earlierFrom(thread(200), "c-170")).toBe(`c-${170 - THREAD_PIECE}`);
  });

  it("adds the last piece up to the first comment, then is done", () => {
    expect(earlierFrom(thread(200), `c-${THREAD_PIECE}`)).toBeNull();
    expect(earlierFrom(thread(200), "c-20")).toBeNull();
  });

  it("is done when the first drawn comment is gone", () => {
    expect(earlierFrom(thread(200), "gone")).toBeNull();
  });

  it("walks a long thread to its start, newest first, no piece over the size", () => {
    const comments = thread(200);
    let from = stageFrom(comments, null);
    let drawn = drawnFrom(comments, from).length;
    const pieces: number[] = [];
    while (from !== null) {
      from = earlierFrom(comments, from);
      const now = drawnFrom(comments, from).length;
      pieces.push(now - drawn);
      drawn = now;
    }
    expect(drawn).toBe(200);
    expect(pieces).toEqual([30, 30, 30, 30, 30, 20]);
    expect(Math.max(...pieces)).toBeLessThanOrEqual(THREAD_PIECE);
  });
});
