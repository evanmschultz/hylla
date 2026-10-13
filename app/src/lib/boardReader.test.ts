// @vitest-environment jsdom

import { type Answer, desktop } from "@/features/kanban/desktop.test-support";
import type { KanbanBoard } from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BoardReader, type BoardReadState } from "./boardReader";

const POLL = 1000;

function boardWith(title: string): KanbanBoard {
  return {
    columns: [{ name: "todo", label: null, position: 0 }],
    runs: [],
    cards: [],
    free_cards: [
      {
        id: "hylla.work@main/card/k",
        title,
        column: "todo",
        branch: null,
        body: "",
        attachments: [],
        version: "v",
        author: "orchestrator",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: 1,
        comments: [],
        questions: [],
        outcomes: [],
      },
    ],
  };
}

/**
 * The desktop behind Hylla's own client, whose mark and board the test moves
 * together, as a write does. A test may have the next mark or board read
 * answer otherwise, once: fail as the desktop or the phone's link would, or
 * take its time.
 */
function backend() {
  const world = { mark: "1", title: "First" };
  const next = { mark: [] as Answer[], board: [] as Answer[] };
  const d = desktop({
    hylla_kanban_board_mark: (args) =>
      (next.mark.shift() ?? (() => ({ mark: world.mark })))(args),
    hylla_kanban_board: (args) =>
      (next.board.shift() ?? (() => boardWith(world.title)))(args),
  });
  const write = (title: string) => {
    world.title = title;
    world.mark = String(Number(world.mark) + 1);
  };
  /** A failure as it crosses from the desktop: its words alone. */
  const failing =
    (why: unknown): Answer =>
    () => {
      throw why;
    };
  return {
    client: d.client,
    marks: () => d.calls("hylla_kanban_board_mark").length,
    boards: () => d.calls("hylla_kanban_board").length,
    failMarkOnce: (why: unknown) => next.mark.push(failing(why)),
    failBoardOnce: (why: unknown) => next.board.push(failing(why)),
    nextBoard: (answer: Answer) => next.board.push(answer),
    write,
    world,
  };
}

function watching(reader: BoardReader, intervalMs = POLL) {
  const seen: BoardReadState[] = [];
  const stop = reader.watch((s) => seen.push(s), intervalMs);
  const last = () => seen[seen.length - 1];
  return { seen, stop, last };
}

describe("BoardReader", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    clearMocks();
  });

  it("reads the board once and then only the mark while nothing changes", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].title).toBe("First");

    await vi.advanceTimersByTimeAsync(POLL * 10);

    expect(b.marks()).toBeGreaterThanOrEqual(10);
    expect(b.boards()).toBe(1);
    expect(reader.current.reads).toBe(1);
    w.stop();
  });

  it("reads the board again on the first poll after the mark moves", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.write("Second");
    await vi.advanceTimersByTimeAsync(POLL);

    expect(b.boards()).toBe(2);
    expect(w.last().board?.free_cards[0].title).toBe("Second");
    expect(w.last().reads).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.boards()).toBe(2);
    w.stop();
  });

  it("refresh reads the board even when the mark has not moved", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    reader.refresh();
    await vi.advanceTimersByTimeAsync(0);

    expect(b.boards()).toBe(2);
    expect(w.last().reads).toBe(2);
    w.stop();
  });

  it("a refresh asked for during a read runs after it, never beside it", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.nextBoard(
      () =>
        new Promise((done) => {
          release = () => done(boardWith("Slow"));
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.boards()).toBe(1);

    reader.refresh();
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.boards()).toBe(1);

    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.boards()).toBe(2);
    expect(w.last().board?.free_cards[0].title).toBe("First");
    w.stop();
  });

  // A caller that changed the board waits for a read that shows the change;
  // a read already running when it asked may predate it.
  it("refresh settles only once a read begun after it has landed", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.nextBoard(
      () =>
        new Promise((done) => {
          release = () => done(boardWith("Before the write"));
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.write("After the write");
    let settled: { read: boolean; title?: string } | null = null;
    void reader.refresh().then((read) => {
      settled = { read, title: reader.current.board?.free_cards[0].title };
    });
    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.boards()).toBe(2);
    expect(settled).toEqual({ read: true, title: "After the write" });
    w.stop();
  });

  it("refresh settles false when its read fails", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    b.failBoardOnce("busy");
    expect(await reader.refresh()).toBe(false);
    expect(await reader.refresh()).toBe(true);
  });

  it("two watchers share one poll at the faster cadence, and read() costs no board read", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const page = watching(reader, POLL);
    const notices = watching(reader, POLL * 5);
    await vi.advanceTimersByTimeAsync(POLL * 5);

    expect(b.boards()).toBe(1);
    const marks = b.marks();
    expect(marks).toBeGreaterThanOrEqual(5);
    expect(marks).toBeLessThanOrEqual(7);
    expect(notices.last().board).toBe(page.last().board);

    const read = await reader.read();
    expect(read).toBe(page.last().board);
    expect(b.boards()).toBe(1);

    page.stop();
    const before = b.marks();
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(b.marks()).toBe(before);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.marks()).toBe(before + 1);
    notices.stop();
    await vi.advanceTimersByTimeAsync(POLL * 10);
    expect(b.marks()).toBe(before + 1);
  });

  it("read() with nobody watching reads fresh when the mark moved", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    expect((await reader.read()).free_cards[0].title).toBe("First");
    b.write("Asked");
    expect((await reader.read()).free_cards[0].title).toBe("Asked");
    expect(b.boards()).toBe(2);
  });

  it("a failed read keeps the board, says why and counts a miss; a link drop is no miss", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.failMarkOnce("work.db is locked");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().error).toBe("work.db is locked");
    expect(w.last().misses).toBe(1);
    expect(w.last().board?.free_cards[0].title).toBe("First");
    await expect(
      (async () => {
        b.failMarkOnce("still locked");
        return reader.read();
      })(),
    ).rejects.toThrow("still locked");
    expect(w.last().misses).toBe(2);

    // The phone's link down: the command never reached the desktop.
    b.failMarkOnce(new RemoteNotConnected("hylla_kanban_board_mark"));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().misses).toBe(2);

    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().error).toBeNull();
    w.stop();
  });

  it("a board read that fails after the mark read is read again on the next poll", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.write("Lost once");
    b.failBoardOnce("busy");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().error).toBe("busy");
    expect(w.last().board?.free_cards[0].title).toBe("First");

    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0].title).toBe("Lost once");
    expect(w.last().error).toBeNull();
    w.stop();
  });
});
