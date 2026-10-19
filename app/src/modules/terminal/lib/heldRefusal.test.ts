import { afterEach, describe, expect, it, vi } from "vitest";

const holdingNow = vi.fn(
  async (_pty: number, _connection: number) => 0 as number | null,
);
vi.mock("./terminalOwner", () => ({
  holdingNow: (pty: number, connection: number) => holdingNow(pty, connection),
}));

afterEach(() => {
  vi.useRealTimers();
  holdingNow.mockReset();
});

describe("a refusal standing on a terminal", () => {
  /**
   * A desktop that still names the typist with no time left on its hold says
   * the burst is ending, not that it goes on: the words go then. Asked again
   * at once, the clock would ask the desktop over and over for as long as it
   * kept saying so.
   */
  it("goes when the desktop says the typist's hold has no time left, and asks once", async () => {
    vi.useFakeTimers();
    holdingNow.mockImplementation(async () => 0);
    const { heldRefusal, sayHeldRefusal } = await import("./heldRefusal");
    sayHeldRefusal(9, "iPhone is typing. Try again.", 100, 3);

    await vi.advanceTimersByTimeAsync(1_000);

    expect([heldRefusal(9), holdingNow.mock.calls.length]).toEqual([null, 1]);
  });

  it("stands another hold while the desktop says the typist goes on", async () => {
    vi.useFakeTimers();
    holdingNow.mockImplementationOnce(async () => 300);
    holdingNow.mockImplementation(async () => null);
    const { heldRefusal, sayHeldRefusal } = await import("./heldRefusal");
    sayHeldRefusal(8, "iPhone is typing. Try again.", 100, 3);

    await vi.advanceTimersByTimeAsync(350);
    const during = heldRefusal(8);
    await vi.advanceTimersByTimeAsync(100);

    expect([during, heldRefusal(8), holdingNow.mock.calls.length]).toEqual([
      "iPhone is typing. Try again.",
      null,
      2,
    ]);
  });

  /**
   * Going to another terminal is the person's next act, which ends words with
   * no clock. A typist's hold has one: it is still true when the person comes
   * back, so the switch away must leave it.
   */
  it("keeps a typing hold's words when the person switches away, and drops words with no clock", async () => {
    vi.useFakeTimers();
    holdingNow.mockImplementation(async () => null);
    const { clearUnclockedRefusal, heldRefusal, sayHeldRefusal } = await import(
      "./heldRefusal"
    );
    sayHeldRefusal(7, "iPhone is typing. Try again.", 5_000, 3);
    sayHeldRefusal(6, "iPhone just opened this terminal. Try again.", null);

    clearUnclockedRefusal(7);
    clearUnclockedRefusal(6);

    expect([heldRefusal(7), heldRefusal(6)]).toEqual([
      "iPhone is typing. Try again.",
      null,
    ]);
  });
});
