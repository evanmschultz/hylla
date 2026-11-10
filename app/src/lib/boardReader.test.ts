// @vitest-environment jsdom

import { type Answer, desktop } from "@/features/kanban/desktop.test-support";
import type {
  KanbanBoardChanges,
  KanbanBoardSinceRequest,
  KanbanFreeCard,
} from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BoardCopyStore,
  BoardReader,
  type BoardReadState,
} from "./boardReader";
import { applyChanges, type BoardCopy, boardDigest } from "./boardSync";
import { setLinkStatus } from "./remote/linkStatus";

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
      archived: [],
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
    hylla_kanban_card: once("hylla_kanban_card", (args) => {
      const card = world.cards.get(String(args.cardId));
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
    }),
  });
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
    marks: () => d.calls("hylla_kanban_board_mark").length,
    asks: () =>
      d
        .calls("hylla_kanban_board_since")
        .map((a) => (a.request as KanbanBoardSinceRequest).since),
    cardReads: () => d.calls("hylla_kanban_card").length,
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

  it("rereads an open warning when only meaning-search status changes", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const warning = {
      node_id: ID("k"),
      version: 1,
      failure: { kind: "failed", reason: "Provider unavailable" },
    };
    b.nextAnswer("hylla_kanban_card", () => ({
      card: null,
      free_card: { ...light("k", "First", 1), thread_held: true },
      embedding_warnings: [warning],
    }));
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].embedding_warnings).toEqual([warning]);
    b.world.mark = "1:embedding-repaired";
    b.nextAnswer("hylla_kanban_board_mark", () => ({
      mark: b.world.mark,
      embedding_revision: "repaired",
    }));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    expect(w.last().board?.free_cards[0].embedding_warnings).toEqual([]);
    expect(w.last().board?.free_cards[0].version).toBe("v1");
    letGo();
    w.stop();
  });

  // The stub isolates scheduling; the paired Rust measurement owns adapter evidence.
  it("rereads both held warnings on the next revision-only cadence, then polls marks only", async () => {
    const b = backend();
    b.world.cards.set(ID("m"), light("m", "Second", 1));
    const calls: string[] = [];
    let revision = "failure-b";
    const warning = (key: string) => ({
      node_id: ID(key),
      version: 1,
      failure: { kind: "declaration", reason: "Missing model declaration" },
    });
    for (let turn = 0; turn < 6; turn += 1) {
      b.nextAnswer("hylla_kanban_board_mark", () => {
        calls.push("mark");
        return { mark: b.world.mark, embedding_revision: revision };
      });
    }
    b.world.mark = `1:${revision}`;
    const catchups: KanbanBoardChanges[] = [];
    for (let read = 0; read < 2; read += 1) {
      b.nextAnswer("hylla_kanban_board_since", (args) => {
        calls.push("catchup");
        const reply = b.answer(args.request as KanbanBoardSinceRequest);
        catchups.push(reply);
        return reply;
      });
    }
    for (let read = 0; read < 4; read += 1) {
      b.nextAnswer("hylla_kanban_card", (args) => {
        const id = String(args.cardId);
        const card = b.world.cards.get(id);
        if (!card) throw new Error("missing held fixture card");
        calls.push(`detail:${id}`);
        if (id === ID("k")) {
          revision = "failure-a-and-b";
          b.world.mark = `1:${revision}`;
        }
        return {
          card: null,
          free_card: { ...card, thread_held: true },
          embedding_warnings: [warning(id === ID("k") ? "k" : "m")],
        };
      });
    }
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const baseline = catchups[0];
    expect(calls).toEqual(["mark", "catchup"]);
    const releaseA = reader.hold(ID("k"));
    const releaseB = reader.hold(ID("m"));
    await vi.advanceTimersByTimeAsync(0);
    const heldBefore = w.last().board?.free_cards;
    expect(heldBefore?.map((card) => card.embedding_warnings)).toEqual([
      [warning("k")],
      [warning("m")],
    ]);
    expect(b.world.at).toBe(1);
    expect([b.marks(), b.asks(), b.cardReads()]).toEqual([1, [0], 2]);
    expect(calls).toEqual([
      "mark",
      "catchup",
      `detail:${ID("k")}`,
      `detail:${ID("m")}`,
    ]);

    // No write, refresh or link event drives this read: only the next timer does.
    await vi.advanceTimersByTimeAsync(POLL - 1);
    expect([b.marks(), b.asks(), b.cardReads()]).toEqual([1, [0], 2]);
    await vi.advanceTimersByTimeAsync(1);
    expect([b.marks(), b.asks(), b.cardReads()]).toEqual([2, [0, 1], 4]);
    expect(calls.slice(4)).toEqual([
      "mark",
      "catchup",
      `detail:${ID("k")}`,
      `detail:${ID("m")}`,
    ]);
    expect(catchups[1]).toMatchObject({
      at: baseline.at,
      since: baseline.at,
      store_id: baseline.store_id,
      ids_digest: baseline.ids_digest,
      cards: [],
      free_cards: [],
      removed: [],
      archived: [],
    });
    expect(w.last().board?.free_cards).toEqual(heldBefore);
    expect(w.last().board?.free_cards.map((card) => card.version)).toEqual([
      "v1",
      "v1",
    ]);
    expect(w.last().stale).toBe(false);
    expect(w.last().error).toBeNull();

    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect([b.marks(), b.asks(), b.cardReads()]).toEqual([6, [0, 1], 4]);
    expect(calls.slice(8)).toEqual(["mark", "mark", "mark", "mark"]);
    expect(w.last().board?.free_cards).toEqual(heldBefore);
    releaseA();
    releaseB();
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

  it("a completed hold must read again after close and reopen", async () => {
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

  it("a card held open keeps its latest whole read when an earlier one lands after it", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];

    // The read for the second version is slow; the one for the third is not.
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
    expect([shown()?.title, shown()?.comments[0].body]).toEqual([
      "Third",
      "the words of Third",
    ]);
    const receipt = w.last().threadReads.get(ID("k"));
    expect(receipt).toBeGreaterThan(0);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect([
      shown()?.title,
      shown()?.version,
      shown()?.comments[0].body,
    ]).toEqual(["Third", "v3", "the words of Third"]);
    expect(w.last().threadReads.get(ID("k"))).toBe(receipt);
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
