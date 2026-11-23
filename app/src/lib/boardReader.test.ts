// @vitest-environment jsdom

import { type Answer, desktop } from "@/features/kanban/desktop.test-support";
import { lostThread } from "@/features/kanban/KanbanCardDetail";
import { openOn } from "@/features/kanban/seen";
import type {
  KanbanBoardChanges,
  KanbanBoardSinceRequest,
  KanbanEntry,
  KanbanFreeCard,
  KanbanQuestion,
} from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BoardCopyStore,
  BoardReader,
  type BoardReadState,
  KEPT_THREADS_MAX,
  keepBoardCopiesIn,
  sharedBoardReader,
} from "./boardReader";
import { applyChanges, type BoardCopy, boardDigest } from "./boardSync";
import { endPairing, setLinkStatus } from "./remote/linkStatus";

const POLL = 1000;
const ID = (key: string) => `hylla.work@main/card/${key}`;

/** A card as the desktop's light list carries it: no thread texts. */
function light(key: string, title: string, touched: number): KanbanFreeCard {
  return {
    id: ID(key),
    title,
    column: "todo",
    branch: null,
    body: "",
    attachments: [],
    version: `v${touched}`,
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: touched,
    touched_seq: touched,
    comments: [{ id: `${ID(key)}/c`, author: "orchestrator", body: "" }],
    questions: [],
    outcomes: [],
    thread_held: false,
  };
}

/**
 * The desktop's board, kept as the desktop keeps it: each write takes the
 * next write number, and an ask is answered with exactly what changed since
 * it, or whole for `since` 0, another store, or a `since` past its writes. A
 * test may have the next answer to any command be otherwise, once.
 */
function backend() {
  const world = {
    at: 1,
    store: "store-1",
    cards: new Map<string, KanbanFreeCard>([[ID("k"), light("k", "First", 1)]]),
    /** Card id → the write that deleted it. */
    gone: new Map<string, number>(),
    /** Card id → the write that put it in the Archived lane. */
    shelved: new Map<string, number>(),
    mark: "1",
    poll: POLL,
  };
  const next: Record<string, Answer[]> = {};
  const once =
    (cmd: string, fallback: Answer): Answer =>
    (args) =>
      (next[cmd]?.shift() ?? fallback)(args);
  const answer = (ask: KanbanBoardSinceRequest): KanbanBoardChanges => {
    const whole =
      ask.since === 0 || ask.store_id !== world.store || ask.since > world.at;
    const since = whole ? 0 : ask.since;
    const cards = [...world.cards.values()];
    return {
      at: world.at,
      since,
      store_id: world.store,
      ids_digest: boardDigest(cards.map((c) => [c.id, c.touched_seq ?? 0])),
      open_count: cards.length,
      person: "developer",
      cards: [],
      free_cards: cards.filter((c) => (c.touched_seq ?? 0) > since),
      removed: whole
        ? []
        : [...world.gone].filter(([, at]) => at > since).map(([id]) => id),
      archived: whole
        ? []
        : [...world.shelved].filter(([, at]) => at > since).map(([id]) => id),
      archived_count: 0,
      columns: whole ? [{ name: "todo", position: 0 }] : null,
      orders: {},
      runs: whole ? [] : null,
      recipients_default: whole ? [] : null,
      looks: whole
        ? {
            archived_lane_shown: false,
            card_kinds: [],
            entry_labels: [],
            colours: [],
          }
        : null,
      held: {},
    };
  };
  const d = desktop({
    hylla_kanban_board_mark: once("hylla_kanban_board_mark", () => ({
      mark: world.mark,
    })),
    hylla_kanban_board_since: once("hylla_kanban_board_since", (args) =>
      answer(args.request as KanbanBoardSinceRequest),
    ),
    hylla_board_sync_settings: once("hylla_board_sync_settings", () => ({
      mark_poll_ms: world.poll,
      archived_page_bytes: 262144,
      comment_timeout_ms: 60_000,
    })),
    hylla_kanban_card: once("hylla_kanban_card", (args) =>
      wholeRead(String(args.cardId)),
    ),
  });
  /** The desktop's whole read of card `id`, threads and all. */
  function wholeRead(id: string) {
    const card = world.cards.get(id);
    return {
      card: null,
      free_card:
        card === undefined
          ? null
          : {
              ...card,
              thread_held: true,
              comments: card.comments.map((c) => ({
                ...c,
                body: `the words of ${card.title}`,
              })),
            },
    };
  }
  /**
   * A whole read the test lands by hand, answered as the desktop stands when
   * it lands.
   */
  const slowRead = (): (() => void) => {
    let land = () => {};
    nextAnswer(
      "hylla_kanban_card",
      (args) =>
        new Promise((resolve) => {
          land = () => resolve(wholeRead(String(args.cardId)));
        }),
    );
    return () => land();
  };
  /** One write to card `key`: `patch` laid over it at the next write number. */
  const change = (key: string, patch: Partial<KanbanFreeCard>) => {
    const was = world.cards.get(ID(key));
    if (was === undefined) throw new Error(`no card ${key}`);
    world.at += 1;
    world.cards.set(ID(key), {
      ...was,
      updated_seq: world.at,
      touched_seq: world.at,
      ...patch,
    });
    world.mark = String(world.at);
  };
  const archive = (key: string) => {
    world.at += 1;
    world.cards.delete(ID(key));
    world.shelved.set(ID(key), world.at);
    world.mark = String(world.at);
  };
  const write = (key: string, title: string) => {
    world.at += 1;
    world.cards.set(ID(key), light(key, title, world.at));
    world.mark = String(world.at);
  };
  const remove = (key: string) => {
    world.at += 1;
    world.cards.delete(ID(key));
    world.gone.set(ID(key), world.at);
    world.mark = String(world.at);
  };
  /** A failure as it crosses from the desktop: its words alone. */
  const failing =
    (why: unknown): Answer =>
    () => {
      throw why;
    };
  const nextAnswer = (cmd: string, a: Answer) => {
    next[cmd] ??= [];
    next[cmd].push(a);
  };
  return {
    client: d.client,
    world,
    write,
    remove,
    change,
    archive,
    slowRead,
    wholeRead,
    marks: () => d.calls("hylla_kanban_board_mark").length,
    asks: () =>
      d
        .calls("hylla_kanban_board_since")
        .map((a) => (a.request as KanbanBoardSinceRequest).since),
    cardReads: () => d.calls("hylla_kanban_card").length,
    /** Reads of the whole board by its old command, which no reader needs. */
    boardReads: () => d.calls("hylla_kanban_board").length,
    failOnce: (cmd: string, why: unknown) => nextAnswer(cmd, failing(why)),
    nextAnswer,
    answer,
  };
}

function watching(reader: BoardReader, intervalMs?: number) {
  const seen: BoardReadState[] = [];
  const stop = reader.watch((s) => seen.push(s), intervalMs);
  const last = () => seen[seen.length - 1];
  return { seen, stop, last };
}

const titles = (s: BoardReadState) => s.board?.free_cards.map((c) => c.title);

describe("BoardReader", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  it("reads the light list once, then only the mark while nothing changes, at the declared cadence", async () => {
    const b = backend();
    b.world.poll = 2500;
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    expect(titles(w.last())).toEqual(["First"]);
    expect(w.last().board?.free_cards[0].thread_held).toBe(false);

    await vi.advanceTimersByTimeAsync(2500 * 4);

    expect(b.marks()).toBe(5);
    expect(b.asks()).toEqual([0]);
    expect(reader.current.reads).toBe(1);
    w.stop();
  });

  it("after a write asks only for what changed since the copy, and after a delete takes the card off", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    // Cards are listed in id order, as the desktop lists them.
    b.write("m", "Second card");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["First", "Second card"]);
    b.write("k", "First, retitled");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["First, retitled", "Second card"]);
    b.remove("m");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["First, retitled"]);

    expect(b.asks()).toEqual([0, 1, 2, 3]);
    expect(w.last().stale).toBe(false);
    w.stop();
  });

  it("a copy that does not match the desktop's digest is never trusted: the board is read whole, said at WARN", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    b.remove("k");
    b.write("j", "Kept");
    // The desktop's answer drops the delete, as a lost change would.
    b.nextAnswer("hylla_kanban_board_since", (args) => ({
      ...b.answer(args.request as KanbanBoardSinceRequest),
      removed: [],
    }));
    await vi.advanceTimersByTimeAsync(POLL);

    expect(titles(w.last())).toEqual(["Kept"]);
    expect(b.asks()).toEqual([0, 1, 0]);
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("does not match the desktop's board"),
    );
    w.stop();
  });

  it("refresh asks even when the mark has not moved, and one asked for during a read runs after it", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_board_since",
      (args) =>
        new Promise((done) => {
          release = () =>
            done(b.answer(args.request as KanbanBoardSinceRequest));
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    reader.refresh();
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.asks()).toEqual([0]);

    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.asks()).toEqual([0, 1]);
    expect(w.last().reads).toBe(2);
    w.stop();
  });

  // A caller that changed the board waits for a read that shows the change;
  // a read already running when it asked may predate it.
  it("refresh settles only once a read begun after it has landed", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_board_since",
      (args) =>
        new Promise((done) => {
          // Answered as the desktop stood when the read began.
          const before = b.answer(args.request as KanbanBoardSinceRequest);
          release = () => done(before);
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.write("k", "After the write");
    let settled: { read: boolean; title?: string } | null = null;
    void reader.refresh().then((read) => {
      settled = { read, title: reader.current.board?.free_cards[0].title };
    });
    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.asks()).toEqual([0, 1]);
    expect(settled).toEqual({ read: true, title: "After the write" });
    w.stop();
  });

  it("refresh settles false when its read fails", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    b.failOnce("hylla_kanban_board_since", "busy");
    expect(await reader.refresh()).toBe(false);
    expect(await reader.refresh()).toBe(true);
  });

  it("two watchers share one poll at the faster cadence, and read() costs no ask", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const page = watching(reader, POLL);
    const notices = watching(reader, POLL * 5);
    await vi.advanceTimersByTimeAsync(POLL * 5);

    expect(b.asks()).toEqual([0]);
    expect(notices.last().board).toBe(page.last().board);
    expect(await reader.read()).toBe(page.last().board);
    expect(b.asks()).toEqual([0]);

    page.stop();
    const before = b.marks();
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(b.marks()).toBe(before);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.marks()).toBe(before + 1);
    notices.stop();
  });

  // The board page takes the reader's state as it renders and watches once it
  // has drawn; the notices' read() can land in between, with no one watching.
  it("a watcher that comes after a read is told that board at once, with the mark unmoved", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    expect(reader.current.board).toBeNull();
    await reader.read();

    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    expect(b.asks()).toEqual([0]);
    expect(titles(w.last())).toEqual(["First"]);
    w.stop();
  });

  it("a failed read keeps the board, says why and counts a miss; a link drop is no miss", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    b.failOnce("hylla_kanban_board_mark", "work.db is locked");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().error, w.last().misses, titles(w.last())]).toEqual([
      "work.db is locked",
      1,
      ["First"],
    ]);

    b.failOnce(
      "hylla_kanban_board_mark",
      new RemoteNotConnected("hylla_kanban_board_mark"),
    );
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().misses).toBe(1);

    b.write("k", "Lost once");
    b.failOnce("hylla_kanban_board_since", "busy");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().error, titles(w.last())]).toEqual(["busy", ["First"]]);
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().error, titles(w.last())]).toEqual([null, ["Lost once"]]);
    w.stop();
  });

  it("a card held open has its whole thread read, read again when it changes, and let go after", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];
    expect([shown()?.thread_held, shown()?.comments[0].body]).toEqual([
      true,
      "the words of First",
    ]);
    expect(b.cardReads()).toBe(1);

    await vi.advanceTimersByTimeAsync(POLL * 2);
    expect(b.cardReads()).toBe(1);
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([shown()?.title, shown()?.comments[0].body]).toEqual([
      "Changed",
      "the words of Changed",
    ]);
    expect(b.cardReads()).toBe(2);

    letGo();
    b.write("k", "Again");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([b.cardReads(), shown()?.thread_held]).toEqual([2, false]);
    w.stop();
  });

  it.each([
    false,
    true,
  ])("publishes a thread receipt only after the full read, with empty comments %s", async (empty) => {
    const b = backend();
    if (empty) {
      const card = b.world.cards.get(ID("k"));
      if (!card) throw new Error("missing fixture card");
      b.world.cards.set(ID("k"), { ...card, comments: [] });
    }
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve({
              card: null,
              free_card: { ...b.world.cards.get(ID("k")), thread_held: true },
            });
        }),
    );
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    release();
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    w.stop();
  });

  it.each([
    "failure",
    "missing",
    "stale",
  ] as const)("does not publish a thread receipt for a %s full read", async (outcome) => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.nextAnswer("hylla_kanban_card", () => {
      if (outcome === "failure") throw new Error("thread unavailable");
      const card = b.world.cards.get(ID("k"));
      return {
        card: null,
        free_card:
          outcome === "missing"
            ? null
            : {
                ...card,
                version: "older-version",
                thread_held: true,
              },
      };
    });
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    if (outcome === "stale") {
      expect(w.last().board?.free_cards[0].thread_stale).toBe(true);
    }
    release();
    w.stop();
  });

  it("a completed hold must read again after its card changed while closed", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const before = w.last().threadReads.get(ID("k"));
    expect(before).toBeGreaterThan(0);
    first();
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    b.change("k", { title: "Changed while closed" });
    await vi.advanceTimersByTimeAsync(POLL);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve({
              card: null,
              free_card: { ...b.world.cards.get(ID("k")), thread_held: true },
            });
        }),
    );
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(before ?? 0);
    second();
    w.stop();
  });

  it("a reopened hold stays unread when a pending prior-open response lands first", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const lands: (() => void)[] = [];
    for (let n = 0; n < 2; n += 1) {
      b.nextAnswer(
        "hylla_kanban_card",
        () =>
          new Promise((resolve) => {
            const card = b.world.cards.get(ID("k"));
            lands.push(() =>
              resolve({
                card: null,
                free_card: { ...card, thread_held: true },
              }),
            );
          }),
      );
    }
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    first();
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(lands).toHaveLength(2);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    lands[0]();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    lands[1]();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    second();
    w.stop();
  });

  it("each new holder waits for a new receipt even when another view holds a complete thread", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const before = w.last().threadReads.get(ID("k"));
    expect(before).toBeGreaterThan(0);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve({
              card: null,
              free_card: { ...b.world.cards.get(ID("k")), thread_held: true },
            });
        }),
    );
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBe(before);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(before ?? 0);
    second();
    first();
    w.stop();
  });

  it("a released pending read cannot publish into a reopened hold", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      () =>
        new Promise((resolve) => {
          const old = b.world.cards.get(ID("k"));
          land = () =>
            resolve({
              card: null,
              free_card: { ...old, title: "Old held reply", thread_held: true },
            });
        }),
    );
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    release();
    const reopened = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].title).toBe("First");
    reopened();
    w.stop();
  });

  it("keeps the earlier thread with newer card fields at the same card version", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const held = w.last().board?.free_cards[0];
    if (!held) throw new Error("missing held fixture card");
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve({
              card: null,
              free_card: {
                ...b.world.cards.get(ID("k")),
                thread_held: true,
                comments: [
                  {
                    id: `${ID("k")}/new-comment`,
                    author: "orchestrator",
                    body: "the newly read thread",
                  },
                ],
              },
            });
        }),
    );
    const old = b.world.cards.get(ID("k"));
    if (!old) throw new Error("missing fixture card");
    b.write("k", "After new comment");
    const changed = b.world.cards.get(ID("k"));
    if (!changed) throw new Error("missing changed fixture card");
    b.world.cards.set(ID("k"), {
      ...changed,
      column: "doing",
      version: old.version,
    });
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "After new comment",
      column: "doing",
      version: old.version,
      touched_seq: changed.touched_seq,
      thread_held: true,
      questions: held.questions,
      comments: held.comments,
      thread_stale: true,
    });
    expect(b.cardReads()).toBe(2);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "After new comment",
      column: "doing",
      comments: [{ body: "the newly read thread" }],
      thread_held: true,
    });
    expect(w.last().board?.free_cards[0]).not.toHaveProperty(
      "thread_stale",
      true,
    );
    release();
    w.stop();
  });

  it("lays a held card's history beside its thread, and keeps the one read before while its new read is on the way", async () => {
    const b = backend();
    const moved = {
      id: `${ID("k")}/moved`,
      kind: "board_change" as const,
      change: { action: "moved", from: "todo", to: "doing" },
      author: "orchestrator",
      body: "Moved from todo to doing.",
    };
    b.nextAnswer("hylla_kanban_card", () => ({
      card: null,
      free_card: {
        ...b.world.cards.get(ID("k")),
        thread_held: true,
        history: [moved],
      },
    }));
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].history).toEqual([moved]);
    // The light list carries no history; the next whole read is held back,
    // so the card is shown from the light list with the earlier read laid in.
    b.nextAnswer("hylla_kanban_card", () => new Promise(() => {}));
    b.write("k", "After a move");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "After a move",
      thread_stale: true,
      history: [moved],
    });
    release();
    w.stop();
  });

  it.each([
    "whole",
    "light",
  ] as const)("a matching version can use a whole thread when the %s read has no touched seq", async (missing) => {
    const b = backend();
    if (missing === "light") {
      const c = b.world.cards.get(ID("k"));
      if (!c) throw new Error("missing fixture card");
      const { touched_seq: _seq, ...withoutSeq } = c;
      b.world.cards.set(ID("k"), withoutSeq);
      b.nextAnswer("hylla_kanban_board_since", (args) => ({
        ...b.answer(args.request as KanbanBoardSinceRequest),
        free_cards: [...b.world.cards.values()],
      }));
    }
    b.nextAnswer("hylla_kanban_card", () => {
      const c = b.world.cards.get(ID("k"));
      if (!c) throw new Error("missing fixture card");
      const { touched_seq: _seq, ...withoutSeq } = c;
      return {
        card: null,
        free_card: {
          ...(missing === "whole" ? withoutSeq : { ...c, touched_seq: 1 }),
          thread_held: true,
          comments: [
            {
              id: `${ID("k")}/c`,
              author: "orchestrator",
              body: "whole thread",
            },
          ],
        },
      };
    });
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.cardReads()).toBe(1);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      thread_held: true,
      comments: [{ body: "whole thread" }],
    });
    expect(w.last().board?.free_cards[0].thread_stale).not.toBe(true);
    release();
    w.stop();
  });

  it("a different content version keeps new light fields even when both touched seqs match", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const old = b.world.cards.get(ID("k"));
    if (!old) throw new Error("missing fixture card");
    b.world.cards.set(ID("k"), {
      ...old,
      version: "v-new",
      title: "New light title",
    });
    b.world.mark = "version-only-change";
    b.nextAnswer("hylla_kanban_board_since", (args) => ({
      ...b.answer(args.request as KanbanBoardSinceRequest),
      free_cards: [...b.world.cards.values()],
    }));
    b.nextAnswer("hylla_kanban_card", () => ({
      card: null,
      free_card: { ...old, thread_held: true },
    }));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "New light title",
      version: "v-new",
      touched_seq: old.touched_seq,
      thread_held: true,
      thread_stale: true,
    });
    release();
    w.stop();
  });

  it("retries a failed held thread when only another card changes", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    b.failOnce("hylla_kanban_card", "transport unavailable");
    b.write("k", "Changed after answer");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    expect(
      w.last().board?.free_cards.find((c) => c.id === ID("k"))?.thread_stale,
    ).toBe(true);
    b.write("other", "Another card changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(3);
    expect(
      w.last().board?.free_cards.find((c) => c.id === ID("k"))?.comments[0]
        .body,
    ).toBe("the words of Changed after answer");
    release();
    w.stop();
  });

  it("a recovered held thread makes no further reads on unchanged polls", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    b.failOnce("hylla_kanban_card", "transport unavailable");
    b.write("k", "Changed after answer");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(3);
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of Changed after answer",
    );
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(b.cardReads()).toBe(3);
    release();
    w.stop();
  });

  it("retries a failed changed thread even when the next poll's mark is unchanged", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    b.failOnce("hylla_kanban_card", "transport unavailable");
    b.write("k", "Changed after answer");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of Changed after answer",
    );
    expect(b.cardReads()).toBe(3);
    release();
    w.stop();
  });

  // A card's whole read is on its way while the light list already holds a
  // newer version: the newer card shows, never the older whole one laid over
  // it (an older version and parent shown would send the next change from
  // that older version, and the desktop would refuse it).
  it("a card held open never shows an older whole read over a newer light card", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];
    expect([shown()?.version, shown()?.thread_held]).toEqual(["v1", true]);

    let land: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      (args) =>
        new Promise((resolve) => {
          land = () => {
            const card = b.world.cards.get(String(args.cardId));
            resolve({ card: null, free_card: { ...card, thread_held: true } });
          };
        }),
    );
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([shown()?.title, shown()?.version]).toEqual(["Changed", "v2"]);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect([shown()?.title, shown()?.version, shown()?.thread_held]).toEqual([
      "Changed",
      "v2",
      true,
    ]);
    letGo();
    w.stop();
  });

  // While the changed card's whole read is on its way, the card shows its
  // newer version over the thread read before, never "loading": a thread
  // that drops out and comes back is drawn anew, and an answer the person
  // has just given folds away under them.
  it("a card held open keeps the thread read before until its changed card's whole read lands", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];

    let land: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_card",
      (args) =>
        new Promise((resolve) => {
          land = () => {
            const card = b.world.cards.get(String(args.cardId));
            resolve({
              card: null,
              free_card: {
                ...card,
                thread_held: true,
                comments: card?.comments.map((c) => ({
                  ...c,
                  body: `the words of ${card.title}`,
                })),
              },
            });
          };
        }),
    );
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([
      shown()?.title,
      shown()?.version,
      shown()?.thread_held,
      shown()?.comments[0].body,
    ]).toEqual(["Changed", "v2", true, "the words of First"]);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect([
      shown()?.title,
      shown()?.version,
      shown()?.thread_held,
      shown()?.comments[0].body,
    ]).toEqual(["Changed", "v2", true, "the words of Changed"]);
    letGo();
    w.stop();
  });

  it("a card held open is read again beside a slow read, and the older answer landing after the newest is dropped", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];
    // The read for the second version is slow; the third runs beside it.
    let land: () => void = () => {};
    b.nextAnswer("hylla_kanban_card", () => {
      const card = b.world.cards.get(ID("k"));
      return new Promise((resolve) => {
        land = () =>
          resolve({
            card: null,
            free_card: {
              ...card,
              thread_held: true,
              comments: card?.comments.map((c) => ({
                ...c,
                body: "old words",
              })),
            },
          });
      });
    });
    b.write("k", "Second");
    await vi.advanceTimersByTimeAsync(POLL);
    b.write("k", "Third");
    await vi.advanceTimersByTimeAsync(POLL);
    const newest = () => [
      shown()?.title,
      shown()?.version,
      shown()?.comments[0].body,
      b.cardReads(),
      w.last().threadReads.has(ID("k")),
    ];
    expect(newest()).toEqual(["Third", "v3", "the words of Third", 3, true]);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(newest()).toEqual(["Third", "v3", "the words of Third", 3, true]);
    letGo();
    w.stop();
  });

  // The desktop shows a decision its settings hold before the card's own row
  // has it: the card comes back decided at the same seq. The card held open
  // is read whole again, or its thread would still show the ask.
  it("a card held open is read again when it reads differently at the same seq", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.cardReads()).toBe(1);

    const card = b.world.cards.get(ID("k"));
    if (card === undefined) throw new Error("no card");
    b.world.cards.set(ID("k"), {
      ...card,
      column: "done",
      body: "Approved: 1 change applied.",
    });
    // No write: the settings' decision mark moved, not the seq.
    b.world.mark = `${b.world.at}:decided`;
    b.nextAnswer("hylla_kanban_board_since", (args) => ({
      ...b.answer(args.request as KanbanBoardSinceRequest),
      free_cards: [...b.world.cards.values()],
    }));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    const shown = w.last().board?.free_cards[0];
    expect([shown?.column, shown?.body, shown?.thread_held]).toEqual([
      "done",
      "Approved: 1 change applied.",
      true,
    ]);

    // Read again unchanged: not read whole again.
    b.world.mark = `${b.world.at}:decided:again`;
    b.nextAnswer("hylla_kanban_board_since", (args) => ({
      ...b.answer(args.request as KanbanBoardSinceRequest),
      free_cards: [...b.world.cards.values()],
    }));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    letGo();
    w.stop();
  });

  it("a saved copy shows at once, marked stale, until it matches the desktop; then it is saved again", async () => {
    const b = backend();
    // Saved at write 1; the desktop moved on while this device was away.
    const saved: BoardCopy = applyChanges(null, {
      ...b.answer({ since: 0 }),
      free_cards: [light("k", "Saved title", 1)],
    });
    b.write("k", "First");
    const saves: string[][] = [];
    const store: BoardCopyStore = {
      load: async () => ({ copy: saved, savedAt: "2026-10-12T08:00:00Z" }),
      save: async (copy) => {
        saves.push(Object.values(copy.free).map((c) => c.title));
      },
    };
    b.failOnce("hylla_board_sync_settings", new RemoteNotConnected("x"));
    b.failOnce("hylla_kanban_board_mark", new RemoteNotConnected("x"));
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect([titles(w.last()), w.last().stale, w.last().savedAt]).toEqual([
      ["Saved title"],
      true,
      "2026-10-12T08:00:00Z",
    ]);
    expect(w.last().error).not.toBeNull();

    // The link comes back: what changed is read at once.
    setLinkStatus("live");
    await vi.advanceTimersByTimeAsync(0);
    expect([titles(w.last()), w.last().stale]).toEqual([["First"], false]);
    expect(saves).toEqual([["First"]]);
    setLinkStatus("connecting");
    w.stop();
  });

  it("a link lost after the board matched marks it stale, until it matches again", async () => {
    const b = backend();
    setLinkStatus("live");
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(false);

    setLinkStatus("lost");
    expect([w.last().stale, titles(w.last())]).toEqual([true, ["First"]]);
    b.failOnce("hylla_kanban_board_mark", new RemoteNotConnected("x"));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().stale).toBe(true);

    b.write("k", "Changed while away");
    setLinkStatus("live");
    await vi.advanceTimersByTimeAsync(0);
    expect([w.last().stale, titles(w.last())]).toEqual([
      false,
      ["Changed while away"],
    ]);
    setLinkStatus("connecting");
    w.stop();
  });

  it("a read that fails after the board matched marks it stale, until a read matches again", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(false);

    b.write("k", "Changed");
    b.failOnce("hylla_kanban_board_since", "busy");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([
      w.last().stale,
      titles(w.last()),
      w.last().error,
      w.last().misses,
    ]).toEqual([true, ["First"], "busy", 1]);

    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().stale, titles(w.last()), w.last().error]).toEqual([
      false,
      ["Changed"],
      null,
    ]);
    w.stop();
  });

  it("a failed mark read marks the board stale, and the next unmoved mark still reads it to match", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    b.failOnce("hylla_kanban_board_mark", "work.db is locked");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().stale, titles(w.last()), w.last().misses]).toEqual([
      true,
      ["First"],
      1,
    ]);

    // The mark has not moved, yet a stale board is never taken as matched.
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().stale, w.last().error]).toEqual([false, null]);
    expect(b.asks()).toEqual([0, 1]);
    w.stop();
  });

  it("a read that fails on the link marks the board stale and counts no miss", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    b.write("k", "Changed");
    b.failOnce(
      "hylla_kanban_board_since",
      new RemoteNotConnected("hylla_kanban_board_since"),
    );
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().stale, titles(w.last()), w.last().misses]).toEqual([
      true,
      ["First"],
      0,
    ]);
    expect(w.last().error).not.toBeNull();

    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().stale, titles(w.last())]).toEqual([false, ["Changed"]]);
    w.stop();
  });

  it("a store that refuses says why on the board, until a save lands", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    let refuse = true;
    const store: BoardCopyStore = {
      load: async () => {
        throw new Error("This phone keeps no board while away: unreadable");
      },
      save: async () => {
        if (refuse) throw new Error("disk full");
      },
    };
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().keepProblem).toBe("disk full");
    expect(titles(w.last())).toEqual(["First"]);

    refuse = false;
    b.write("k", "Saved now");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().keepProblem).toBeNull();
    w.stop();
  });

  // Card phone-board-redraws-everything-slow-2026-11-12: the phone wrote its
  // whole copy to its store after every read, about once a second on a busy
  // board. It keeps the first match, then the newest once the board is quiet
  // or the app is put away.
  it("a busy board is kept once it goes quiet, not after every read", async () => {
    const b = backend();
    const saves: string[][] = [];
    const store: BoardCopyStore = {
      load: async () => null,
      save: async (copy) => {
        saves.push(Object.values(copy.free).map((c) => c.title));
      },
    };
    setLinkStatus("live");
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(saves).toEqual([["First"]]);

    for (const title of ["Two", "Three", "Four", "Five"]) {
      b.write("k", title);
      await vi.advanceTimersByTimeAsync(POLL);
      expect(titles(w.last())).toEqual([title]);
    }
    expect(saves).toEqual([["First"]]);

    // A read that finds nothing new: the newest copy is kept, once.
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(saves).toEqual([["First"], ["Five"]]);
    setLinkStatus("connecting");
    w.stop();
  });

  it("a copy not yet kept is kept when the app is put away", async () => {
    const b = backend();
    const saves: string[][] = [];
    const store: BoardCopyStore = {
      load: async () => null,
      save: async (copy) => {
        saves.push(Object.values(copy.free).map((c) => c.title));
      },
    };
    setLinkStatus("live");
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(saves).toEqual([["First"]]);

    const hidden = vi
      .spyOn(document, "visibilityState", "get")
      .mockReturnValue("hidden");
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(saves).toEqual([["First"], ["Changed"]]);
    hidden.mockRestore();
    setLinkStatus("connecting");
    w.stop();
  });

  it("a desktop that does not answer the changes read says to update it, not only that it is undeclared", async () => {
    const b = backend();
    const refused =
      '"hylla_kanban_board_since" is not declared in Settings > Pairing > What the phone may start';
    b.failOnce("hylla_kanban_board_since", refused);
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().error).toContain("Update Hylla on your computer");
    expect(w.last().error).toContain(refused);
    w.stop();
  });

  it("a copy from another store is answered whole and replaces what was held", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.world.store = "store-2";
    b.world.cards = new Map([[ID("z"), light("z", "Elsewhere", 1)]]);
    b.world.at = 1;
    b.world.mark = "other";
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["Elsewhere"]);
    w.stop();
  });
});

// A board change on a copy that matches the desktop costs one ask for what
// changed since that copy, never a whole read. Every card the change left
// alone stays the same object, so its tile does not draw again.
describe("BoardReader on one ordinary change", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  type Backend = ReturnType<typeof backend>;

  /** One more write to card `key` as `patch` says, at the next write number. */
  const rewrite = (b: Backend, key: string, patch: Partial<KanbanFreeCard>) => {
    const was = b.world.cards.get(ID(key));
    if (was === undefined) throw new Error(`no card ${key}`);
    b.world.at += 1;
    b.world.cards.set(ID(key), { ...was, ...patch });
    b.world.mark = String(b.world.at);
  };

  /**
   * A matched reader of three cards, then `change` on the desktop and one
   * poll. Says what the reader asked for, and the board before and after.
   */
  async function afterOne(
    change: (b: Backend) => void,
    setUp?: (b: Backend) => void,
  ) {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    b.write("m", "Second");
    b.write("n", "Third");
    setUp?.(b);
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(false);
    const board = w.last().board;
    if (board === null) throw new Error("no board read");
    const before = new Map(board.free_cards.map((c) => [c.id, c]));
    const asked = b.asks().length;
    const copyAt = b.world.at;
    change(b);
    await vi.advanceTimersByTimeAsync(POLL);
    const now = w.last().board;
    if (now === null) throw new Error("no board after the change");
    const after = new Map(now.free_cards.map((c) => [c.id, c]));
    w.stop();
    return {
      b,
      before,
      after,
      asks: b.asks().slice(asked),
      copyAt,
      mismatch: warn.mock.calls.some((c) =>
        String(c[0]).includes("does not match the desktop's board"),
      ),
    };
  }

  /** The bound: one ask since the copy, no whole read, the rest untouched. */
  function expectOnlyChanged(
    got: Awaited<ReturnType<typeof afterOne>>,
    changed: string[],
  ) {
    expect(got.mismatch).toBe(false);
    expect(got.asks).toEqual([got.copyAt]);
    expect(got.copyAt).toBeGreaterThan(0);
    expect(got.b.boardReads()).toBe(0);
    for (const [id, card] of got.before) {
      if (changed.includes(id)) continue;
      expect(got.after.get(id), `${id} was drawn again`).toBe(card);
    }
  }

  it("an edit asks only for what changed and keeps every other card", async () => {
    const got = await afterOne((b) => b.change("k", { title: "First, again" }));
    expectOnlyChanged(got, [ID("k")]);
    expect(got.after.get(ID("k"))?.title).toBe("First, again");
  });

  it("a comment asks only for what changed and keeps every other card", async () => {
    const got = await afterOne((b) => {
      const was = b.world.cards.get(ID("k"));
      b.change("k", {
        comments: [
          ...(was?.comments ?? []),
          { id: `${ID("k")}/c2`, author: "developer", body: "" },
        ],
      });
    });
    expectOnlyChanged(got, [ID("k")]);
    expect(got.after.get(ID("k"))?.comments).toHaveLength(2);
  });

  it("a receipt, which moves only the touched number, keeps every other card", async () => {
    const got = await afterOne((b) =>
      rewrite(b, "k", { touched_seq: b.world.at + 1 }),
    );
    expectOnlyChanged(got, [ID("k")]);
  });

  it("a move to another column keeps every other card", async () => {
    const got = await afterOne((b) => b.change("m", { column: "done" }));
    expectOnlyChanged(got, [ID("m")]);
    expect(got.after.get(ID("m"))?.column).toBe("done");
  });

  it("a sub-card added keeps its parent and every other card", async () => {
    const got = await afterOne((b) => {
      b.world.at += 1;
      b.world.cards.set(ID("c"), {
        ...light("c", "Child", b.world.at),
        parent: ID("k"),
      });
      b.world.mark = String(b.world.at);
    });
    expectOnlyChanged(got, []);
    expect(got.after.get(ID("c"))?.parent).toBe(ID("k"));
  });

  it("an archive takes that card off and keeps every other card", async () => {
    const got = await afterOne((b) => b.archive("m"));
    expectOnlyChanged(got, [ID("m")]);
    expect(got.after.has(ID("m"))).toBe(false);
  });

  it("a restore brings that card back and keeps every other card", async () => {
    const got = await afterOne(
      (b) => {
        b.world.shelved.delete(ID("p"));
        b.world.at += 1;
        b.world.cards.set(ID("p"), light("p", "Back", b.world.at));
        b.world.mark = String(b.world.at);
      },
      (b) => {
        b.write("p", "Shelved");
        b.archive("p");
      },
    );
    expectOnlyChanged(got, []);
    expect(got.after.get(ID("p"))?.title).toBe("Back");
  });

  it("a delete takes that card off and keeps every other card", async () => {
    const got = await afterOne((b) => b.remove("n"));
    expectOnlyChanged(got, [ID("n")]);
    expect(got.after.has(ID("n"))).toBe(false);
  });

  it("a card held open that the change left alone is not read again, and stays the same object", async () => {
    const b = backend();
    b.write("m", "Second");
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const open = () => w.last().board?.free_cards.find((c) => c.id === ID("k"));
    expect(open()?.thread_held).toBe(true);
    const held = open();
    const reads = b.cardReads();

    b.change("m", { title: "Second, again" });
    await vi.advanceTimersByTimeAsync(POLL);

    expect(b.cardReads()).toBe(reads);
    expect(open(), "the open card was drawn again").toBe(held);
    release();
    w.stop();
  });
});

describe("BoardReader keeps closed threads", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  const QUESTION: KanbanQuestion = {
    id: `${ID("k")}/q`,
    author: "orchestrator",
    title: "Ship it?",
    body: "",
    caused_by: null,
    answers: [],
  };

  /** A reader that read card k whole once, and closed it again. */
  async function closedOnce(setUp?: (b: ReturnType<typeof backend>) => void) {
    const b = backend();
    setUp?.(b);
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    first();
    const shown = () =>
      w.last().board?.free_cards.find((c) => c.id === ID("k"));
    expect(shown()?.thread_held).toBe(false);
    return { b, reader, w, shown };
  }

  /** The board answers with every card, for a change made with no write. */
  const sendsAll = (b: ReturnType<typeof backend>) =>
    b.nextAnswer("hylla_kanban_board_since", (args) => ({
      ...b.answer(args.request as KanbanBoardSinceRequest),
      free_cards: [...b.world.cards.values()],
    }));

  it("a card opened again with nothing changed shows its thread at once, with no second read", async () => {
    const { b, reader, w, shown } = await closedOnce();
    await vi.advanceTimersByTimeAsync(POLL);
    const after = w.last().threadReadSequence;

    const again = reader.hold(ID("k"));

    expect(shown()).toMatchObject({
      thread_held: true,
      comments: [{ body: "the words of First" }],
    });
    expect(shown()?.thread_stale).not.toBe(true);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(after);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.cardReads()).toBe(1);
    again();
    w.stop();
  });

  const cur = (b: ReturnType<typeof backend>) => {
    const c = b.world.cards.get(ID("k"));
    if (c === undefined) throw new Error("no card k");
    return c;
  };
  it.each<[string, (b: ReturnType<typeof backend>) => Partial<KanbanFreeCard>]>(
    [
      [
        "a new comment",
        (b) => ({
          comments: [
            ...cur(b).comments,
            { id: `${ID("k")}/c2`, author: "developer", body: "" },
          ],
        }),
      ],
      [
        "an answer",
        () => ({
          questions: [
            {
              ...QUESTION,
              answers: [{ id: `${ID("k")}/a`, author: "developer", body: "" }],
            },
          ],
        }),
      ],
      [
        "an edit",
        () => ({ title: "Edited", body: "New words", version: "v9" }),
      ],
      ["a move", () => ({ column: "done", version: "v9" })],
      // A receipt changes nothing in the words, yet bumps the card's touched
      // number: a spare read, never a missed change.
      [
        "a receipt",
        (b) => ({
          comments: cur(b).comments.map((c) => ({
            ...c,
            receipts: [
              {
                to: "orch",
                stage: "received" as const,
                at: "2026-11-12T08:00:00Z",
              },
            ],
          })),
        }),
      ],
    ],
  )("a card changed while closed by %s is read again on open, its kept thread shown as updating until then", async (_, patch) => {
    const { b, reader, w, shown } = await closedOnce((b) =>
      b.world.cards.set(ID("k"), { ...cur(b), questions: [QUESTION] }),
    );
    b.change("k", patch(b));
    await vi.advanceTimersByTimeAsync(POLL);
    const land = b.slowRead();

    const again = reader.hold(ID("k"));

    expect(shown()).toMatchObject({
      thread_held: true,
      thread_stale: true,
      comments: [{ body: "the words of First" }],
    });
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    expect(b.cardReads()).toBe(2);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(shown()).toEqual({
      ...b.wholeRead(ID("k")).free_card,
      position: null,
    });
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    again();
    w.stop();
  });

  it("a card that reads differently at the same touched number is read again on open", async () => {
    const { b, reader, w, shown } = await closedOnce();
    b.world.cards.set(ID("k"), {
      ...cur(b),
      column: "done",
      body: "Approved.",
    });
    b.world.mark = `${b.world.at}:decided`;
    sendsAll(b);
    await vi.advanceTimersByTimeAsync(POLL);

    const again = reader.hold(ID("k"));

    expect(shown()?.thread_stale).toBe(true);
    expect(b.cardReads()).toBe(2);
    await vi.advanceTimersByTimeAsync(0);
    expect(shown()).toEqual({
      ...b.wholeRead(ID("k")).free_card,
      position: null,
    });
    again();
    w.stop();
  });

  // The board lists fewer entries than the kept thread only while the card
  // is being deleted: the kept thread would show what is gone.
  it("a kept thread with an entry the board no longer lists is not shown", async () => {
    const { b, reader, w, shown } = await closedOnce();
    b.change("k", { comments: [] });
    await vi.advanceTimersByTimeAsync(POLL);

    const again = reader.hold(ID("k"));

    expect(shown()?.thread_held).toBe(false);
    expect(b.cardReads()).toBe(2);
    await vi.advanceTimersByTimeAsync(0);
    expect(shown()).toMatchObject({ thread_held: true, comments: [] });
    again();
    w.stop();
  });

  it("a change the board has not polled yet is read on the next poll while open", async () => {
    const { b, reader, w, shown } = await closedOnce();
    b.change("k", { title: "Not polled yet" });
    const again = reader.hold(ID("k"));
    expect(b.cardReads()).toBe(1);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    expect(shown()?.comments[0].body).toBe("the words of Not polled yet");
    again();
    w.stop();
  });

  it("a thread closed while its re-read is on its way is never kept as final", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () =>
      w.last().board?.free_cards.find((c) => c.id === ID("k"));
    // A decision at the same seq: read again, while the card shows the
    // thread read before.
    const land = b.slowRead();
    b.world.cards.set(ID("k"), { ...cur(b), column: "done" });
    b.world.mark = `${b.world.at}:decided`;
    sendsAll(b);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    first();
    land();
    await vi.advanceTimersByTimeAsync(0);

    const again = reader.hold(ID("k"));

    expect(shown()?.thread_stale).toBe(true);
    expect(b.cardReads()).toBe(3);
    await vi.advanceTimersByTimeAsync(0);
    expect(shown()?.column).toBe("done");
    expect(shown()?.thread_stale).not.toBe(true);
    again();
    w.stop();
  });

  it.each([
    "deleted",
    "archived",
  ] as const)("a %s card's kept thread is dropped", async (how) => {
    const { b, reader, w, shown } = await closedOnce();
    const card = cur(b);
    if (how === "deleted") b.remove("k");
    else b.archive("k");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(shown()).toBeUndefined();
    // Back on the board just as it was: only a fresh read shows its thread.
    b.world.cards.set(ID("k"), card);
    b.world.gone.clear();
    b.world.shelved.clear();
    b.world.at += 1;
    b.world.mark = String(b.world.at);
    sendsAll(b);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(shown()?.thread_held).toBe(false);

    const again = reader.hold(ID("k"));

    expect(shown()?.thread_held).toBe(false);
    expect(b.cardReads()).toBe(2);
    again();
    w.stop();
  });

  it("a failed re-read keeps the kept thread shown as updating, and reads again on the next poll", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const { b, reader, w, shown } = await closedOnce();
    b.change("k", { title: "Changed while closed" });
    await vi.advanceTimersByTimeAsync(POLL);
    b.failOnce("hylla_kanban_card", "transport unavailable");

    const again = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);

    expect(shown()).toMatchObject({
      title: "Changed while closed",
      thread_held: true,
      thread_stale: true,
      comments: [{ body: "the words of First" }],
    });
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(3);
    expect(shown()?.comments[0].body).toBe("the words of Changed while closed");
    expect(shown()?.thread_stale).not.toBe(true);
    again();
    w.stop();
  });

  it("a board shown stale, with the link lost, never shows a kept thread as final", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    setLinkStatus("live");
    const { b, reader, w, shown } = await closedOnce();
    setLinkStatus("lost");
    expect(w.last().stale).toBe(true);
    b.failOnce("hylla_kanban_card", new RemoteNotConnected("x"));

    const again = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);

    expect(shown()).toMatchObject({ thread_held: true, thread_stale: true });
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    setLinkStatus("live");
    await vi.advanceTimersByTimeAsync(0);
    expect(shown()?.thread_stale).not.toBe(true);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    setLinkStatus("connecting");
    again();
    w.stop();
  });

  it("a board from another store clears what is kept", async () => {
    const { b, reader, w, shown } = await closedOnce();
    b.world.store = "store-2";
    b.world.mark = "other";
    await vi.advanceTimersByTimeAsync(POLL);

    const again = reader.hold(ID("k"));

    expect(shown()?.thread_held).toBe(false);
    expect(b.cardReads()).toBe(2);
    again();
    w.stop();
  });

  it("forgetting what is kept, as a sign-out does, reads the thread again on open", async () => {
    const { b, reader, w, shown } = await closedOnce();
    reader.forgetKept();

    const again = reader.hold(ID("k"));

    expect(shown()?.thread_held).toBe(false);
    expect(b.cardReads()).toBe(2);
    again();
    w.stop();
  });

  it("pointing the app's reader at another store forgets what the old one kept", () => {
    const old = sharedBoardReader();
    const forget = vi.spyOn(old, "forgetKept");
    keepBoardCopiesIn({ load: async () => null, save: async () => {} });
    expect(forget).toHaveBeenCalledTimes(1);
    keepBoardCopiesIn(null);
  });

  /** No app reader left from an earlier test, and no store set. */
  function freshAppReader() {
    keepBoardCopiesIn({ load: async () => null, save: async () => {} });
    keepBoardCopiesIn(null);
  }

  /** A store in memory, counting its saves. */
  function memoryStore() {
    let saved: { copy: BoardCopy; savedAt: string } | null = null;
    const store = {
      saves: 0,
      load: async () => saved,
      save: async (copy: BoardCopy, savedAt: string) => {
        store.saves += 1;
        saved = { copy, savedAt };
      },
    };
    return store;
  }

  /**
   * The app's reader with card k closed (its thread kept) and card j held
   * open (its thread laid in), as a phone signed in to a computer has.
   */
  async function signedIn() {
    const b = backend();
    b.world.cards.set(ID("j"), light("j", "Second", 1));
    const reader = sharedBoardReader();
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    first();
    const held = reader.hold(ID("j"));
    await vi.advanceTimersByTimeAsync(0);
    const card = (s: BoardReadState, key: string) =>
      s.board?.free_cards.find((c) => c.id === ID(key));
    expect(card(reader.current, "j")?.thread_held).toBe(true);
    expect(b.cardReads()).toBe(2);
    return { b, reader, w, held, card };
  }

  describe.each<[string, () => ReturnType<typeof memoryStore> | null]>([
    ["with no store set", () => null],
    ["with a store set", memoryStore],
  ])("a pairing's end, %s", (_, storeOf) => {
    beforeEach(freshAppReader);
    afterEach(() => {
      keepBoardCopiesIn(null);
    });

    it("leaves the old reader holding no board, no held thread and no kept thread", async () => {
      const store = storeOf();
      keepBoardCopiesIn(store);
      const { b, reader, w, held, card } = await signedIn();
      const savesBefore = store?.saves ?? 0;

      endPairing();

      expect(reader.current.board).toBeNull();
      expect(w.last().board).toBeNull();
      // Nothing the old reader does after shows its board again or reads it.
      held();
      const again = reader.hold(ID("k"));
      await vi.advanceTimersByTimeAsync(POLL * 3);
      expect(w.last().board).toBeNull();
      expect(reader.current.board).toBeNull();
      expect(card(reader.current, "k")).toBeUndefined();
      expect(b.cardReads()).toBe(2);
      again();
      w.stop();
      // Nor is the signed-out computer's board saved again on this phone.
      expect(store?.saves ?? 0).toBe(savesBefore);
    });

    it("lets a new pairing start as a first start, reading the thread again", async () => {
      const store = storeOf();
      keepBoardCopiesIn(store);
      const { b, reader, w, held } = await signedIn();
      held();
      w.stop();

      endPairing();
      // The same computer paired again: the same card at the same change.
      const fresh = sharedBoardReader();
      expect(fresh).not.toBe(reader);
      const w2 = watching(fresh, POLL);
      expect(w2.last().board).toBeNull();
      await vi.advanceTimersByTimeAsync(0);
      const shown = () =>
        w2.last().board?.free_cards.find((c) => c.id === ID("k"));
      expect(shown()?.thread_held).toBe(false);

      const again = fresh.hold(ID("k"));

      expect(shown()?.thread_held).toBe(false);
      expect(b.cardReads()).toBe(3);
      await vi.advanceTimersByTimeAsync(0);
      expect(shown()).toMatchObject({
        thread_held: true,
        comments: [{ body: "the words of First" }],
      });
      again();
      w2.stop();
    });

    it("drops a read on its way, so it never lands in the old reader", async () => {
      keepBoardCopiesIn(storeOf());
      const { b, reader, w, held } = await signedIn();
      b.write("m", "Third");
      await vi.advanceTimersByTimeAsync(POLL);
      const land = b.slowRead();
      const open = reader.hold(ID("m"));
      expect(b.cardReads()).toBe(3);
      b.change("j", { title: "Changed" });
      let answer = (_: unknown) => {};
      b.nextAnswer(
        "hylla_kanban_board_since",
        (args) =>
          new Promise((resolve) => {
            answer = () =>
              resolve(b.answer(args.request as KanbanBoardSinceRequest));
          }),
      );
      await vi.advanceTimersByTimeAsync(POLL);

      endPairing();
      land();
      answer(null);
      await vi.advanceTimersByTimeAsync(0);

      expect(reader.current.board).toBeNull();
      expect(w.last().board).toBeNull();
      open();
      held();
      w.stop();
    });
  });

  it("a pairing's end with nothing held is harmless", async () => {
    freshAppReader();
    endPairing();
    const untouched = sharedBoardReader();
    endPairing();
    expect(untouched.current.board).toBeNull();

    const b = backend();
    const reader = sharedBoardReader();
    expect(reader).not.toBe(untouched);
    const read = reader.read();
    await vi.advanceTimersByTimeAsync(0);
    const board = await read;
    expect(board.free_cards.map((c) => c.title)).toEqual(["First"]);
    expect(b.cardReads()).toBe(0);
  });

  it(`keeps at most ${KEPT_THREADS_MAX} closed threads, dropping the least recently opened`, async () => {
    const b = backend();
    const keys = Array.from({ length: KEPT_THREADS_MAX }, (_, i) => `k${i}`);
    for (const key of keys)
      b.world.cards.set(ID(key), light(key, `Card ${key}`, 1));
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const openAndClose = async (key: string) => {
      const letGo = reader.hold(ID(key));
      await vi.advanceTimersByTimeAsync(0);
      letGo();
    };
    // k, then all but the last of the others: a full keep.
    for (const key of ["k", ...keys.slice(0, -1)]) await openAndClose(key);
    expect(b.cardReads()).toBe(KEPT_THREADS_MAX);
    // Opening k again makes k0 the least recently opened.
    await openAndClose("k");
    expect(b.cardReads()).toBe(KEPT_THREADS_MAX);
    await openAndClose(keys[KEPT_THREADS_MAX - 1]);
    expect(b.cardReads()).toBe(KEPT_THREADS_MAX + 1);

    await openAndClose("k");
    await openAndClose(keys[1]);
    expect(b.cardReads()).toBe(KEPT_THREADS_MAX + 1);
    await openAndClose(keys[0]);
    expect(b.cardReads()).toBe(KEPT_THREADS_MAX + 2);
    w.stop();
  });
});

/**
 * A card's history is apart from its thread whatever the age of the copy
 * saved on the device or of the desktop that sent it: only the thread counts.
 */
describe("BoardReader keeps a card's history apart", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  const COMMENT = `${ID("k")}/c`;
  const MOVE = `${ID("k")}/moved`;
  const moveLine = (body: string): KanbanEntry => ({
    id: MOVE,
    kind: "board_change",
    change: { action: "moved", from: "todo", to: "doing" },
    author: "orchestrator",
    body,
  });
  /** Card k as a desktop that keeps the history apart reads it whole. */
  const wholeK = (b: ReturnType<typeof backend>) => ({
    card: null,
    free_card: {
      ...b.wholeRead(ID("k")).free_card,
      history: [moveLine("Moved from todo to doing.")],
    },
  });
  const cardK = (s: BoardReadState) =>
    s.board?.free_cards.find((c) => c.id === ID("k"));

  it("a copy saved with a move among a card's comments shows the move in its history, counted nowhere, and the card opens", async () => {
    const b = backend();
    // Saved before the history was kept apart; the card has not changed
    // since, so the desktop sends it again in none of its answers.
    const saved: BoardCopy = applyChanges(null, {
      ...b.answer({ since: 0 }),
      free_cards: [
        {
          ...light("k", "First", 1),
          comments: [
            { id: COMMENT, author: "orchestrator", body: "" },
            moveLine(""),
          ],
        },
      ],
    });
    const store: BoardCopyStore = {
      load: async () => ({ copy: saved, savedAt: "2026-10-12T08:00:00Z" }),
      save: async () => {},
    };
    b.nextAnswer("hylla_kanban_card", () => wholeK(b));
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(false);
    const listed = cardK(w.last());
    if (listed === undefined) throw new Error("card k is not shown");
    expect(listed.comments.map((c) => c.id)).toEqual([COMMENT]);
    expect(listed.history?.map((c) => c.id)).toEqual([MOVE]);
    expect(openOn(listed)).toEqual([COMMENT]);

    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const opened = cardK(w.last());
    if (opened === undefined) throw new Error("card k is not shown");
    expect(opened.thread_held).toBe(true);
    // The page keeps the card it showed when a read holds less of its
    // thread; the whole read holds all of it, so the card leaves "loading".
    expect(lostThread(listed, opened)).toBe(false);
    expect(opened.history?.map((c) => c.body)).toEqual([
      "Moved from todo to doing.",
    ]);
    letGo();
    w.stop();
  });

  it("a card closed and opened again keeps its history apart, and so does a reader started from the saved copy", async () => {
    const b = backend();
    b.nextAnswer("hylla_kanban_card", () => wholeK(b));
    let kept: BoardCopy | null = null;
    const store: BoardCopyStore = {
      load: async () =>
        kept === null ? null : { copy: kept, savedAt: "2026-10-12T08:00:00Z" },
      save: async (copy) => {
        kept = copy;
      },
    };
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    first();
    await vi.advanceTimersByTimeAsync(POLL);

    const again = reader.hold(ID("k"));
    expect(b.cardReads()).toBe(1);
    expect(cardK(w.last())).toMatchObject({
      thread_held: true,
      comments: [{ id: COMMENT }],
      history: [{ id: MOVE, body: "Moved from todo to doing." }],
    });
    again();
    w.stop();
    expect(kept).not.toBeNull();

    // The next start shows the saved copy, then reads the card whole again.
    b.nextAnswer("hylla_kanban_card", () => wholeK(b));
    const next = new BoardReader(b.client, store);
    const w2 = watching(next, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const opened = next.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(cardK(w2.last())).toMatchObject({
      thread_held: true,
      comments: [{ id: COMMENT }],
      history: [{ id: MOVE, body: "Moved from todo to doing." }],
    });
    opened();
    w2.stop();
  });

  const ADDED = `${ID("k")}/added`;
  /** A line adding the developer, as the light list carries it: no text. */
  const addLine: KanbanEntry = {
    id: ADDED,
    kind: "board_change",
    change: { action: "recipients", added: ["developer"], removed: [] },
    author: "orchestrator",
    body: "",
    to: ["developer"],
    sent_at: "2026-10-12T08:00:00Z",
    notify: true,
    receipts: [],
  };

  it("a light card's adds stay in its history through the read, the copy saved and the next start", async () => {
    const b = backend();
    b.world.cards.set(ID("k"), {
      ...light("k", "First", 1),
      history: [addLine],
    });
    let kept: BoardCopy | null = null;
    const store: BoardCopyStore = {
      load: async () =>
        kept === null ? null : { copy: kept, savedAt: "2026-10-12T08:00:00Z" },
      save: async (copy) => {
        kept = copy;
      },
    };
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const listed = cardK(w.last());
    expect(listed?.history?.map((e) => e.id)).toEqual([ADDED]);
    expect(listed?.comments.map((e) => e.id)).toEqual([COMMENT]);
    if (listed !== undefined) expect(openOn(listed)).toEqual([COMMENT, ADDED]);
    w.stop();
    expect(kept).not.toBeNull();

    // The next start shows the saved copy before its first read lands.
    b.nextAnswer(
      "hylla_kanban_board_since",
      () => new Promise<never>(() => undefined),
    );
    const next = new BoardReader(b.client, store);
    const w2 = watching(next, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w2.last().stale).toBe(true);
    expect(cardK(w2.last())?.history?.map((e) => e.id)).toEqual([ADDED]);
    w2.stop();
  });

  it("a copy saved before history was kept apart shows its first board with the history apart", async () => {
    const b = backend();
    const saved: BoardCopy = applyChanges(null, {
      ...b.answer({ since: 0 }),
      free_cards: [
        {
          ...light("k", "First", 1),
          comments: [
            { id: COMMENT, author: "orchestrator", body: "" },
            moveLine(""),
          ],
        },
      ],
    });
    const store: BoardCopyStore = {
      load: async () => ({ copy: saved, savedAt: "2026-10-12T08:00:00Z" }),
      save: async () => {},
    };
    b.nextAnswer(
      "hylla_kanban_board_since",
      () => new Promise<never>(() => undefined),
    );
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(true);
    const shown = cardK(w.last());
    expect(shown?.comments.map((e) => e.id)).toEqual([COMMENT]);
    expect(shown?.history?.map((e) => e.id)).toEqual([MOVE]);
    w.stop();
  });

  it("a copy saved with no history on any card still shows and reads", async () => {
    const b = backend();
    const saved: BoardCopy = applyChanges(null, b.answer({ since: 0 }));
    const store: BoardCopyStore = {
      load: async () => ({ copy: saved, savedAt: "2026-10-12T08:00:00Z" }),
      save: async () => {},
    };
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(false);
    const shown = cardK(w.last());
    expect(shown?.history).toBeUndefined();
    expect(shown?.comments.map((e) => e.id)).toEqual([COMMENT]);
    w.stop();
  });
});
