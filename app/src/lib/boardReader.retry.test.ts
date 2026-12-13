// @vitest-environment jsdom
import { desktop } from "@/features/kanban/desktop.test-support";
import { BoardRequestPending } from "@/lib/remote/boardTransfer";
import { setRemoteInvoker } from "@/mobile/ipc/routes";
import { loadNoticeBoard } from "@/modules/notices/open";
import { clearMocks } from "@tauri-apps/api/mocks";
import { expect, it, vi } from "vitest";
import { BoardReader, sharedBoardReader } from "./boardReader";

it("does not exhaust retries when the previous board request is still pending", async () => {
  vi.useFakeTimers();
  let busy = true;
  const d = desktop({
    hylla_kanban_board: () => {
      if (busy) throw new BoardRequestPending();
      return { columns: [], runs: [], cards: [], free_cards: [] };
    },
  });
  setRemoteInvoker(async () => {
    throw new Error("unused");
  });
  const reader = new BoardReader(d.client);
  const stop = reader.watch(() => {}, 1000);
  try {
    await vi.advanceTimersByTimeAsync(20_000);
    expect(reader.current.misses).toBe(0);
    busy = false;
    await vi.advanceTimersByTimeAsync(1000);
    expect(reader.current.reads).toBe(1);
  } finally {
    stop();
    setRemoteInvoker(null);
    clearMocks();
    vi.useRealTimers();
  }
});

it("opening a notice leaves a stopped reader stopped", async () => {
  vi.useFakeTimers();
  let down = true;
  const d = desktop({
    hylla_kanban_board: () => {
      if (down) throw "The desktop could not read the board.";
      return { columns: [], runs: [], cards: [], free_cards: [] };
    },
  });
  setRemoteInvoker(async () => {
    throw new Error("unused");
  });
  const reader = sharedBoardReader();
  const stop = reader.watch(() => {}, 1000);
  try {
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reader.current.retryStopped).toBe(true);
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(3);
    down = false;
    await expect(loadNoticeBoard()).rejects.toThrow(
      "The desktop could not read the board.",
    );
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reader.current.retryStopped).toBe(true);
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(3);
    expect(await reader.retry()).toBe(true);
    expect(reader.current.retryStopped).toBe(false);
  } finally {
    stop();
    setRemoteInvoker(null);
    clearMocks();
    vi.useRealTimers();
  }
});

it("counts post-change reads toward the stop and resumes on manual retry", async () => {
  vi.useFakeTimers();
  let down = true;
  const d = desktop({
    hylla_kanban_board: () => {
      if (down) throw new Error("Read failed");
      return {
        columns: [{ name: "Ready", position: 0 }],
        runs: [],
        cards: [],
        free_cards: [],
      };
    },
  });
  setRemoteInvoker(async () => {
    throw new Error("unused");
  });
  const reader = new BoardReader(d.client);
  const stop = reader.watch(() => {}, 1000);
  try {
    await vi.advanceTimersByTimeAsync(0);
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(1);
    expect(await reader.refresh()).toBe(false);
    expect(await reader.refresh()).toBe(false);
    expect(reader.current.retryStopped).toBe(true);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(3);
    down = false;
    expect(await reader.retry()).toBe(true);
    expect(reader.current.board?.columns[0]?.name).toBe("Ready");
    expect(reader.current.retryStopped).toBe(false);
  } finally {
    stop();
    setRemoteInvoker(null);
    clearMocks();
    vi.useRealTimers();
  }
});
