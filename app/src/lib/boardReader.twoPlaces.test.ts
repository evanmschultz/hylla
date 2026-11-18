// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import { TOO_SLOW } from "@/lib/boardReadWords";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { endPairing } from "@/lib/remote/linkStatus";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  BoardReader,
  type BoardReadState,
  sharedBoardReader,
} from "./boardReader";
import { CardReadPlaces, STILL_WAITING_MS } from "./cardReadPlaces";

/**
 * Whole reads of a card held open take one of two places, each held until
 * the desktop call itself ends. The fake desktop counts its own calls still
 * running, never a promise the client gave up on.
 */

const POLL = 1000;
const K = "hylla.work@main/card/k";
const OTHER = "hylla.work@main/card/m";
const FAILED = "the card read failed";

function card(
  id: string,
  title: string,
  comments: string[] = [],
): KanbanFreeCard {
  return {
    id,
    title,
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: comments.map((body, i) => ({
      id: `${id}/c${i}`,
      author: "builder",
      body,
    })),
    questions: [],
    outcomes: [],
  };
}

type Call = {
  /** What the card held when the call was asked. */
  asked: KanbanFreeCard | null;
  done: boolean;
  answer: () => void;
  fail: (why?: string) => void;
};

/**
 * A desktop whose whole reads of K, while `slow`, wait until the test ends
 * them, each answering the card as it stood when asked. With `lag`, each
 * answers by itself that many ms after it was asked.
 */
function board() {
  const world = {
    cards: [card(K, "Kept", ["first"]), card(OTHER, "Other")],
    slow: false,
    lag: null as number | null,
  };
  const calls: Call[] = [];
  let peak = 0;
  const away = () => calls.filter((c) => !c.done).length;
  const now = () => world.cards.find((c) => c.id === K) ?? null;
  const d = desktop({
    hylla_kanban_board: (): KanbanBoard => ({
      columns: [{ name: "todo", position: 0 }],
      runs: [],
      cards: [],
      free_cards: world.cards,
    }),
    hylla_kanban_card: ({ cardId }) => {
      const id = String(cardId);
      const free = world.cards.find((c) => c.id === id) ?? null;
      if (id !== K || (!world.slow && world.lag === null))
        return { card: null, free_card: free };
      return new Promise((resolve, reject) => {
        const call: Call = {
          asked: free,
          done: false,
          answer: () => {
            if (call.done) return;
            call.done = true;
            resolve({ card: null, free_card: call.asked });
          },
          fail: (why = FAILED) => {
            if (call.done) return;
            call.done = true;
            reject(why);
          },
        };
        calls.push(call);
        peak = Math.max(peak, away());
        if (world.lag !== null) setTimeout(call.answer, world.lag);
      });
    },
  });
  const say = (body: string) => {
    world.cards = world.cards.map((c) =>
      c.id === K
        ? {
            ...c,
            version: `${c.version}+`,
            touched_seq: (c.touched_seq ?? 1) + 1,
            comments: [
              ...c.comments,
              { id: `${K}/c${c.comments.length}`, author: "builder", body },
            ],
          }
        : c,
    );
    d.wrote();
  };
  return {
    world,
    client: d.client,
    calls,
    away,
    peak: () => peak,
    reads: () => calls.length,
    say,
    now,
    wrote: d.wrote,
  };
}

function watching(reader: BoardReader) {
  const seen: BoardReadState[] = [];
  const stop = reader.watch((s) => seen.push(s), POLL);
  const last = () => seen[seen.length - 1];
  const shown = () => last().board?.free_cards.find((c) => c.id === K);
  const words = () => shown()?.comments.map((c) => c.body);
  const current = () => [
    shown()?.thread_stale === true,
    last().threadReads.has(K),
  ];
  return { stop, last, shown, words, current };
}

async function settle() {
  await vi.advanceTimersByTimeAsync(0);
}

describe("BoardReader's two places for a held card's whole reads", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  it("A: reads a changed card beside a call that never ends, and never has more than two away", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    const release = reader.hold(K);
    await settle();
    expect(b.reads()).toBe(1);

    for (let n = 1; n <= 8; n += 1) {
      b.say(`write ${n}`);
      await vi.advanceTimersByTimeAsync(POLL);
      // The first call stays away; the newest is answered.
      const newest = b.calls[b.calls.length - 1];
      expect(newest).not.toBe(b.calls[0]);
      newest.answer();
      await settle();
      expect(w.words()).toEqual(b.now()?.comments.map((c) => c.body));
      expect(w.current()).toEqual([false, true]);
    }
    expect([b.peak(), b.away(), b.calls[0].done]).toEqual([2, 1, false]);
    release();
    w.stop();
    b.calls[0].answer();
  });

  it("B: keeps laying fresh answers over a card whose every read is slower than the poll, with two away at most", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    const release = reader.hold(K);
    await settle();
    b.world.lag = POLL + 100;
    const lengths: number[] = [];
    for (let n = 1; n <= 12; n += 1) {
      b.say(`write ${n}`);
      await vi.advanceTimersByTimeAsync(POLL);
      lengths.push(w.words()?.length ?? 0);
    }
    // Every few polls a fresher thread shows: no read starves.
    for (let i = 3; i < lengths.length; i += 1)
      expect(lengths[i]).toBeGreaterThan(lengths[i - 3]);
    expect(lengths[lengths.length - 1]).toBeGreaterThanOrEqual(10);
    expect(b.peak()).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(w.words()).toHaveLength(13);
    expect(w.current()).toEqual([false, true]);
    release();
    w.stop();
  });

  for (const late of ["answer", "failure"] as const)
    it(`C: keeps a fresher answer, its receipt and no failure when an older ${late} lands after it`, async () => {
      const b = board();
      const reader = new BoardReader(b.client);
      const w = watching(reader);
      await settle();
      b.world.slow = true;
      const release = reader.hold(K);
      await settle();
      b.say("second");
      await vi.advanceTimersByTimeAsync(POLL);
      expect(b.reads()).toBe(2);
      b.calls[1].answer();
      await settle();
      const receipt = w.last().threadReads.get(K);
      const fresh = w.shown();
      expect(w.words()).toEqual(["first", "second"]);

      if (late === "answer") b.calls[0].answer();
      else b.calls[0].fail();
      await settle();
      expect([
        w.shown(),
        w.last().threadReads.get(K),
        w.last().threadFailures.has(K),
      ]).toEqual([fresh, receipt, false]);
      expect(w.current()).toEqual([false, true]);
      await vi.advanceTimersByTimeAsync(POLL * 3);
      expect(b.reads()).toBe(2);
      release();
      w.stop();
    });

  it("D: never starts a third call for a card let go and held again, lays nothing it read for the card let go, and reads it once a place frees", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    let release = reader.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);

    release();
    release = reader.hold(K);
    for (let n = 3; n <= 6; n += 1) {
      b.say(`write ${n}`);
      await vi.advanceTimersByTimeAsync(POLL);
    }
    reader.readThread(K);
    await settle();
    expect([b.reads(), b.peak()]).toEqual([2, 2]);

    // Asked before the card was let go: older than the hold now.
    b.calls[0].answer();
    await settle();
    expect(w.last().threadReads.has(K)).toBe(false);
    expect(b.reads()).toBe(3);
    b.calls[2].answer();
    await settle();
    expect(w.words()).toEqual(b.now()?.comments.map((c) => c.body));
    expect(w.current()).toEqual([false, true]);
    b.calls[1].answer();
    await settle();
    expect(w.words()).toEqual(b.now()?.comments.map((c) => c.body));
    expect(b.peak()).toBe(2);
    release();
    w.stop();
  });

  it("D: lays nothing for a card let go when its read lands", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    const release = reader.hold(K);
    await settle();
    release();
    b.calls[0].answer();
    await settle();
    expect([w.last().threadReads.has(K), w.last().threadReadSequence]).toEqual([
      false,
      0,
    ]);
    w.stop();
  });

  it("D: a reader after end() over the same places starts no third call, and reads once a place frees", async () => {
    const b = board();
    const places = new CardReadPlaces();
    const first = new BoardReader(b.client, null, places);
    const w1 = watching(first);
    await settle();
    b.world.slow = true;
    first.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    first.end();
    w1.stop();

    const next = new BoardReader(b.client, null, places);
    const w = watching(next);
    await settle();
    const release = next.hold(K);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(2);
    b.calls[0].answer();
    await settle();
    expect(b.reads()).toBe(3);
    b.calls[2].answer();
    await settle();
    expect(w.words()).toEqual(["first", "second"]);
    expect(b.peak()).toBe(2);
    release();
    w.stop();
    b.calls[1].answer();
  });

  it("D: the app's reader after a pairing reset starts no third call, and reads once a place frees", async () => {
    const b = board();
    const first = sharedBoardReader();
    const w1 = watching(first);
    await settle();
    b.world.slow = true;
    first.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    endPairing();

    const next = sharedBoardReader();
    expect(next).not.toBe(first);
    const w = watching(next);
    await settle();
    const release = next.hold(K);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(2);
    b.calls[1].answer();
    await settle();
    expect(b.reads()).toBe(3);
    expect(w1.last().board).toBeNull();
    b.calls[2].answer();
    await settle();
    expect(w.words()).toEqual(["first", "second"]);
    expect(w.current()).toEqual([false, true]);
    release();
    w.stop();
    b.calls[0].answer();
    await settle();
    endPairing();
  });

  // A decision the desktop holds before the card's own row changes the light
  // card with no new version and no new touched number.
  const decided = (b: ReturnType<typeof board>) => {
    b.world.cards = b.world.cards.map((c) =>
      c.id === K ? { ...c, body: "decided" } : c,
    );
    b.wrote();
  };
  for (const order of [
    "old answer, then new failure",
    "old failure, then new answer",
    "new answer, then old answer",
  ])
    it(`E: shows the same-version decision as current only once a read asked after it lands (${order})`, async () => {
      const b = board();
      b.world.cards = b.world.cards.map((c) =>
        c.id === K ? { ...c, touched_seq: 7 } : c,
      );
      const reader = new BoardReader(b.client);
      const w = watching(reader);
      await settle();
      const release = reader.hold(K);
      await settle();
      b.world.slow = true;
      // A read on its way, asked before the decision.
      reader.readThread(K);
      decided(b);
      await vi.advanceTimersByTimeAsync(POLL);
      expect(b.reads()).toBe(2);
      expect(w.current()).toEqual([true, false]);
      const [before, after] = b.calls;

      if (order === "old answer, then new failure") {
        before.answer();
        await settle();
        expect(w.current()).toEqual([true, false]);
        after.fail();
        await settle();
        expect(w.current()).toEqual([true, false]);
        expect(w.last().threadFailures.has(K)).toBe(true);
        // The next quiet poll reads it again, asked after the decision.
        await vi.advanceTimersByTimeAsync(POLL);
        expect(b.reads()).toBe(3);
        b.calls[2].answer();
        await settle();
      } else if (order === "old failure, then new answer") {
        before.fail();
        await settle();
        expect(w.current()).toEqual([true, false]);
        after.answer();
        await settle();
      } else {
        after.answer();
        await settle();
        expect(w.current()).toEqual([false, true]);
        before.answer();
        await settle();
      }
      expect([w.shown()?.body, ...w.current()]).toEqual([
        "decided",
        false,
        true,
      ]);
      expect(w.last().threadFailures.has(K)).toBe(false);
      release();
      w.stop();
    });

  it("H: a card whose newest answer landed reads as current while an older ask is away, and reopens current", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    let release = reader.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    b.calls[1].answer();
    await settle();
    expect([b.calls[0].done, ...w.current()]).toEqual([false, false, true]);
    // Closed and opened again, it is current: no read, no mark.
    release();
    release = reader.hold(K);
    await settle();
    expect([b.reads(), ...w.current()]).toEqual([2, false, true]);
    release();
    w.stop();
    b.calls[0].answer();
  });

  it("H: Try again after a newer failure starts exactly one read while an older ask is away", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    const release = reader.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    b.calls[1].fail();
    await settle();
    expect([b.calls[0].done, w.last().threadFailures.has(K)]).toEqual([
      false,
      true,
    ]);
    reader.readThread(K);
    reader.readThread(K);
    await settle();
    expect(b.reads()).toBe(3);
    release();
    w.stop();
    b.calls[0].answer();
    b.calls[2].answer();
  });

  it("I: a card read whose call throws at once fails like any read and keeps both places", async () => {
    const b = board();
    let throwing = true;
    const client = Object.create(b.client) as typeof b.client;
    client.kanbanCardWatched = undefined;
    client.kanbanCard = (id) => {
      if (throwing) throw new Error("no link");
      return b.client.kanbanCard(id);
    };
    const reader = new BoardReader(client);
    const w = watching(reader);
    await settle();
    const release = reader.hold(K);
    await settle();
    expect(w.last().threadFailures.get(K)).toContain("no link");
    throwing = false;
    b.world.slow = true;
    reader.readThread(K);
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([b.reads(), b.away()]).toEqual([2, 2]);
    release();
    w.stop();
    for (const c of b.calls) c.answer();
  });

  it("F: over deadlines whose calls never end, keeps two away, starts nothing more, says so truthfully, and reads once one ends", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    const release = reader.hold(K);
    await settle();
    b.world.slow = true;
    const deadlines = 3;
    for (let t = 0; t < (deadlines * HTTP_TIMEOUT_MS) / POLL; t += 1) {
      b.say(`write ${t}`);
      await vi.advanceTimersByTimeAsync(POLL);
      expect(b.away()).toBeLessThanOrEqual(2);
    }
    expect([b.reads(), b.away(), b.peak()]).toEqual([2, 2, 2]);
    expect(w.last().threadFailures.get(K)).toBe(TOO_SLOW);
    expect(w.last().threadWaits.has(K)).toBe(true);
    expect(w.current()).toEqual([true, false]);

    reader.readThread(K);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(2);
    expect(w.last().threadWaits.has(K)).toBe(true);

    // One call ends at last: its answer came too late, its place is free.
    b.calls[0].answer();
    await settle();
    expect(b.reads()).toBe(3);
    // The owed read takes the freed place: it waits again only after the declared time.
    expect(w.last().threadWaits.has(K)).toBe(false);
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS - 1);
    expect(w.last().threadWaits.has(K)).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(w.last().threadWaits.has(K)).toBe(true);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(3);
    b.calls[2].answer();
    await settle();
    expect(w.words()).toEqual(b.now()?.comments.map((c) => c.body));
    expect(w.current()).toEqual([false, true]);
    expect(w.last().threadFailures.has(K)).toBe(false);
    expect(w.last().threadWaits.has(K)).toBe(false);
    release();
    w.stop();
    b.calls[1].answer();
  });

  it("G: says the card still waits once both places stay taken the declared time, and stops once an answer lands", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    const release = reader.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS - 1);
    expect(w.last().threadWaits.has(K)).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(w.last().threadWaits.has(K)).toBe(true);
    expect(b.reads()).toBe(2);
    b.calls[1].answer();
    await settle();
    expect(w.last().threadWaits.has(K)).toBe(false);
    expect(w.words()).toEqual(["first", "second"]);
    release();
    w.stop();
    b.calls[0].answer();
    await settle();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("G: after two real failures past the declared time, waits for nothing, says it failed, and Try again starts one read", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await settle();
    b.world.slow = true;
    const release = reader.hold(K);
    await settle();
    b.say("second");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    await vi.advanceTimersByTimeAsync(STILL_WAITING_MS);
    expect(w.last().threadWaits.has(K)).toBe(true);

    b.calls[0].fail();
    b.calls[1].fail();
    await settle();
    expect([
      b.away(),
      w.last().threadWaits.has(K),
      w.last().threadFailures.has(K),
    ]).toEqual([0, false, true]);

    reader.readThread(K);
    await settle();
    expect(b.reads()).toBe(3);
    release();
    w.stop();
    b.calls[2].answer();
  });
});
