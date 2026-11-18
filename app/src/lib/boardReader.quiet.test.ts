// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { KanbanBoard } from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BoardReader, type BoardReadState } from "./boardReader";

/**
 * A board that cannot be read is polled on for as long as it stays so. What
 * a watcher is handed for a failed poll is what it draws from: a watcher is
 * told only of what changed, so a view holding the board draws nothing again
 * for a failure it already shows.
 */

const POLL = 1000;
const ID = "hylla.work@main/card/k";

const BOARD: KanbanBoard = {
  columns: [{ name: "todo", position: 0 }],
  runs: [],
  cards: [],
  free_cards: [
    {
      id: ID,
      title: "First",
      column: "todo",
      branch: null,
      body: "",
      version: "v1",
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

/** A desktop whose board reads until `down`, then whose mark fails with `why`. */
function goingDown(why: () => unknown) {
  let up = true;
  const d = desktop({
    hylla_kanban_board: () => BOARD,
    hylla_kanban_board_mark: () => {
      if (up) return { mark: "1" };
      throw why();
    },
  });
  return {
    client: d.client,
    down: () => {
      up = false;
    },
  };
}

/** The fields of `now` that are not the very ones `was` held. */
function changed(was: BoardReadState, now: BoardReadState): string[] {
  return (Object.keys(now) as (keyof BoardReadState)[]).filter(
    (k) => !Object.is(was[k], now[k]),
  );
}

/** A reader with card `ID` held open, its thread read, then the board down. */
async function heldThenDown(why: () => unknown) {
  const f = goingDown(why);
  const reader = new BoardReader(f.client);
  const seen: BoardReadState[] = [];
  const stop = reader.watch((s) => seen.push(s), POLL);
  const letGo = reader.hold(ID);
  await vi.advanceTimersByTimeAsync(0);
  expect(seen[seen.length - 1].threadReads.has(ID)).toBe(true);
  f.down();
  await vi.advanceTimersByTimeAsync(POLL);
  const failed = seen[seen.length - 1];
  expect(failed.error).not.toBeNull();
  return {
    seen,
    failed,
    told: seen.length,
    stop: () => {
      letGo();
      stop();
    },
  };
}

describe("BoardReader while every poll fails", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    clearMocks();
  });

  it("on a link that is down, tells a watcher nothing more once the failure is told", async () => {
    const r = await heldThenDown(() => new RemoteNotConnected("mark"));

    await vi.advanceTimersByTimeAsync(POLL * 5);

    expect(r.seen.slice(r.told).map((s) => changed(r.failed, s))).toEqual([]);
    r.stop();
  });

  // A miss is counted for whoever waits on the next read, so each one is
  // told; nothing else a view draws from is a new thing for it.
  it("with the link up, tells each miss and hands back the rest as it was", async () => {
    const r = await heldThenDown(() => "work.db is locked");

    await vi.advanceTimersByTimeAsync(POLL * 3);

    const after = r.seen.slice(r.told);
    expect({
      misses: after.map((s) => s.misses),
      changed: after.map((s) => changed(r.failed, s)),
    }).toEqual({
      misses: [2, 3, 4],
      changed: [["misses"], ["misses"], ["misses"]],
    });
    r.stop();
  });

  // The notice says the person's words; the log keeps the failure whole,
  // once while it lasts, not once a poll.
  it("logs a failure in full once, however many polls it lasts", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const r = await heldThenDown(() => "work.db is locked");

    await vi.advanceTimersByTimeAsync(POLL * 3);

    const logged = warn.mock.calls.filter((args) =>
      String(args[0]).includes("work.db is locked"),
    );
    expect(logged).toEqual([
      ["board: the board could not be read: work.db is locked"],
    ]);
    r.stop();
    warn.mockRestore();
  });
});
