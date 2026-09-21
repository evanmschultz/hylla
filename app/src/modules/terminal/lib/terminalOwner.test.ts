// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async (_cmd: string, _args?: unknown) => null as unknown);
type Handler = (event: { payload: unknown }) => void;
let emit: Handler = () => {};
let unlistened = 0;

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
  transformCallback: () => 1,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_event: string, fn: Handler) => {
    emit = fn;
    return () => {
      unlistened += 1;
    };
  },
}));

const PTY = 9;
const HOLD = 400;

/** `share.rs`'s `Ownership`, as `hylla:terminal-owner` carries it. */
function word(connection: number | null, device = "iPhone") {
  return {
    pty: PTY,
    holder: connection === null ? null : { device, connection },
    holdMs: HOLD,
  };
}

/** The state a view is drawing now. Indexed, because this project's `src` lib
 * predates `Array.prototype.at`. */
function drawn(seen: unknown[]): unknown {
  return seen[seen.length - 1];
}

async function watching(): Promise<{
  seen: unknown[];
  stop: () => void;
  owner: typeof import("./terminalOwner");
}> {
  const owner = await import("./terminalOwner");
  const seen: unknown[] = [];
  const stop = owner.watchTerminalOwner(PTY, (s) => seen.push(s));
  return { seen, stop, owner };
}

beforeEach(() => {
  vi.resetModules();
  invoke.mockReset();
  invoke.mockImplementation(async () => null);
  unlistened = 0;
});

afterEach(() => {
  vi.useRealTimers();
});

describe("the ownership cursor", () => {
  it("reads the holder on mount, so a view need not wait for a keystroke", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(3) : null,
    );
    const { seen, stop } = await watching();
    await vi.waitFor(() => expect(seen).toHaveLength(1));

    expect(seen).toEqual([{ held: "them", device: "iPhone" }]);
    stop();
  });

  it("draws this device's own hold as its own, never as the other end's", async () => {
    const { owner } = await watching();
    owner.rememberMyConnection(7);
    const seen: unknown[] = [];
    const stop = owner.watchTerminalOwner(PTY, (s) => seen.push(s));
    emit({ payload: word(7) });

    expect(drawn(seen)).toEqual({ held: "me" });
    stop();
  });

  /**
   * THE WORST OUTCOME THIS DESIGN CAN PRODUCE: a Mac left dim and prompting
   * because a phone in another room holds its terminal. The desktop frees a
   * held session when the link ends and SAYS so — and if that word never
   * arrives, an un-renewed holder decays on its own declared hold. Only a
   * holder still typing is renewed, so neither path needs the phone back.
   */
  it("clears a holder nobody renewed, so a dropped link cannot strand the view", async () => {
    vi.useFakeTimers();
    const { seen, stop } = await watching();
    emit({ payload: word(3) });
    expect(drawn(seen)).toEqual({ held: "them", device: "iPhone" });

    await vi.advanceTimersByTimeAsync(HOLD - 1);
    const still = drawn(seen);
    await vi.advanceTimersByTimeAsync(1);

    expect([still, drawn(seen)]).toEqual([
      { held: "them", device: "iPhone" },
      { held: "nobody" },
    ]);
    stop();
  });

  /**
   * The other half of that asymmetry: this device's own hold can strand
   * nobody, and a "yours" mark that blinks out between keystrokes — the hold is
   * shorter than a pause for thought — would be noise rather than an answer.
   */
  it("never decays this device's own hold, so it cannot blink between keystrokes", async () => {
    vi.useFakeTimers();
    const { owner } = await watching();
    owner.rememberMyConnection(0);
    const seen: unknown[] = [];
    const stop = owner.watchTerminalOwner(PTY, (s) => seen.push(s));
    emit({ payload: word(0, "this Mac") });

    await vi.advanceTimersByTimeAsync(HOLD * 50);

    expect(drawn(seen)).toEqual({ held: "me" });
    stop();
  });

  it("clears it at once when the desktop says the link let it go", async () => {
    vi.useFakeTimers();
    const { seen, stop } = await watching();
    emit({ payload: word(3) });

    emit({ payload: word(null) });

    expect(drawn(seen)).toEqual({ held: "nobody" });
    stop();
  });

  it("ignores a word about another terminal", async () => {
    const { seen, stop } = await watching();
    emit({ payload: { ...word(3), pty: PTY + 1 } });
    // The mount read is the positive control: the same instrument that never
    // reports the neighbour's holder does report this terminal's own answer.
    await vi.waitFor(() => expect(seen).toHaveLength(1));

    expect(seen).toEqual([{ held: "nobody" }]);
    stop();
  });

  it("stops listening and stops decaying when the view goes", async () => {
    vi.useFakeTimers();
    const { seen, stop } = await watching();
    emit({ payload: word(3) });
    const had = seen.length;

    stop();
    await vi.advanceTimersByTimeAsync(HOLD * 3);
    await vi.waitFor(() => expect(unlistened).toBe(1));

    expect(seen).toHaveLength(had);
  });

  it("takes the terminal by the desktop's own command, never by a guess", async () => {
    const { owner } = await watching();
    await owner.takeTerminal(PTY);

    expect(invoke.mock.calls.filter((c) => c[0] === "terminal_take")).toEqual([
      ["terminal_take", { id: PTY }],
    ]);
  });
});
