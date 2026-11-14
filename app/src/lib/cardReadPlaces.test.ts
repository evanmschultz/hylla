import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CARD_READ_PLACES,
  CardReadPlaces,
  CardReads,
  STILL_WAITING_MS,
  settledWith,
} from "./cardReadPlaces";

const K = "k";
const M = "m";

function reads(places = new CardReadPlaces()) {
  const started: string[] = [];
  let told = 0;
  const r = new CardReads(places, {
    start: (id) => started.push(id),
    publish: () => {
      told += 1;
    },
  });
  return { r, places, started, told: () => told };
}

describe("CardReadPlaces", () => {
  it("gives each card two places, and one back as each call ends", () => {
    const p = new CardReadPlaces();
    expect(CARD_READ_PLACES).toBe(2);
    expect([p.take(K), p.take(K), p.take(K), p.take(M)]).toEqual([
      true,
      true,
      false,
      true,
    ]);
    expect([p.busy(K), p.busy(M)]).toEqual([2, 1]);
    p.free(K);
    expect(p.busy(K)).toBe(1);
    expect(p.take(K)).toBe(true);
    expect(p.take(K)).toBe(false);
  });
});

describe("CardReads", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("asks in order, and owes one read when both places are taken", () => {
    const { r, places, started } = reads();
    expect([r.start(K), r.start(K), r.start(K), r.start(K)]).toEqual([
      1,
      2,
      null,
      null,
    ]);
    expect(places.busy(K)).toBe(2);
    r.settle(K);
    expect(started).toEqual([K]);
    // Started by its caller: the place it frees asks for nothing more.
    expect(r.start(K)).toBe(3);
    r.settle(K);
    expect(started).toEqual([K]);
  });

  it("uses an answer unless one asked later has landed", () => {
    const { r } = reads();
    const two = () => {
      const pair = [r.start(K), r.start(K)];
      r.settle(K);
      r.settle(K);
      return pair.map((n) => n ?? 0);
    };
    const [a, b] = two();
    expect(r.land(K, b).use).toBe(true);
    expect(r.land(K, a).use).toBe(false);
    const [c, d] = two();
    expect(r.land(K, c).use).toBe(true);
    // An answer or failure asked later is used; one asked earlier is not.
    expect(r.land(K, d).use).toBe(true);
    const [e, f] = two();
    expect([e, f]).toEqual([5, 6]);
    expect(r.land(K, f).use).toBe(true);
    expect(r.land(K, e).use).toBe(false);
    r.end();
  });

  it("marks each ask a change was seen after, and none asked after it", () => {
    const { r } = reads();
    const a = r.start(K) ?? 0;
    r.changed(K);
    const b = r.start(K) ?? 0;
    expect(r.answering(K)).toBe(true);
    expect(r.land(K, a)).toEqual({ use: true, moved: true });
    expect(r.land(K, b)).toEqual({ use: true, moved: false });
    expect(r.answering(K)).toBe(false);
  });

  it("counts no older ask as answering once a newer landing is used", () => {
    const { r } = reads();
    r.start(K);
    const b = r.start(K) ?? 0;
    expect(r.land(K, b).use).toBe(true);
    // Ask 1 is still away, but its answer can never be used.
    expect(r.answering(K)).toBe(false);
    r.settle(K);
    r.start(K);
    expect(r.answering(K)).toBe(true);
    r.end();
  });

  it("drops every answer asked before a card was let go, and keeps its places taken", () => {
    const { r, places, started } = reads();
    const a = r.start(K) ?? 0;
    const b = r.start(K) ?? 0;
    r.start(K);
    r.release(K);
    expect(places.busy(K)).toBe(2);
    expect(r.answering(K)).toBe(false);
    r.settle(K);
    expect(started).toEqual([]);
    expect(r.land(K, a).use).toBe(false);
    expect(r.land(K, b).use).toBe(false);
    expect(r.start(K)).toBe(3);
  });

  it("says a card still waits only while both places stay taken past the declared time", async () => {
    const { r, told } = reads();
    expect(STILL_WAITING_MS).toBe(2_000);
    const a = r.start(K) ?? 0;
    r.start(K);
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS - 1);
    expect([r.waiting().has(K), told()]).toEqual([false, 0]);
    await vi.advanceTimersByTimeAsync(1);
    expect([r.waiting().has(K), told()]).toEqual([true, 1]);
    // A place frees: nothing waits on both, and that is told at once.
    r.settle(K);
    expect([r.waiting().has(K), told()]).toEqual([false, 2]);
    expect(r.land(K, a).use).toBe(true);
    expect(r.waiting().has(K)).toBe(false);
    // Both taken again: it waits again only after the declared time.
    r.start(K);
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS - 1);
    expect([r.waiting().has(K), told()]).toEqual([false, 2]);
    await vi.advanceTimersByTimeAsync(1);
    expect([r.waiting().has(K), told()]).toEqual([true, 3]);
    r.end();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("tells nothing when a place frees for a card that was not waiting", () => {
    const { r, told } = reads();
    r.start(K);
    r.start(K);
    r.settle(K);
    expect([r.waiting().has(K), told()]).toEqual([false, 0]);
    r.end();
  });

  it("says nothing when a place frees in time, and leaves no timer after a release or the end", async () => {
    const { r, told } = reads();
    r.start(K);
    r.start(K);
    r.settle(K);
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS * 2);
    expect([r.waiting().has(K), told(), vi.getTimerCount()]).toEqual([
      false,
      0,
      0,
    ]);
    r.start(K);
    r.release(K);
    expect(vi.getTimerCount()).toBe(0);
    r.start(K);
    r.start(M);
    r.start(M);
    r.end();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("says a card still waits when it finds both places taken by calls from before", async () => {
    const places = new CardReadPlaces();
    const old = reads(places);
    old.r.start(K);
    old.r.start(K);
    old.r.end();
    const now = reads(places);
    expect(now.r.start(K)).toBeNull();
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS);
    expect(now.r.waiting().has(K)).toBe(true);
    // A call of the reader before ends: the place goes to the reader now.
    old.r.settle(K);
    expect([old.started, now.started]).toEqual([[], [K]]);
    now.r.end();
  });
});

describe("settledWith", () => {
  it("settles when the read does, either way, and never rejects", async () => {
    const ok = settledWith(Promise.resolve(1));
    await expect(ok.read).resolves.toBe(1);
    await expect(ok.settled).resolves.toBeUndefined();
    const no = settledWith(Promise.reject(new Error("no")));
    await expect(no.read).rejects.toThrow("no");
    await expect(no.settled).resolves.toBeUndefined();
  });
});
