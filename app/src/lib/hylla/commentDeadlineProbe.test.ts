// @vitest-environment jsdom

import { sendFailure } from "@/features/kanban/Composer";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHyllaClient } from "./client";
import { HTTP_TIMEOUT_MS } from "./transport";

afterEach(() => {
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const BASE = "http://127.0.0.1:9";
const decl = (comment_timeout_ms: unknown) => ({
  mark_poll_ms: 1000,
  archived_page_bytes: 262144,
  comment_timeout_ms,
});
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

// Rejections must have a handler before fake time advances.
const settled = <T>(p: Promise<T>) =>
  p.then(
    (value) => ({ value, error: undefined as unknown }),
    (error: unknown) => ({ value: undefined as T | undefined, error }),
  );

function httpDesk(
  comment: (signal: AbortSignal) => Promise<Response>,
  settings?: () => Promise<Response>,
) {
  const comments = vi.fn();
  vi.stubGlobal(
    "fetch",
    vi.fn((url: URL, init: RequestInit) => {
      if (url.pathname === "/board_sync_settings") {
        return settings ? settings() : Promise.resolve(json(decl(73_000)));
      }
      if (url.pathname === "/card_comment") {
        comments();
        return comment(init.signal as AbortSignal);
      }
      throw new Error(`unexpected ${url.pathname}`);
    }),
  );
  return {
    comments,
    client: createHyllaClient({ transport: { kind: "http", baseUrl: BASE } }),
  };
}

const hang = (signal: AbortSignal) =>
  new Promise<Response>((_r, reject) => {
    signal.addEventListener("abort", () => reject(new Error("aborted")));
  });

describe("the declaration and default comment payload", () => {
  it("preserves a non-client preflight error without sending", async () => {
    const { client, comments } = httpDesk(hang);
    const failure = new TypeError("unexpected declaration decoder failure");
    vi.spyOn(client, "boardSyncSettings").mockRejectedValueOnce(failure);
    const { error } = await settled(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    );
    expect(error).toBe(failure);
    expect(comments).not.toHaveBeenCalled();
  });
  it.each([
    null,
    { ...decl(73_000), mark_poll_ms: 0 },
    { ...decl(73_000), archived_page_bytes: 0 },
    { ...decl(73_000), comment_timeout_ms: 0 },
  ])("refuses malformed board.sync with the offending value: %j", async (raw) => {
    const { client } = httpDesk(hang, () => Promise.resolve(json(raw)));
    const { error } = await settled(client.boardSyncSettings());
    expect(error).toMatchObject({ kind: "decode" });
    expect((error as Error).message).toContain("board.sync");
    expect((error as Error).message).toContain(JSON.stringify(raw));
    expect((error as Error).message).toContain(
      "mark_poll_ms, archived_page_bytes, comment_timeout_ms",
    );
  });

  it.each([
    "http",
    "tauri",
  ] as const)("omits absent optional lists on %s", async (kind) => {
    const requests: unknown[] = [];
    if (kind === "tauri") {
      mockIPC((command, args) => {
        if (command === "hylla_board_sync_settings") return decl(73_000);
        if (command === "hylla_card_comment") {
          requests.push(args);
          return { node_id: "saved", card_id: "card", attached: 0 };
        }
        throw new Error(`unexpected ${command}`);
      });
    } else {
      vi.stubGlobal(
        "fetch",
        vi.fn((url: URL, init: RequestInit) => {
          if (url.pathname === "/board_sync_settings")
            return Promise.resolve(json(decl(73_000)));
          if (url.pathname === "/card_comment") {
            requests.push({ request: JSON.parse(init.body as string) });
            return Promise.resolve(
              json({ node_id: "saved", card_id: "card", attached: 0 }),
            );
          }
          throw new Error(`unexpected ${url.pathname}`);
        }),
      );
    }
    const client = createHyllaClient({
      transport: kind === "http" ? { kind, baseUrl: BASE } : { kind },
    });
    await client.kanbanCardComment("card", "key", "words", ["lead"], []);
    expect(requests).toEqual([
      { request: { card_id: "card", key: "key", text: "words", to: ["lead"] } },
    ]);
  });
});

describe("the declared wait on the HTTP leg", () => {
  it("D01 outlives the read deadline and reports its own", async () => {
    vi.useFakeTimers();
    const { client } = httpDesk(hang);
    const sent = settled(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    );
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS * 2);
    let done = false;
    void sent.then(() => {
      done = true;
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(done, "gave up at the read deadline").toBe(false);
    await vi.advanceTimersByTimeAsync(73_000);
    const { error } = await sent;
    expect(error).toMatchObject({ kind: "network", timeoutMs: 73_000 });
    expect(sendFailure(error).unsure).toBe(true);
  });

  it("D02 a preflight that fails on the network never sends, and is sure", async () => {
    const { client, comments } = httpDesk(hang, () =>
      Promise.reject(new TypeError("offline")),
    );
    const { error } = await settled(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    );
    expect(comments).not.toHaveBeenCalled();
    expect(error).toMatchObject({ kind: "network", beforeSend: true });
    expect(sendFailure(error).unsure).toBe(false);
  });

  it("D03 a torn reply after a good declaration stays unsure", async () => {
    const { client } = httpDesk(() =>
      Promise.resolve(new Response("not json", { status: 200 })),
    );
    const { error } = await settled(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    );
    expect(error).toMatchObject({ kind: "decode" });
    expect((error as { beforeSend?: boolean }).beforeSend).toBeUndefined();
    expect(sendFailure(error).unsure).toBe(true);
  });
});

describe("the declared wait on the Tauri leg", () => {
  it("D04 a preflight that hangs ends at the read deadline, never sends, and is sure", async () => {
    vi.useFakeTimers();
    const writes = vi.fn();
    mockIPC((command) => {
      if (command === "hylla_board_sync_settings") return new Promise(() => {});
      if (command === "hylla_card_comment") writes();
      throw new Error(`unexpected ${command}`);
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const sent = settled(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    );
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
    const { error } = await sent;
    expect(writes).not.toHaveBeenCalled();
    expect(error).toMatchObject({ beforeSend: true });
    expect(sendFailure(error).unsure).toBe(false);
  });

  it.each([
    [2_147_483_648, false],
    [2_147_483_647, true],
  ])("D05 a wait of %s: accepted %s, since a larger timer fires at once", async (ms, ok) => {
    const writes = vi.fn();
    mockIPC((command) => {
      if (command === "hylla_board_sync_settings") return decl(ms);
      if (command === "hylla_card_comment") {
        writes();
        return { node_id: "saved", card_id: "card", attached: 0 };
      }
      throw new Error(`unexpected ${command}`);
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const { error } = await settled(
      client.kanbanCardComment("card", "key", "words", ["lead"], []),
    );
    expect(writes).toHaveBeenCalledTimes(ok ? 1 : 0);
    if (!ok) expect(error).toMatchObject({ kind: "decode", beforeSend: true });
  });
});
