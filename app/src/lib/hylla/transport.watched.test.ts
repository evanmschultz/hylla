// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { watchedCardRead } from "./cardRead";
import { HyllaClientError, tauriInvoke, watchedTauriInvoke } from "./transport";

/**
 * The deadline stops the caller's wait, never the `invoke` itself: a caller
 * that counts calls still running needs to know when the call really ends.
 * Tauri's own IPC mock stands in for the desktop.
 */

afterEach(() => {
  clearMocks();
  vi.useRealTimers();
});

/** An IPC desktop whose answers wait until the test settles them. */
function heldDesktop() {
  const held: {
    resolve: (v: unknown) => void;
    reject: (e: unknown) => void;
  }[] = [];
  mockIPC(
    () =>
      new Promise((resolve, reject) => {
        held.push({ resolve, reject });
      }),
  );
  return held;
}

/** Whether `p` has settled, after the microtasks queued now have run. */
async function settledYet(p: Promise<unknown>): Promise<boolean> {
  let done = false;
  void p.then(
    () => {
      done = true;
    },
    () => {
      done = true;
    },
  );
  await vi.advanceTimersByTimeAsync(0);
  return done;
}

describe("watchedTauriInvoke", () => {
  for (const end of ["answers", "refuses"] as const)
    it(`keeps settled pending after the deadline, and settles it when the invoke ${end}`, async () => {
      vi.useFakeTimers();
      const held = heldDesktop();
      const { answer, settled } = watchedTauriInvoke(
        "hylla_kanban_card",
        { cardId: "k" },
        5_000,
      );
      const said = expect(answer).rejects.toMatchObject({
        name: "HyllaClientError",
        kind: "tauri",
        timeoutMs: 5_000,
      });
      await vi.advanceTimersByTimeAsync(5_000);
      await said;
      expect(await settledYet(settled)).toBe(false);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(await settledYet(settled)).toBe(false);

      if (end === "answers") held[0].resolve({ card: null, free_card: null });
      else held[0].reject("the desktop refused");
      expect(await settledYet(settled)).toBe(true);
      if (end === "answers")
        await expect(settled).resolves.toEqual({
          ok: true,
          value: { card: null, free_card: null },
        });
      else
        await expect(settled).resolves.toMatchObject({
          ok: false,
          error: { kind: "tauri", message: "the desktop refused" },
        });
    });

  it("answers as tauriInvoke does, and settles with the answer", async () => {
    const held = heldDesktop();
    const { answer, settled } = watchedTauriInvoke<string>("hylla_x");
    held[0].resolve("ok");
    await expect(answer).resolves.toBe("ok");
    await expect(settled).resolves.toEqual({ ok: true, value: "ok" });
  });

  it("refuses as tauriInvoke does, and settled still resolves", async () => {
    mockIPC(() => {
      throw "no such card";
    });
    const { answer, settled } = watchedTauriInvoke("hylla_x");
    const err = await answer.catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HyllaClientError);
    expect(err).toMatchObject({ kind: "tauri", message: "no such card" });
    await expect(settled).resolves.toMatchObject({
      ok: false,
      error: { kind: "tauri", message: "no such card" },
    });
    await expect(tauriInvoke("hylla_x")).rejects.toMatchObject({
      kind: "tauri",
      message: "no such card",
    });
  });
});

describe("watchedCardRead", () => {
  it("over IPC, says the read failed at the deadline and the call still running", async () => {
    vi.useFakeTimers();
    const held = heldDesktop();
    const { read, settled } = watchedCardRead({ kind: "tauri" }, "k");
    const said = expect(read).rejects.toMatchObject({ kind: "tauri" });
    await vi.advanceTimersByTimeAsync(10_000);
    await said;
    expect(await settledYet(settled)).toBe(false);
    held[0].resolve({ card: null, free_card: null });
    expect(await settledYet(settled)).toBe(true);
  });

  it("over IPC, answers the card read apart, as kanbanCard does", async () => {
    const held = heldDesktop();
    const { read, settled } = watchedCardRead({ kind: "tauri" }, "k");
    held[0].resolve({ card: null, free_card: null });
    await expect(read).resolves.toEqual({ card: null, free_card: null });
    await expect(settled).resolves.toBeUndefined();
  });

  it("keeps the card's duties and what each waits on", async () => {
    const held = heldDesktop();
    const { read } = watchedCardRead({ kind: "tauri" }, "k");
    const duties = [
      {
        owner: "orch",
        state: "waiting",
        blocked_by: ["hylla.work@main/card/other"],
        blocked_out_of_sight: 1,
      },
    ];
    held[0].resolve({
      card: null,
      free_card: null,
      duties,
      duties_unreadable: 2,
    });
    await expect(read).resolves.toEqual({
      card: null,
      free_card: null,
      duties,
      duties_unreadable: 2,
    });
  });

  it("over HTTP, settles when the request does", async () => {
    const fetch = vi
      .spyOn(globalThis, "fetch")
      .mockRejectedValue(new TypeError("offline"));
    const { read, settled } = watchedCardRead(
      { kind: "http", baseUrl: "http://127.0.0.1:9" },
      "k",
    );
    await expect(read).rejects.toMatchObject({ kind: "network" });
    await expect(settled).resolves.toBeUndefined();
    expect(fetch).toHaveBeenCalledTimes(1);
    fetch.mockRestore();
  });

  /** A desktop over HTTP whose headers arrive at once and whose body stays open. */
  function heldBody() {
    let body: ReadableStreamDefaultController<Uint8Array> | undefined;
    const stream = new ReadableStream<Uint8Array>({
      start(c) {
        body = c;
      },
    });
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(stream, {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    const call = watchedCardRead(
      { kind: "http", baseUrl: "http://127.0.0.1:9" },
      "k",
    );
    return { call, fetch, body: () => body };
  }

  it("over HTTP, keeps settled pending while the body is held, and settles with the answer", async () => {
    vi.useFakeTimers();
    const { call, fetch, body } = heldBody();
    expect(await settledYet(call.read)).toBe(false);
    expect(await settledYet(call.settled)).toBe(false);
    body()?.enqueue(
      new TextEncoder().encode(JSON.stringify({ card: null, free_card: null })),
    );
    body()?.close();
    await expect(call.read).resolves.toEqual({ card: null, free_card: null });
    await expect(call.settled).resolves.toBeUndefined();
    fetch.mockRestore();
  });

  it("over HTTP, fails the read and settles when the body breaks", async () => {
    vi.useFakeTimers();
    const { call, fetch, body } = heldBody();
    expect(await settledYet(call.settled)).toBe(false);
    body()?.error(new TypeError("the link broke"));
    await expect(call.read).rejects.toMatchObject({ kind: "network" });
    await expect(call.settled).resolves.toBeUndefined();
    fetch.mockRestore();
  });
});
