// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BoardReader, type BoardReadState } from "./boardReader";

const POLL = 1000;
const K = "hylla.work@main/card/k";
const OTHER = "hylla.work@main/card/m";
const FAILED = "the card read failed";

function card(
  id: string,
  title: string,
  comments: readonly string[] = [],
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

/**
 * A desktop whose board the test changes. A whole read of a card off the
 * board finds what `off` holds: the card as archived, or null once deleted.
 */
function board() {
  const world = {
    cards: [card(K, "Kept", ["first"]), card(OTHER, "Other")],
    off: new Map<string, KanbanFreeCard | null>(),
    fail: null as string | null,
    /** Whole reads wait, oldest first, until the test lands them. */
    slow: false,
  };
  const waiting: (() => void)[] = [];
  const answer = (id: string) => {
    if (world.fail !== null) throw world.fail;
    return {
      card: null,
      free_card:
        world.cards.find((c) => c.id === id) ?? world.off.get(id) ?? null,
    };
  };
  const d = desktop({
    hylla_kanban_board: (): KanbanBoard => ({
      columns: [{ name: "todo", position: 0 }],
      runs: [],
      cards: [],
      free_cards: world.cards,
    }),
    hylla_kanban_card: ({ cardId }) => {
      const id = String(cardId);
      if (!world.slow) return answer(id);
      // Answered as the world stands when it lands, as a slow link does.
      return new Promise((resolve, reject) =>
        waiting.push(() => {
          try {
            resolve(answer(id));
          } catch (err) {
            reject(err);
          }
        }),
      );
    },
  });
  /** Lands the oldest whole read still waiting. */
  const land = () => waiting.shift()?.();
  /** Whole reads of card `id` asked for so far. */
  const reads = (id = K) =>
    d.calls("hylla_kanban_card").filter((a) => a.cardId === id).length;
  /** Somebody else's write: the board's mark moves. */
  const change = (edit: () => void) => {
    edit();
    d.wrote();
  };
  const leave = () =>
    change(() => {
      world.cards = world.cards.filter((c) => c.id !== K);
    });
  const touchOther = (title: string) =>
    change(() => {
      world.cards = world.cards.map((c) =>
        c.id === OTHER ? { ...c, title, version: `${c.version}+` } : c,
      );
    });
  return { world, client: d.client, reads, change, leave, touchOther, land };
}

function watching(reader: BoardReader) {
  const seen: BoardReadState[] = [];
  const stop = reader.watch((s) => seen.push(s), POLL);
  const last = () => seen[seen.length - 1];
  const shown = (id: string) =>
    last().board?.free_cards.find((c) => c.id === id);
  return { stop, last, shown };
}

describe("BoardReader and the card held open", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  it("says why a held card's thread could not be read, until a read lands", async () => {
    const b = board();
    b.world.fail = FAILED;
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadFailures?.get(K)).toContain(FAILED);
    expect(w.shown(K)?.thread_held).toBe(false);

    // The next quiet poll reads it again, and the failure goes with it.
    b.world.fail = null;
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    expect(w.last().threadFailures?.has(K)).toBe(false);
    expect(w.shown(K)?.comments[0].body).toBe("first");
    release();
    w.stop();
  });

  it("reads a held card's thread again when asked, once while a read is on its way, never for a card not held", async () => {
    const b = board();
    b.world.fail = FAILED;
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.reads()).toBe(1);

    b.world.fail = null;
    reader.readThread(K);
    reader.readThread(K);
    reader.readThread(OTHER);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.reads()).toBe(2);
    expect(b.reads(OTHER)).toBe(0);
    expect(w.last().threadFailures?.has(K)).toBe(false);
    expect(w.shown(K)?.comments[0].body).toBe("first");
    release();
    w.stop();
  });

  it("forgets a failure, and reads no more, once the card is let go", async () => {
    const b = board();
    b.world.fail = FAILED;
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadFailures?.has(K)).toBe(true);
    release();
    expect(w.last().threadFailures?.has(K)).toBe(false);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    b.touchOther("Other, again");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(1);
    w.stop();
  });

  it("reads a held card again as it leaves the board and on each later board change, and says what it found", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.reads()).toBe(1);
    expect(w.last().offBoard?.has(K)).toBe(false);

    b.world.off.set(K, {
      ...card(K, "Kept", ["first", "written before the archive"]),
      archived: true,
    });
    b.leave();
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    expect(
      w
        .last()
        .offBoard?.get(K)
        ?.comments.map((c) => c.body),
    ).toEqual(["first", "written before the archive"]);

    // A quiet board brings no read.
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(2);

    // Any later change to the board reads it again: the board does not say
    // whether a card off it changed.
    b.world.off.set(K, null);
    b.touchOther("Other, again");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(3);
    expect(w.last().offBoard?.has(K)).toBe(true);
    expect(w.last().offBoard?.get(K)).toBe(null);

    release();
    expect(w.last().offBoard?.has(K)).toBe(false);
    b.touchOther("Other, once more");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(3);
    w.stop();
  });

  it("says why a card off the board could not be read, and reads it again on the next poll", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);

    b.world.fail = FAILED;
    b.leave();
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(2);
    expect(w.last().threadFailures?.get(K)).toContain(FAILED);
    expect(w.last().offBoard?.has(K)).toBe(false);

    b.world.fail = null;
    b.world.off.set(K, { ...card(K, "Kept", ["first"]), archived: true });
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(3);
    expect(w.last().threadFailures?.has(K)).toBe(false);
    expect(w.last().offBoard?.get(K)).toMatchObject({ archived: true });
    release();
    w.stop();
  });

  // On a busy board over a slow link, a read asked on every change would be
  // passed by the next one before it lands, and the card would never update.
  it("reads a card off a busy board two at a time, so each read lands, and owes one more", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.reads()).toBe(1);

    b.world.slow = true;
    b.world.off.set(K, { ...card(K, "Kept", ["first"]), archived: true });
    b.leave();
    await vi.advanceTimersByTimeAsync(POLL);
    for (const n of [1, 2, 3, 4]) {
      b.touchOther(`Other ${n}`);
      await vi.advanceTimersByTimeAsync(POLL);
    }
    expect(b.reads()).toBe(3);

    b.world.off.set(K, {
      ...card(K, "Kept", ["first", "second"]),
      archived: true,
    });
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(
      w
        .last()
        .offBoard?.get(K)
        ?.comments.map((c) => c.body),
    ).toEqual(["first", "second"]);
    expect(b.reads()).toBe(4);

    b.world.off.set(K, {
      ...card(K, "Kept", ["first", "second", "third"]),
      archived: true,
    });
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().offBoard?.get(K)?.comments).toHaveLength(3);
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().offBoard?.get(K)?.comments).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(4);
    release();
    w.stop();
  });

  it("says a failed read of a card off a busy board, and still reads the one more it owes", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);

    b.world.slow = true;
    b.leave();
    await vi.advanceTimersByTimeAsync(POLL);
    for (const n of [1, 2, 3, 4]) {
      b.touchOther(`Other ${n}`);
      await vi.advanceTimersByTimeAsync(POLL);
    }
    expect(b.reads()).toBe(3);

    b.world.fail = FAILED;
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadFailures?.get(K)).toContain(FAILED);
    expect(b.reads()).toBe(4);

    b.world.fail = null;
    b.world.off.set(K, { ...card(K, "Kept", ["first"]), archived: true });
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadFailures?.has(K)).toBe(false);
    expect(w.last().offBoard?.get(K)).toMatchObject({ archived: true });
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadFailures?.has(K)).toBe(false);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(4);
    release();
    w.stop();
  });

  it("owes no more reads of a card let go while one is on its way", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);

    b.world.slow = true;
    b.leave();
    await vi.advanceTimersByTimeAsync(POLL);
    b.touchOther("Other, again");
    await vi.advanceTimersByTimeAsync(POLL);
    b.touchOther("Other, once more");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.reads()).toBe(3);

    release();
    b.land();
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().offBoard?.has(K)).toBe(false);
    b.touchOther("Other, after");
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(3);
    w.stop();
  });

  // Agents writing to the open card change it on every poll. Over a slow link
  // a read asked on each change would be passed by the next before it landed.
  it("reads a held card that changes on a busy board two at a time, and marks each answer asked before a later change until one asked after it lands", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.reads()).toBe(1);

    const write = (n: number) =>
      b.change(() => {
        b.world.cards = b.world.cards.map((c) =>
          c.id === K
            ? {
                ...c,
                version: `v${n}`,
                comments: [
                  ...c.comments,
                  { id: `${K}/c${n}`, author: "builder", body: `write ${n}` },
                ],
              }
            : c,
        );
      });
    b.world.slow = true;
    write(2);
    await vi.advanceTimersByTimeAsync(POLL);
    const asked = b.world.cards;
    for (const n of [3, 4, 5]) {
      write(n);
      await vi.advanceTimersByTimeAsync(POLL);
    }
    expect(b.reads()).toBe(3);
    const newest = b.world.cards;

    // The read asked at the second version answers what the card held then.
    b.world.cards = asked;
    b.land();
    b.world.cards = newest;
    await vi.advanceTimersByTimeAsync(0);
    expect([
      w.shown(K)?.version,
      w.shown(K)?.comments.map((c) => c.body),
      w.shown(K)?.thread_stale,
      w.last().threadReads.has(K),
    ]).toEqual(["v5", ["first", "write 2"], true, false]);
    expect(b.reads()).toBe(4);

    // Asked at the third version, before the changes seen since: it answers
    // the newest thread, still marked.
    const all = ["first", "write 2", "write 3", "write 4", "write 5"];
    const now = () => [
      w.shown(K)?.version,
      w.shown(K)?.comments.map((c) => c.body),
      w.shown(K)?.thread_stale === true,
      w.last().threadReads.has(K),
    ];
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(now()).toEqual(["v5", all, true, false]);
    b.land();
    await vi.advanceTimersByTimeAsync(0);
    expect(now()).toEqual(["v5", all, false, true]);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(4);
    release();
    w.stop();
  });

  // A decision the desktop holds before the card's own row changes the light
  // card with no new version and no new touched number. A whole read asked
  // before it holds the card as it was, so it is never shown as current.
  const decisions = {
    body: (c: KanbanFreeCard) => ({ ...c, body: "decided" }),
    answer: (c: KanbanFreeCard) => ({
      ...c,
      questions: c.questions.map((q) => ({
        ...q,
        answers: [{ id: `${q.id}/a0`, author: "evan", body: "yes" }],
      })),
    }),
  };
  for (const [what, decide] of Object.entries(decisions))
    for (const first of ["landed", "on its way"])
      it(`marks a read asked before a decision that changed the ${what} at the same version, first read ${first}, until the next read lands`, async () => {
        const b = board();
        b.world.cards = b.world.cards.map((c) =>
          c.id === K
            ? {
                ...c,
                touched_seq: 7,
                questions: [
                  {
                    id: `${K}/q0`,
                    author: "builder",
                    title: "Ship it?",
                    body: "Ship it?",
                    caused_by: null,
                    answers: [],
                  },
                ],
              }
            : c,
        );
        const reader = new BoardReader(b.client);
        const w = watching(reader);
        await vi.advanceTimersByTimeAsync(0);
        b.world.slow = first === "on its way";
        const release = reader.hold(K);
        await vi.advanceTimersByTimeAsync(0);
        b.world.slow = true;
        if (first === "landed") reader.readThread(K);
        expect(b.reads()).toBe(first === "landed" ? 2 : 1);
        const asked = b.world.cards;

        b.change(() => {
          b.world.cards = b.world.cards.map((c) =>
            c.id === K ? decide(c) : c,
          );
        });
        await vi.advanceTimersByTimeAsync(POLL);
        const decided = b.world.cards;
        const answers = () =>
          w.shown(K)?.questions.flatMap((q) => q.answers.map((a) => a.body));
        // Before the old read lands, the read held is not current either.
        if (first === "landed")
          expect
            .soft([w.shown(K)?.thread_stale, w.last().threadReads.has(K)])
            .toEqual([true, false]);

        b.world.cards = asked;
        b.land();
        b.world.cards = decided;
        await vi.advanceTimersByTimeAsync(0);
        expect([
          w.shown(K)?.version,
          w.shown(K)?.touched_seq,
          w.shown(K)?.body,
          w.shown(K)?.thread_stale,
          w.last().threadReads.has(K),
        ]).toEqual(["v1", 7, what === "body" ? "decided" : "", true, false]);
        expect(b.reads()).toBe(first === "landed" ? 3 : 2);

        b.land();
        await vi.advanceTimersByTimeAsync(0);
        expect([
          w.shown(K)?.body,
          answers(),
          w.shown(K)?.thread_stale === true,
          w.last().threadReads.has(K),
        ]).toEqual([
          what === "body" ? "decided" : "",
          what === "answer" ? ["yes"] : [],
          false,
          true,
        ]);
        await vi.advanceTimersByTimeAsync(POLL * 3);
        expect(b.reads()).toBe(first === "landed" ? 3 : 2);
        release();
        w.stop();
      });

  it("reads a card back on the board as any held card, and says nothing of it off the board", async () => {
    const b = board();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(K);
    await vi.advanceTimersByTimeAsync(0);
    const archived = { ...card(K, "Kept", ["first"]), archived: true };
    b.world.off.set(K, archived);
    b.leave();
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().offBoard?.has(K)).toBe(true);

    b.change(() => {
      b.world.cards = [...b.world.cards, card(K, "Kept", ["first"])];
    });
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().offBoard?.has(K)).toBe(false);
    expect(w.shown(K)?.comments[0].body).toBe("first");
    const reads = b.reads();
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.reads()).toBe(reads);
    release();
    w.stop();
  });
});
