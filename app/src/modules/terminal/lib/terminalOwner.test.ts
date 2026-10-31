// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DesktopIpc } from "../terminalBoundary.test-support";

/** The desktop's answer to each command, across IPC. */
const invoke = vi.fn(async (_cmd: string, _args?: unknown) => null as unknown);
const ipc = new DesktopIpc().install();
ipc.answer = (cmd, args) => invoke(cmd, args);

const OWNER_EVENT = "hylla:terminal-owner";
/** The desktop's word on who owns a terminal, as it emits it. */
const emit = (event: { payload: unknown }) =>
  ipc.emit(OWNER_EVENT, event.payload);
/** The app's build: the phone's is the one that mirrors a desktop. */
const phoneBuild = () => vi.stubEnv("MODE", "mobile");

const PTY = 9;
const HOLD = 400;

/** `share.rs`'s `Ownership`, as `hylla:terminal-owner` carries it. */
function word(
  owner: number | null,
  device = "iPhone",
  holder: number | null = owner,
) {
  return {
    pty: PTY,
    holder: holder === null ? null : { device, connection: holder },
    holdMs: HOLD,
    owner: owner === null ? null : { device, connection: owner },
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
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
});

describe("a terminal at a glance, as a list row reads it", () => {
  it("says mine, theirs, typing, or nobody's, and typing outranks control", async () => {
    phoneBuild();
    const owner = await import("./terminalOwner");
    owner.rememberMyConnection(7);
    const mac = { device: "this Mac", connection: 0 };
    const pad = { device: "iPad", connection: 9 };
    const me = { device: "iPhone", connection: 7 };
    const at = (holder: unknown, own: unknown) =>
      owner.glanceOf({
        pty: PTY,
        holder,
        holdMs: HOLD,
        owner: own,
        size: null,
      } as never);

    expect([
      owner.glanceOf(null),
      // Shared and never used: nobody's, so an untouched row says nothing.
      at(null, null),
      at(null, me),
      at(me, me),
      at(null, pad),
      // The computer itself carries no device name: the list has its own.
      at(null, mac),
      at(mac, me),
      at(pad, mac),
    ]).toEqual([
      { kind: "free" },
      { kind: "free" },
      { kind: "mine" },
      { kind: "mine" },
      { kind: "theirs", device: "iPad", typing: false },
      { kind: "theirs", device: null, typing: false },
      { kind: "theirs", device: null, typing: true },
      { kind: "theirs", device: "iPad", typing: true },
    ]);
  });

  /**
   * The computer says when a burst starts and never when it ends: the hold
   * runs out. A row that kept saying "typing" until the next keystroke would
   * say it for hours.
   */
  it("stops saying typing when the hold runs out, with no word from the computer", async () => {
    vi.useFakeTimers();
    phoneBuild();
    const owner = await import("./terminalOwner");
    owner.rememberMyConnection(7);
    const seen: unknown[] = [];
    const stop = owner.watchGlance(PTY, (g) => seen.push(g));
    emit({ payload: word(9, "iPad") });
    expect(drawn(seen)).toEqual({
      kind: "theirs",
      device: "iPad",
      typing: true,
    });

    await vi.advanceTimersByTimeAsync(HOLD - 1);
    expect(drawn(seen)).toEqual({
      kind: "theirs",
      device: "iPad",
      typing: true,
    });
    await vi.advanceTimersByTimeAsync(2);
    expect(drawn(seen)).toEqual({
      kind: "theirs",
      device: "iPad",
      typing: false,
    });
    stop();
  });
});

describe("the ownership cursor", () => {
  it("ignores malformed owner events without throwing or replacing the owner", async () => {
    const owner = await import("./terminalOwner");
    const seen: unknown[] = [];
    const stop = owner.watchOwnership(PTY, (next) => seen.push(next));
    try {
      await vi.waitFor(() => expect(seen).toEqual([null]));
      emit({ payload: word(3) });
      const valid = { ...word(3), size: null };
      expect(seen).toEqual([null, valid]);

      for (const payload of [
        null,
        {},
        { ...word(3), holder: { device: "iPhone" } },
        { ...word(3), size: { cols: "80", rows: 24 } },
      ]) {
        expect(() => emit({ payload })).not.toThrow();
        expect(seen).toEqual([null, valid]);
      }

      emit({ payload: word(7) });
      expect(seen).toEqual([null, valid, { ...word(7), size: null }]);
    } finally {
      stop();
    }
  });

  it("reads the owner on mount, so a view need not wait for a keystroke", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(3) : null,
    );
    const { seen, stop } = await watching();
    await vi.waitFor(() => expect(seen).toHaveLength(1));

    expect(seen).toEqual([{ held: "them", device: "iPhone", connection: 3 }]);
    stop();
  });

  it("draws this device's own control as its own, never as the other end's", async () => {
    phoneBuild();
    const { owner } = await watching();
    owner.rememberMyConnection(7);
    const seen: unknown[] = [];
    const stop = owner.watchTerminalOwner(PTY, (s) => seen.push(s));
    emit({ payload: word(7) });

    expect(drawn(seen)).toEqual({ held: "me" });
    stop();
  });

  /**
   * The side that lost control stays blurred until someone uses the terminal:
   * the typing floor going quiet is not the owner giving it back.
   */
  it("keeps the other side's control after its typing goes quiet", async () => {
    vi.useFakeTimers();
    const { seen, stop } = await watching();
    emit({ payload: word(3) });
    emit({ payload: word(3, "iPhone", null) });

    await vi.advanceTimersByTimeAsync(HOLD * 50);

    expect(drawn(seen)).toEqual({
      held: "them",
      device: "iPhone",
      connection: 3,
    });
    stop();
  });

  /** Until a phone takes it, a desktop terminal is the desktop's. */
  it("shows a phone the desktop has control of a terminal nobody took", async () => {
    phoneBuild();
    const { owner } = await watching();
    owner.rememberMyConnection(7);
    const seen: unknown[] = [];
    const stop = owner.watchTerminalOwner(PTY, (s) => seen.push(s));
    emit({ payload: word(null) });

    expect(drawn(seen)).toEqual({
      held: "them",
      device: "Desktop",
      connection: 0,
    });
    stop();
  });

  it("marks nothing on the desktop for a terminal nobody took", async () => {
    const { seen, stop } = await watching();
    emit({ payload: word(null) });

    expect(drawn(seen)).toEqual({ held: "nobody" });
    stop();
  });

  it("names the desktop as the desktop when it takes back from a phone", async () => {
    phoneBuild();
    const { owner } = await watching();
    owner.rememberMyConnection(7);
    const seen: unknown[] = [];
    const stop = owner.watchTerminalOwner(PTY, (s) => seen.push(s));
    emit({ payload: word(7) });
    emit({ payload: word(0, "this Mac") });

    expect(seen).toEqual([
      { held: "me" },
      { held: "them", device: "Desktop", connection: 0 },
    ]);
    stop();
  });

  /**
   * A phone learns its own connection from the attach reply, which can land
   * after the first word; the view must redraw then, not wait for the next.
   */
  it("redraws when a phone learns which connection is its own", async () => {
    phoneBuild();
    const { seen, stop, owner } = await watching();
    emit({ payload: word(7) });
    const before = drawn(seen);

    owner.rememberMyConnection(7);

    expect([before, drawn(seen)]).toEqual([
      { held: "them", device: "iPhone", connection: 7 },
      { held: "me" },
    ]);
    stop();
  });

  it("clears at once when the desktop says the link let it go", async () => {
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
    // reports the neighbour's owner does report this terminal's own answer.
    await vi.waitFor(() => expect(seen).toHaveLength(1));

    expect(seen).toEqual([{ held: "nobody" }]);
    stop();
  });

  it("stops listening when the view goes", async () => {
    const { seen, stop, owner } = await watching();
    emit({ payload: word(3) });
    const had = seen.length;
    const listening = ipc.listening(OWNER_EVENT);

    stop();
    owner.rememberMyConnection(3);
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBe(listening - 1),
    );
    emit({ payload: word(5) });

    expect(seen).toHaveLength(had);
  });

  /**
   * One PTY, one size: the side that does NOT own the terminal has no other
   * way to learn its grid moved, so the size rides the word that moves it.
   * Zero cells is not a grid and is read as no size rather than applied.
   */
  it("carries the size the PTY is at and reads a zero grid as none", async () => {
    const owner = await import("./terminalOwner");
    const seen: unknown[] = [];
    const stop = owner.watchOwnership(PTY, (w) => seen.push(w?.size ?? null));

    emit({ payload: { ...word(3), size: { cols: 43, rows: 28 } } });
    emit({ payload: { ...word(3), size: { cols: 0, rows: 28 } } });
    emit({ payload: word(3) });

    expect(seen).toEqual([{ cols: 43, rows: 28 }, null, null]);
    stop();
  });

  it("answers whether a device that is not this one owns the terminal", async () => {
    const owner = await import("./terminalOwner");

    expect(
      [word(3), word(0, "this Mac"), word(null)].map((w) =>
        owner.ownedByAnother({ ...w, size: null }),
      ),
    ).toEqual([true, false, false]);
  });

  /**
   * Measured on a simulator: the phone's own terminals stayed three rows short
   * once the font notice went. A phone learns its own connection only from a
   * mirror's attach, so a terminal nobody had used read as the computer's,
   * and the phone stopped sizing its own grid from the first word.
   */
  it("leaves a terminal nobody has used to the phone that opened it", async () => {
    phoneBuild();
    const owner = await import("./terminalOwner");
    const nobody = { ...word(null), size: null };
    const before = [owner.ownedByAnother(null), owner.ownedByAnother(nobody)];

    owner.rememberMyConnection(7);

    expect([
      ...before,
      owner.ownedByAnother(nobody),
      owner.ownedByAnother({ ...word(0, "this Mac"), size: null }),
      owner.ownedByAnother({ ...word(9, "iPad"), size: null }),
      owner.ownedByAnother({ ...word(7), size: null }),
    ]).toEqual([false, false, false, true, true, false]);
  });

  it("takes the terminal by the desktop's own command, never by a guess", async () => {
    const { owner } = await watching();
    await owner.takeTerminal(PTY);

    expect(invoke.mock.calls.filter((c) => c[0] === "terminal_take")).toEqual([
      ["terminal_take", { id: PTY }],
    ]);
  });

  /** An owner event lost to a dropped link must not leave the blur up. */
  it("draws the take's own answer, with no owner event", async () => {
    phoneBuild();
    const { seen, stop, owner } = await watching();
    owner.rememberMyConnection(7);
    emit({ payload: word(null) });
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_take" ? word(7) : null,
    );

    await owner.takeTerminal(PTY);

    expect(drawn(seen)).toEqual({ held: "me" });
    stop();
  });

  it("reads the owner again when the link comes back", async () => {
    phoneBuild();
    const { seen, stop, owner } = await watching();
    const link = await import("@/lib/remote/linkStatus");
    owner.rememberMyConnection(7);
    emit({ payload: word(null) });
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(7) : null,
    );

    link.setLinkStatus("lost");
    link.setLinkStatus("live");

    await vi.waitFor(() => expect(drawn(seen)).toEqual({ held: "me" }));
    stop();
  });

  /**
   * Control is the terminal's, not the link's (DL-660). A phone that held it
   * comes back on a new connection; the desktop moves its control onto that
   * connection as the phone attaches. The word saying so can be lost with the
   * old link, or read before the attach, so the phone reads again once it
   * knows its new connection — never "Desktop has control" of its own terminal.
   */
  it("shows a phone its own control after it reconnects", async () => {
    phoneBuild();
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(7) : null,
    );
    const { seen, stop, owner } = await watching();
    const link = await import("@/lib/remote/linkStatus");
    owner.rememberMyConnection(7);
    await vi.waitFor(() => expect(drawn(seen)).toEqual({ held: "me" }));

    // The link comes back and is read before the new attach: the word still
    // names the old connection.
    const reads = () =>
      invoke.mock.calls.filter((c) => c[0] === "terminal_owner").length;
    // The mount read, and the read on learning the first connection.
    await vi.waitFor(() => expect(reads()).toBe(2));
    link.setLinkStatus("lost");
    link.setLinkStatus("live");
    await vi.waitFor(() => expect(reads()).toBe(3));
    // The new attach: the desktop has moved control onto connection 12, and
    // its word about that went with the old link.
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(12) : null,
    );
    owner.rememberMyConnection(12);

    await vi.waitFor(() => expect(reads()).toBe(4));
    await vi.waitFor(() => expect(drawn(seen)).toEqual({ held: "me" }));
    expect(seen).not.toContainEqual({
      held: "them",
      device: "Desktop",
      connection: 0,
    });
    stop();
  });

  /**
   * A phone opens a terminal and its view reads the owner at once, before its
   * attach: nobody has it yet, so the read says so. The attach gives the phone
   * control (DL-657), and the word saying so can reach the phone before its
   * listener is up. Its first connection is no reconnect, but it is the
   * first moment the phone can read its own control, so it reads again.
   */
  it("shows a phone its control of a terminal it just opened", async () => {
    phoneBuild();
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(null) : null,
    );
    const { seen, stop, owner } = await watching();
    const reads = () =>
      invoke.mock.calls.filter((c) => c[0] === "terminal_owner").length;
    await vi.waitFor(() => expect(seen).toHaveLength(1));
    // The attach has given this phone control; its word went unheard.
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "terminal_owner" ? word(7, "iPhone", null) : null,
    );

    owner.rememberMyConnection(7);

    await vi.waitFor(() => expect(reads()).toBe(2));
    await vi.waitFor(() => expect(drawn(seen)).toEqual({ held: "me" }));
    stop();
  });
});
