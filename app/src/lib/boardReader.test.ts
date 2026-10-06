import type { HyllaClient, KanbanBoard } from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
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

/** A backend whose mark and board the test moves together, as a write does. */
function backend() {
  const world = { mark: "1", title: "First" };
  const kanbanBoardMark = vi.fn(async () => ({ mark: world.mark }));
  const kanbanBoard = vi.fn(async () => boardWith(world.title));
  const client = { kanbanBoardMark, kanbanBoard } as unknown as HyllaClient;
  const write = (title: string) => {
    world.title = title;
    world.mark = String(Number(world.mark) + 1);
  };
  return { client, kanbanBoardMark, kanbanBoard, write, world };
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
  });

  it("reads the board once and then only the mark while nothing changes", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].title).toBe("First");

    await vi.advanceTimersByTimeAsync(POLL * 10);

    expect(b.kanbanBoardMark.mock.calls.length).toBeGreaterThanOrEqual(10);
    expect(b.kanbanBoard).toHaveBeenCalledTimes(1);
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

    expect(b.kanbanBoard).toHaveBeenCalledTimes(2);
    expect(w.last().board?.free_cards[0].title).toBe("Second");
    expect(w.last().reads).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.kanbanBoard).toHaveBeenCalledTimes(2);
    w.stop();
  });

  it("refresh reads the board even when the mark has not moved", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    reader.refresh();
    await vi.advanceTimersByTimeAsync(0);

    expect(b.kanbanBoard).toHaveBeenCalledTimes(2);
    expect(w.last().reads).toBe(2);
    w.stop();
  });

  it("a refresh asked for during a read runs after it, never beside it", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.kanbanBoard.mockImplementationOnce(
      () =>
        new Promise((done) => {
          release = () => done(boardWith("Slow"));
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    expect(b.kanbanBoard).toHaveBeenCalledTimes(1);

    reader.refresh();
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.kanbanBoard).toHaveBeenCalledTimes(1);

    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.kanbanBoard).toHaveBeenCalledTimes(2);
    expect(w.last().board?.free_cards[0].title).toBe("First");
    w.stop();
  });

  it("two watchers share one poll at the faster cadence, and read() costs no board read", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const page = watching(reader, POLL);
    const notices = watching(reader, POLL * 5);
    await vi.advanceTimersByTimeAsync(POLL * 5);

    expect(b.kanbanBoard).toHaveBeenCalledTimes(1);
    const marks = b.kanbanBoardMark.mock.calls.length;
    expect(marks).toBeGreaterThanOrEqual(5);
    expect(marks).toBeLessThanOrEqual(7);
    expect(notices.last().board).toBe(page.last().board);

    const read = await reader.read();
    expect(read).toBe(page.last().board);
    expect(b.kanbanBoard).toHaveBeenCalledTimes(1);

    page.stop();
    const before = b.kanbanBoardMark.mock.calls.length;
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(b.kanbanBoardMark.mock.calls.length).toBe(before);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.kanbanBoardMark.mock.calls.length).toBe(before + 1);
    notices.stop();
    await vi.advanceTimersByTimeAsync(POLL * 10);
    expect(b.kanbanBoardMark.mock.calls.length).toBe(before + 1);
  });

  it("read() with nobody watching reads fresh when the mark moved", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    expect((await reader.read()).free_cards[0].title).toBe("First");
    b.write("Asked");
    expect((await reader.read()).free_cards[0].title).toBe("Asked");
    expect(b.kanbanBoard).toHaveBeenCalledTimes(2);
  });

  it("a failed read keeps the board, says why and counts a miss; a link drop is no miss", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.kanbanBoardMark.mockRejectedValueOnce(new Error("work.db is locked"));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().error).toBe("work.db is locked");
    expect(w.last().misses).toBe(1);
    expect(w.last().board?.free_cards[0].title).toBe("First");
    await expect(
      (async () => {
        b.kanbanBoardMark.mockRejectedValueOnce(new Error("still locked"));
        return reader.read();
      })(),
    ).rejects.toThrow("still locked");
    expect(w.last().misses).toBe(2);

    b.kanbanBoardMark.mockRejectedValueOnce(
      new RemoteNotConnected("hylla_kanban_board_mark"),
    );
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
    b.kanbanBoard.mockRejectedValueOnce(new Error("busy"));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().error).toBe("busy");
    expect(w.last().board?.free_cards[0].title).toBe("First");

    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0].title).toBe("Lost once");
    expect(w.last().error).toBeNull();
    w.stop();
  });
});
