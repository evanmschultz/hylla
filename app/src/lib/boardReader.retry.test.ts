// @vitest-environment jsdom
import { desktop } from "@/features/kanban/desktop.test-support";
import { setRemoteInvoker } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import { expect, it, vi } from "vitest";
import { BoardReader } from "./boardReader";

it("stops polling after three failed phone reads and resumes on manual retry", async () => {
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
    await vi.advanceTimersByTimeAsync(60_000);
    expect(d.calls("hylla_kanban_board_since")).toHaveLength(3);
    expect(reader.current.retryStopped).toBe(true);
    down = false;
    expect(await reader.refresh()).toBe(true);
    expect(reader.current.board?.columns[0]?.name).toBe("Ready");
    expect(reader.current.retryStopped).toBe(false);
  } finally {
    stop();
    setRemoteInvoker(null);
    clearMocks();
    vi.useRealTimers();
  }
});
