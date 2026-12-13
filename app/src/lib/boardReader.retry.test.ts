// @vitest-environment jsdom
import { desktop } from "@/features/kanban/desktop.test-support";
import { BoardRequestPending } from "@/lib/remote/boardTransfer";
import { endPairing, linkStatus, setLinkStatus } from "@/lib/remote/linkStatus";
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

it.each([
  "reconnect",
  "backoff",
])("a notice probes a stopped reader without a watcher after %s", async (recovery) => {
  vi.useFakeTimers();
  const previous = linkStatus();
  setLinkStatus("live");
  const failure = "The desktop could not read the board.";
  let down = false;
  const d = desktop({
    hylla_kanban_board: () => {
      if (down) throw failure;
      return { columns: [], runs: [], cards: [], free_cards: [] };
    },
  });
  setRemoteInvoker(async () => {
    throw new Error("unused");
  });
  const reader = sharedBoardReader();
  const marks = () => d.calls("hylla_kanban_board_mark").length;
  try {
    await loadNoticeBoard();
    down = true;
    for (let i = 0; i < 3; i++) expect(await reader.refresh()).toBe(false);
    expect(reader.current.stale).toBe(true);
    expect(reader.current.retryStopped).toBe(true);
    setLinkStatus("live");
    await expect(loadNoticeBoard()).rejects.toThrow(failure);
    expect(marks()).toBe(4);
    if (recovery === "reconnect") {
      setLinkStatus("lost");
      setLinkStatus("live");
    } else {
      await vi.advanceTimersByTimeAsync(8000);
    }
    expect(marks()).toBe(4);
    await expect(loadNoticeBoard()).rejects.toThrow(failure);
    expect(marks()).toBe(5);
    expect(reader.current.retryStopped).toBe(recovery === "backoff");
    down = false;
    if (recovery === "backoff") {
      await vi.advanceTimersByTimeAsync(7999);
      await expect(loadNoticeBoard()).rejects.toThrow(failure);
      expect(marks()).toBe(5);
      await vi.advanceTimersByTimeAsync(1);
    }
    await Promise.all([loadNoticeBoard(), loadNoticeBoard()]);
    expect(marks()).toBe(6);
    expect(reader.current.retryStopped).toBe(false);
    expect(reader.current.stale).toBe(false);
  } finally {
    endPairing();
    setLinkStatus(previous);
    setRemoteInvoker(null);
    clearMocks();
    vi.useRealTimers();
  }
});

it("a notice requests the board inside the first failure's backoff", async () => {
  vi.useFakeTimers();
  let down = true;
  const d = desktop({
    hylla_kanban_board: () => {
      if (down) throw "Read failed";
      return { columns: [], runs: [], cards: [], free_cards: [] };
    },
  });
  setRemoteInvoker(async () => {
    throw new Error("unused");
  });
  try {
    const reader = sharedBoardReader();
    expect(await reader.refresh()).toBe(false);
    down = false;
    await loadNoticeBoard();
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(2);
  } finally {
    endPairing();
    setRemoteInvoker(null);
    clearMocks();
    vi.useRealTimers();
  }
});

it("polling continues after a stopped reader's first reconnected read fails", async () => {
  vi.useFakeTimers();
  const previous = linkStatus();
  setLinkStatus("live");
  let down = true;
  const d = desktop({
    hylla_kanban_board: () => {
      if (down) throw "Read failed";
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
    expect(reader.current.retryStopped).toBe(true);
    setLinkStatus("lost");
    setLinkStatus("live");
    await vi.advanceTimersByTimeAsync(0);
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(4);
    down = false;
    await vi.advanceTimersByTimeAsync(2000);
    expect(reader.current.reads).toBe(1);
    expect(reader.current.retryStopped).toBe(false);
  } finally {
    stop();
    setLinkStatus(previous);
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
