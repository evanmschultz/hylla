// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHyllaClient } from "./client";
import { HTTP_TIMEOUT_MS } from "./transport";

afterEach(() => {
  clearMocks();
  vi.useRealTimers();
});

describe("declared comment confirmation wait", () => {
  it("waits beyond the read deadline and still reports its own deadline", async () => {
    vi.useFakeTimers();
    let hanging = false;
    const outcome = {
      node_id: "hylla.work@main/comment/key",
      card_id: "card",
      attached: 0,
    };
    mockIPC((command) => {
      if (command === "hylla_board_sync_settings") {
        return {
          mark_poll_ms: 1000,
          archived_page_bytes: 262144,
          comment_timeout_ms: 73_000,
        };
      }
      if (command !== "hylla_card_comment")
        throw new Error(`unexpected ${command}`);
      return new Promise((resolve) => {
        if (!hanging) setTimeout(() => resolve(outcome), HTTP_TIMEOUT_MS * 2);
      });
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const sent = client.kanbanCardComment("card", "key", "words", ["lead"], []);
    const landed = sent.then(
      (value) => ({ value }),
      (error: unknown) => ({ error }),
    );
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS * 2);
    expect(await landed).toEqual({ value: outcome });

    hanging = true;
    const stuck = client.kanbanCardComment(
      "card",
      "next",
      "other words",
      ["lead"],
      [],
    );
    const expired = expect(stuck).rejects.toMatchObject({
      kind: "tauri",
      timeoutMs: 73_000,
    });
    await vi.advanceTimersByTimeAsync(73_000);
    await expired;
  });

  it.each([
    undefined,
    null,
    0,
    -1,
    1.5,
    "60000",
  ])("refuses an invalid comment wait before sending: %s", async (comment_timeout_ms) => {
    const writes = vi.fn();
    mockIPC((command) => {
      if (command === "hylla_board_sync_settings") {
        return {
          mark_poll_ms: 1000,
          archived_page_bytes: 262144,
          comment_timeout_ms,
        };
      }
      if (command === "hylla_card_comment") {
        writes();
        return { node_id: "saved", card_id: "card", attached: 0 };
      }
      throw new Error(`unexpected ${command}`);
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    ).rejects.toMatchObject({ kind: "decode" });
    expect(writes).not.toHaveBeenCalled();
  });
});
