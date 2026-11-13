// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => {
  const invoke = vi.fn();
  const callbacks = new Map<number, (m: unknown) => void>();
  let next = 1;
  return {
    invoke,
    callbacks,
    transformCallback(fn: (m: unknown) => void): number {
      const id = next++;
      callbacks.set(id, fn);
      return id;
    },
    reset() {
      invoke.mockReset();
      callbacks.clear();
    },
  };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauri.invoke,
  transformCallback: tauri.transformCallback,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

import {
  clearLinkNotices,
  endPairing,
  linkNotices,
  onLinkNotices,
  setLinkStatus,
} from "@/lib/remote/linkStatus";
import {
  DesktopSessionsMalformed,
  desktopSession,
  heldBy,
  heldByOther,
  holderWord,
  listDesktopSessions,
  parseHeld,
  pastWaitLimit,
  thisDevice,
} from "./desktopSession";

const PTY = 7;

/**
 * The desktop's attach reply: its size and the declared resend limit, and
 * nothing about who may type.
 */
function mine() {
  return { cols: 80, rows: 24, typingWaitLimitMs: 10_000 };
}

/** `Held`'s Display in `src-tauri/src/modules/remote/share.rs`. */
function held(ms: number): string {
  return `session_held: pty ${PTY} is being typed on by "this Mac" (connection 0); held_for=typing; retry_after_ms=${ms}`;
}

function typedBytes(): string[] {
  return writes().map((c) => new TextDecoder().decode(c[1] as Uint8Array));
}

function attaches(): unknown[][] {
  return tauri.invoke.mock.calls.filter((c) => c[0] === "remote_pty_attach");
}

function writes(): unknown[][] {
  return tauri.invoke.mock.calls.filter((c) => c[0] === "pty_write");
}

function callbackOf(args: unknown): (m: unknown) => void {
  const channel = (args as { onData?: string } | undefined)?.onData;
  const id = Number(String(channel).replace("__CHANNEL__:", ""));
  const fn = tauri.callbacks.get(id);
  if (!fn) throw new Error(`no stream callback for channel ${id}`);
  return fn;
}

/** The stream callback the newest attach registered. */
function stream(): (m: unknown) => void {
  const all = attaches();
  return callbackOf(all[all.length - 1]?.[1]);
}

/** Every attach's pty id, oldest first. */
function attachedIds(): unknown[] {
  return attaches().map((c) => (c[1] as { id: unknown }).id);
}

/** Every live attach's stream callback, oldest first. */
function streams(): ((m: unknown) => void)[] {
  return attaches().map((c) => callbackOf(c[1]));
}

async function settle(): Promise<void> {
  for (let i = 0; i < 4; i++) await Promise.resolve();
}

/** Every session listens on the link's module-scope status, so none may outlive its test. */
const open: ReturnType<typeof desktopSession>[] = [];

function session(device = "iPhone") {
  const made = desktopSession(device);
  open.push(made);
  return made;
}

beforeEach(() => {
  tauri.reset();
  setLinkStatus("connecting");
  setLinkStatus("live");
});

afterEach(() => {
  for (const s of open.splice(0)) s.connection.close();
  clearLinkNotices();
});

/** Every line the link band holds, or null for none. */
function linkNotice(): string | null {
  const lines = linkNotices();
  return lines.length === 0 ? null : lines.join("\n");
}

/** A drop the link caused: said where the link is, and never in the grid. */
const LINK_DROP = `Typing in Terminal ${PTY} was not sent: the link was away longer than`;

/** Phone copy carries no raw setting key: a reader cannot act on one. */
const RAW_KEY = /typing_wait_limit|remote_terminal\.|`/;

describe("desktop session over the phone's link", () => {
  it("accepts hundreds of replay sizes with duplicate and end offsets", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const closes: unknown[] = [];
    const received: unknown[] = [];
    connection.on("close", (info) => closes.push(info));
    connection.on("frame", (frame) => {
      if (frame.kind === "replay-sizes") received.push(...frame.sizes);
    });
    connection.attach(PTY);
    await settle();
    const sizes = Array.from({ length: 500 }, (_, n) => [
      Math.floor(n / 2) * 8192,
      126,
      60 + (n % 2),
    ]);
    stream()({ index: 0, message: { replay: "sizes", sizes } });
    expect(closes).toEqual([]);
    expect(received).toEqual(
      sizes.map(([at, cols, rows]) => ({ at, cols, rows })),
    );
  });

  it("keeps attached and names a malformed replay size history without raw wire text", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const closes: unknown[] = [];
    const errors: unknown[] = [];
    const output: string[] = [];
    connection.on("close", (info) => closes.push(info));
    connection.on("error", (error) => errors.push(error));
    connection.on("frame", (frame) => {
      if (frame.kind === "output")
        output.push(new TextDecoder().decode(frame.data));
    });
    connection.attach(PTY);
    await settle();
    const sizes: unknown[] = Array.from({ length: 500 }, (_, n) => [
      1_900_000 + n * 4096,
      126,
      60 + (n % 2),
    ]);
    sizes[250] = [2_924_000, 126, null];
    stream()({ index: 0, message: { replay: "sizes", sizes } });
    stream()({
      index: 1,
      message: new TextEncoder().encode("still live").buffer,
    });
    expect(closes).toEqual([]);
    expect(errors).toEqual([]);
    expect(output.join("")).toContain("still live");
    expect(output.join("")).toContain("Resize history entry 250");
    expect(output.join("")).toContain("[2924000,126,null]");
    expect(output.join("")).not.toMatch(/remote_pty_attach|"replay"/);
  });

  it.each(
    [
      undefined,
      "x".repeat(100_000),
      [[0, 80, -1]],
      [[Number.MAX_SAFE_INTEGER + 1, 80, 24]],
      [
        [
          0,
          80,
          {
            toJSON: () => {
              throw new Error("must not serialize");
            },
          },
        ],
      ],
      [[0, 80, 1n]],
      [[0, 80, Array.from({ length: 100_000 }, () => [null])]],
    ].map((sizes) => ({ sizes })),
  )("bounds malformed resize diagnostics and continues (%#)", async ({
    sizes,
  }) => {
    tauri.invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "remote_pty_attach" ? mine() : null),
    );
    const { connection } = session();
    const output: string[] = [];
    connection.on("frame", (frame) => {
      if (frame.kind === "output")
        output.push(new TextDecoder().decode(frame.data));
    });
    connection.attach(PTY);
    await settle();
    expect(() =>
      stream()({ index: 0, message: { replay: "sizes", sizes } }),
    ).not.toThrow();
    stream()({ index: 1, message: new TextEncoder().encode("live").buffer });
    expect(output).toHaveLength(2);
    expect(output[0]).toContain("Resize history entry 0");
    expect(output[0].length).toBeLessThan(300);
    expect(output[1]).toBe("live");
  });

  it("keeps resize diagnostics ordered and preserves unknown-frame refusal", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "remote_pty_attach" ? mine() : null),
    );
    for (const bad of ["short", [1, 80], [1, 80, 24, 4], [1, 80, -1]]) {
      const { connection } = session();
      const events: string[] = [];
      connection.on("frame", (frame) =>
        events.push(
          frame.kind === "output"
            ? new TextDecoder().decode(frame.data)
            : frame.kind,
        ),
      );
      connection.attach(PTY);
      await settle();
      let index = 0;
      const send = (message: unknown) => stream()({ index: index++, message });
      send({ replay: "begin", truncated: false });
      send({ replay: "sizes", sizes: [[0, 80, 24], bad] });
      expect(events).toEqual(["replay-begin"]);
      send({ replay: "end" });
      expect(events[1]).toBe("replay-end");
      expect(events[2]).toContain("Resize history entry 1");
      expect(events[2]).toContain(JSON.stringify(bad));
      send({ replay: "sizes", sizes: "after-end" });
      expect(events[3]).toContain('"after-end"');
      send(new TextEncoder().encode("live").buffer);
      send({ replay: "sizes", sizes: "after-live" });
      expect(events[4]).toBe("live");
      expect(events[5]).toContain('"after-live"');
      expect(connection.state).toBe("attached");
      connection.close();
    }
    for (const message of [null, undefined, { unknown: true }]) {
      const { connection } = session();
      const errors: unknown[] = [];
      connection.on("error", (error) => errors.push(error));
      connection.attach(PTY);
      await settle();
      expect(() => stream()({ index: 0, message })).not.toThrow();
      expect(connection.state).toBe("closed");
      expect(errors).toHaveLength(1);
    }
  });

  it("reattaches the pty when the link returns, and typing works again", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const closes: unknown[] = [];
    connection.on("close", (info) => closes.push(info));
    connection.attach(PTY);
    await settle();
    expect(attaches()).toHaveLength(1);

    // The phone locks: the native lock closes the link, so the desktop's
    // channel ends with it.
    setLinkStatus("lost");
    stream()({ end: true, index: 0 });
    expect(closes).toEqual([]);
    expect(connection.state).toBe("attached");

    // The unlock re-dials, and nothing the user does drives the reattach.
    setLinkStatus("live");
    await settle();
    expect(attaches()).toHaveLength(2);
    expect(attaches()[1][1]).toMatchObject({ id: PTY, device: "iPhone" });

    connection.sendInput("ls\r");
    expect(writes()).toHaveLength(1);
  });

  // A view says whether its screen is the terminal as it is now. The link
  // being up is not that: until the attach over a NEW link has answered,
  // nothing the desktop prints reaches this view, and a pane that read the
  // link dot alone would look live over a screen from the link before.
  it("says it is streaming only while its own attach over the live link has answered", async () => {
    let answer: (v: unknown) => void = () => {};
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? new Promise((resolve) => {
            answer = resolve;
          })
        : Promise.resolve(null),
    );
    const { connection } = session();
    const said: boolean[] = [];
    connection.onStreaming?.((s) => said.push(s));
    expect(connection.streaming).toBe(false);

    connection.attach(PTY);
    await settle();
    // Asked, not yet answered.
    expect([connection.streaming, said]).toEqual([false, []]);
    answer(mine());
    await settle();
    expect([connection.streaming, said]).toEqual([true, [true]]);

    setLinkStatus("lost");
    stream()({ end: true, index: 0 });
    expect([connection.streaming, said]).toEqual([false, [true, false]]);

    // The link is back and the dot says so; this view is still not live until
    // its own attach lands.
    setLinkStatus("live");
    await settle();
    expect(attaches()).toHaveLength(2);
    expect([connection.streaming, said]).toEqual([false, [true, false]]);
    // A frame can overtake the reply, and is just as much the stream arriving.
    stream()({ message: { size: { cols: 80, rows: 24 } }, index: 0 });
    expect([connection.streaming, said]).toEqual([true, [true, false, true]]);

    // An ended view is not "streaming" either, and says so once.
    connection.close();
    expect([connection.streaming, said]).toEqual([
      false,
      [true, false, true, false],
    ]);
  });

  // The phone can hold several desktop terminals at once, and a drop takes the
  // whole socket with it. Each one owns its own pty, so each owes its own
  // reattach: one session speaking for the others would point every tab at one
  // shell.
  it("reattaches every open session to its own pty when the link returns", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const ids = [3, 11, 7];
    const made = ids.map((id) => {
      const s = session(`iPhone ${id}`);
      s.connection.attach(id);
      return s;
    });
    await settle();
    expect(attachedIds()).toEqual(ids);

    // Every channel dies with the socket, and none of those ends is a desktop
    // session closing.
    setLinkStatus("lost");
    for (const end of streams()) end({ end: true, index: 0 });
    expect(made.map((s) => s.connection.state)).toEqual([
      "attached",
      "attached",
      "attached",
    ]);

    setLinkStatus("live");
    await settle();
    expect(attachedIds()).toEqual([...ids, ...ids]);

    // And each types on its own pty over the stream it just got back.
    for (const [i, s] of made.entries())
      s.connection.sendInput(`on ${ids[i]}\r`);
    expect(writes().map((c) => c[2])).toEqual(
      ids.map((id) => ({ headers: { "x-pty-id": String(id) } })),
    );
    expect(typedBytes()).toEqual(ids.map((id) => `on ${id}\r`));
  });

  // A keystroke typed across a drop is the user's, and the link coming
  // back is what it was waiting for. Painting "that reached no shell" and
  // eating it loses work the phone was holding anyway.
  it("holds what was typed while the link was away and lands it in order on the way back", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    connection.sendInput("l");
    connection.sendInput("s\r");
    const whileDown = typedBytes();

    setLinkStatus("live");
    await settle();

    expect([whileDown, typedBytes(), connection.state]).toEqual([
      [],
      ["l", "s\r"],
      "attached",
    ]);
  });

  it("says so and stays alive when the link never comes back inside the declared wait", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const painted: string[] = [];
    const closes: unknown[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.on("close", (info) => closes.push(info));
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    connection.sendInput("x");
    await vi.advanceTimersByTimeAsync(9_999);
    const silent = [painted.join(""), linkNotice()];
    await vi.advanceTimersByTimeAsync(2);
    await settle();

    expect([
      silent,
      painted.join(""),
      linkNotice(),
      closes,
      connection.state,
    ]).toEqual([
      ["", null],
      "",
      `Typing in Terminal ${PTY} was not sent: the link was away longer than the 10s the desktop holds typing for.`,
      [],
      "attached",
    ]);
    vi.useRealTimers();
  });

  // No declared bound with the link away is still the link's doing, so it is
  // said where the link is too.
  it("says a link-away drop with no declared wait where the link is, not in the grid", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve({ cols: 80, rows: 24 })
        : Promise.resolve(null),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    connection.sendInput("x");
    await settle();

    expect([painted.join(""), linkNotice()]).toEqual([
      "",
      `Typing in Terminal ${PTY} was not sent: the link went away, and the desktop sets no time to hold typing for.`,
    ]);
  });

  // Until the desktop answers the attach, a missing limit is one it has not
  // said yet. Calling that "declared none" tells the reader something false
  // about a desktop that may well have declared it.
  it("never says the desktop declared no wait before the desktop has answered", async () => {
    let answer: ((v: unknown) => void) | null = null;
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? new Promise((resolve) => {
            answer = resolve;
          })
        : Promise.reject(held(120)),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    // Typed before the answer: nothing is written against terms not yet known.
    connection.sendInput("x");
    await settle();
    const beforeAnswer = writes().length;

    setLinkStatus("lost");
    await settle();

    expect([beforeAnswer, painted.join(""), linkNotice()]).toEqual([
      0,
      "",
      `Typing in Terminal ${PTY} was not sent: the link went away before the desktop said how long to hold typing.`,
    ]);
    expect(answer).not.toBe(null);
  });

  // The answer is what releases typing held for it, in order.
  it("writes what was typed before the attach answered once it answers", async () => {
    let answer: ((v: unknown) => void) | null = null;
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? new Promise((resolve) => {
            answer = resolve;
          })
        : Promise.resolve(null),
    );
    const { connection } = session();
    connection.attach(PTY);
    connection.sendInput("l");
    connection.sendInput("s\r");
    await settle();
    const beforeAnswer = typedBytes();

    (answer as ((v: unknown) => void) | null)?.(mine());
    await settle();
    await settle();

    expect([beforeAnswer, typedBytes()]).toEqual([[], ["l", "s\r"]]);
  });

  // Two mirrored terminals each lose their own typing; one line per terminal,
  // named, so the second drop never hides the first.
  it("names each terminal whose typing the link dropped, and keeps both", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve({ cols: 80, rows: 24 })
        : Promise.resolve(null),
    );
    const a = session();
    const b = session();
    a.connection.attach(3);
    b.connection.attach(11);
    await settle();

    setLinkStatus("lost");
    a.connection.sendInput("x");
    b.connection.sendInput("y");
    await settle();

    expect(linkNotices()).toEqual([
      "Typing in Terminal 3 was not sent: the link went away, and the desktop sets no time to hold typing for.",
      "Typing in Terminal 11 was not sent: the link went away, and the desktop sets no time to hold typing for.",
    ]);
  });

  // A re-pair inside the declared wait is the case: the old session's clock
  // must not post under the new desktop, and what it queued must not reach the
  // new desktop's terminal that happens to carry the same number.
  it("ends with the pairing: its armed wait never posts, and it never reattaches", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const closes: unknown[] = [];
    connection.on("close", (info) => closes.push(info));
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    connection.sendInput("x");
    await vi.advanceTimersByTimeAsync(5_000);
    endPairing();
    await vi.advanceTimersByTimeAsync(10_000);
    const afterWait = linkNotices();
    setLinkStatus("live");
    await settle();

    expect([
      afterWait,
      linkNotices(),
      connection.state,
      closes,
      attaches().length,
      writes().length,
    ]).toEqual([
      [],
      [],
      "closed",
      [
        {
          kind: "normal",
          code: 1000,
          reason: "this device is no longer paired with that desktop",
        },
      ],
      1,
      0,
    ]);
    vi.useRealTimers();
  });

  // A write already in flight when the pairing ends fails later, once the old
  // link is gone. What it held ended with the pairing, so its failure may not
  // arm a new wait that posts under the next desktop.
  it("posts nothing when a write in flight at the pairing's end fails afterwards", async () => {
    vi.useFakeTimers();
    let refuseWrite: ((e: unknown) => void) | null = null;
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : new Promise((_, reject) => {
            refuseWrite = reject;
          }),
    );
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    setLinkStatus("lost");
    endPairing();
    (refuseWrite as ((e: unknown) => void) | null)?.("link gone");
    await settle();
    await vi.advanceTimersByTimeAsync(20_000);

    expect([writes().length, connection.state, linkNotices()]).toEqual([
      1,
      "closed",
      [],
    ]);
    vi.useRealTimers();
  });

  // Dismiss clears the lines; it is not the pairing ending, so a session it
  // leaves attached still says what it drops afterwards.
  it("keeps a session attached, and speaking, through a Dismiss", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve({ cols: 80, rows: 24 })
        : Promise.resolve(null),
    );
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    connection.sendInput("x");
    await settle();
    clearLinkNotices();
    connection.sendInput("y");
    await settle();

    expect([connection.state, linkNotices().length]).toEqual(["attached", 1]);
  });

  it("still ends the session when the desktop closes it on a live link", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const closes: unknown[] = [];
    connection.on("close", (info) => closes.push(info));
    connection.attach(PTY);
    await settle();
    stream()({ end: true, index: 0 });
    expect(closes).toHaveLength(1);
    expect(connection.state).toBe("closed");
  });

  // The switch the developer asked for: the Mac typed, so the phone's own
  // keystrokes wait out the hold and then land themselves, in order, with
  // nothing to press and nothing lost.
  it("resends what the Mac held off, in order, once the named wait is up", async () => {
    vi.useFakeTimers();
    let refuse = true;
    tauri.invoke.mockImplementation((cmd: string) => {
      if (cmd === "remote_pty_attach") return Promise.resolve(mine());
      return refuse ? Promise.reject(held(120)) : Promise.resolve(null);
    });
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("a");
    await settle();
    connection.sendInput("b");
    await settle();
    // One attempt for "a"; "b" is queued behind it rather than racing it.
    expect(typedBytes()).toEqual(["a"]);

    refuse = false;
    await vi.advanceTimersByTimeAsync(119);
    expect(typedBytes()).toEqual(["a"]);
    await vi.advanceTimersByTimeAsync(2);
    await settle();
    expect(typedBytes()).toEqual(["a", "a", "b"]);
    vi.useRealTimers();
  });

  it("says so rather than holding keystrokes for ever when the wait never ends", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(1000)),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    // Past the 10 s limit, inside the last 1 s hold: the band goes with it.
    await vi.advanceTimersByTimeAsync(10_500);
    await settle();

    // Said in the band, where it can be read, never in the covered grid.
    expect([painted.join(""), linkNotice()]).toEqual([
      "",
      `Typing in Terminal ${PTY} was not sent. Your computer is typing. Try again.`,
    ]);
    vi.useRealTimers();
  });

  /**
   * The band says what the cover says for the same refusal, never a count of
   * seconds nobody waited: a first refusal whose hold is already past the
   * limit was waited out for no time at all, and "typing for 0s" says the
   * holder stopped. It goes once that refusal stops being true: the hold is
   * over, or the holder's computer went away (quit, relaunch).
   */
  it("says the cover's words in the band, and takes the band down when the hold is over", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(30_000)),
    );
    const { refusalText } = await import("./desktopSession");
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    const said = linkNotice();
    await vi.advanceTimersByTimeAsync(29_999);
    const during = linkNotice();
    await vi.advanceTimersByTimeAsync(2);
    const after = linkNotice();

    expect([said, during, after]).toEqual([
      `Typing in Terminal ${PTY} was not sent. ${refusalText(held(30_000))}`,
      said,
      null,
    ]);
    expect(said).not.toMatch(/\d+s\b/);
    vi.useRealTimers();
  });

  it("takes the band down when the holder's computer goes away, and keeps a later line", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(30_000)),
    );
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    const said = linkNotice();
    // The computer quits: the link drops, and its hold went with it.
    setLinkStatus("lost");
    const gone = linkNotice();
    // A later line about the same terminal is not the hold's to take down.
    setLinkStatus("live");
    await settle();
    connection.sendInput("y");
    await settle();
    const again = linkNotice();
    const { sayTerminalNotice } = await import("@/lib/remote/linkStatus");
    sayTerminalNotice(`pty:${PTY}`, "a later line", null);
    await vi.advanceTimersByTimeAsync(31_000);

    expect([said !== null, gone, again !== null, linkNotice()]).toEqual([
      true,
      null,
      true,
      "a later line",
    ]);
    vi.useRealTimers();
  });

  /**
   * The band and the cover say one refusal: one record, one clock, one set of
   * words. A tap the cover sees refused later is the newer refusal, so the
   * band keeps to its clock, and both go at the same moment.
   */
  it("says the cover's own standing refusal, and goes on the cover's clock", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(30_000)),
    );
    const standing = await import("@/modules/terminal/lib/heldRefusal");
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    const first = [standing.heldRefusal(PTY), linkNotice()];
    // A tap on the cover, refused under another device's newer hold.
    const tap = `session_held: pty ${PTY} was just opened by "iPad" (connection 4); held_for=opened; retry_after_ms=50000`;
    const { refusalText } = await import("./desktopSession");
    standing.sayHeldRefusal(PTY, refusalText(tap), 50_000);
    const renewed = [standing.heldRefusal(PTY), linkNotice()];
    await vi.advanceTimersByTimeAsync(49_999);
    const during = [standing.heldRefusal(PTY), linkNotice()];
    await vi.advanceTimersByTimeAsync(2);
    const after = [standing.heldRefusal(PTY), linkNotice()];

    expect({ first, renewed, during, after }).toEqual({
      first: [
        "Your computer is typing. Try again.",
        `Typing in Terminal ${PTY} was not sent. Your computer is typing. Try again.`,
      ],
      renewed: [
        "iPad just opened this terminal. Try again.",
        `Typing in Terminal ${PTY} was not sent. iPad just opened this terminal. Try again.`,
      ],
      during: renewed,
      after: [null, null],
    });
    vi.useRealTimers();
  });

  // Typing that goes through proves no hold stands any more: a band still
  // saying "Try again." over a terminal that took the keystroke is false.
  it("takes the band down once typing goes through", async () => {
    vi.useFakeTimers();
    let refuse = true;
    tauri.invoke.mockImplementation((cmd: string) => {
      if (cmd === "remote_pty_attach") return Promise.resolve(mine());
      return refuse ? Promise.reject(held(30_000)) : Promise.resolve(null);
    });
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    const said = linkNotice();
    refuse = false;
    connection.sendInput("y");
    await settle();
    const { heldRefusal } = await import("@/modules/terminal/lib/heldRefusal");

    expect([
      said !== null,
      typedBytes(),
      linkNotice(),
      heldRefusal(PTY),
    ]).toEqual([true, ["x", "y"], null, null]);
    vi.useRealTimers();
  });

  // The terminal ended: nothing holds it, and a line about typing into it
  // would outlive it.
  it("takes the band down when the session ends", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(30_000)),
    );
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    const said = linkNotice();
    stream()({ end: true, index: 0 });
    const { heldRefusal } = await import("@/modules/terminal/lib/heldRefusal");

    expect([
      said !== null,
      connection.state,
      linkNotice(),
      heldRefusal(PTY),
    ]).toEqual([true, "closed", null, null]);
    vi.useRealTimers();
  });

  /**
   * A hold the opener of a terminal makes is no typing, so a keystroke it
   * outlasts is dropped under words that say the terminal was just opened.
   * The reason is the refusal's `held_for` field.
   */
  it("says the terminal was just opened, not typed in, when it drops the typing", async () => {
    vi.useFakeTimers();
    const opened = `session_held: pty ${PTY} was just opened by "iPad" (connection 4); held_for=opened; retry_after_ms=1000`;
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(opened),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    // Past the 10 s limit, inside the last 1 s hold: the band goes with it.
    await vi.advanceTimersByTimeAsync(10_500);
    await settle();

    const shown = linkNotice() ?? "";
    expect([
      parseHeld(opened),
      shown.includes("iPad just opened this terminal"),
      shown.includes("typing for"),
      painted.join(""),
    ]).toEqual([
      {
        device: "iPad",
        connection: 4,
        heldFor: "opened",
        retryAfterMs: 1000,
      },
      true,
      false,
      "",
    ]);
    vi.useRealTimers();
  });

  /**
   * An opener's hold has no clock on the band, which no cover carries here:
   * its words go at the person's next act, and only then. Going to another
   * tab or terminal is one; typing that goes through is another.
   */
  it("takes clock-less words in the band down at the person's next act, never on a clock", async () => {
    vi.useFakeTimers();
    let refuse = true;
    const opened = `session_held: pty ${PTY} was just opened by "iPad" (connection 4); held_for=opened; retry_after_ms=1000`;
    tauri.invoke.mockImplementation((cmd: string) => {
      if (cmd === "remote_pty_attach") return Promise.resolve(mine());
      return refuse ? Promise.reject(opened) : Promise.resolve(null);
    });
    const standing = await import("@/modules/terminal/lib/heldRefusal");
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await vi.advanceTimersByTimeAsync(10_500);
    await settle();
    const said = linkNotice();
    await vi.advanceTimersByTimeAsync(60_000);
    const aMinuteOn = linkNotice();
    // The person goes to another terminal.
    standing.clearUnclockedRefusal(PTY);
    const moved = [linkNotice(), standing.heldRefusal(PTY)];
    // Refused again, then typing goes through.
    connection.sendInput("y");
    await vi.advanceTimersByTimeAsync(10_500);
    await settle();
    const again = linkNotice();
    refuse = false;
    connection.sendInput("z");
    await settle();

    expect({
      said,
      aMinuteOn,
      moved,
      again,
      through: [linkNotice(), standing.heldRefusal(PTY)],
    }).toEqual({
      said: `Typing in Terminal ${PTY} was not sent. iPad just opened this terminal. Try again.`,
      aMinuteOn: said,
      moved: [null, null],
      again: said,
      through: [null, null],
    });
    vi.useRealTimers();
  });

  /**
   * The desktop names itself in a refusal by a Rust label; dropped typing
   * names it by the word every view uses for it, as a refused take does
   * (`refusalText`, which reads the same `holderWord`, DL-685 item 4).
   */
  it("names the computer one way when it drops typing the computer held off", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(1000)),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    // Past the 10 s limit, inside the last 1 s hold: the band goes with it.
    await vi.advanceTimersByTimeAsync(10_500);
    await settle();

    const shown = linkNotice() ?? "";
    expect([
      shown.includes("Your computer is typing."),
      shown.includes("this Mac"),
      holderWord(held(1000)),
      painted.join(""),
    ]).toEqual([true, false, "Your computer", ""]);
    vi.useRealTimers();
  });

  /**
   * The desktop labels CONNECTIONS, not devices, so the holder it names can be
   * a phone that reconnected or a second view from this one — carrying the
   * reader's own name. A line telling you your own phone holds the terminal is
   * worse than one that names nobody.
   */
  // An iPad asks for desktop pages by calling itself a Mac, and the computer's
  // owner was asked to allow a phone named "MacIntel".
  it("names an iPad an iPad, and a Mac's own platform stays as it is", () => {
    const set = (platform: string, touches: number) => {
      vi.stubGlobal("navigator", { platform, maxTouchPoints: touches });
      return thisDevice();
    };
    try {
      expect([
        set("MacIntel", 5),
        set("MacIntel", 0),
        set("iPhone", 5),
        set("iPad", 5),
        set("  ", 0),
      ]).toEqual(["iPad", "MacIntel", "iPhone", "iPad", "device"]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("never names this reader's own device as the holder", async () => {
    const own = thisDevice();
    const byMe = `session_held: pty ${PTY} is being typed on by ${JSON.stringify(own)} (connection 4); held_for=typing; retry_after_ms=9`;

    expect([heldBy(byMe), heldByOther(byMe), heldByOther(held(9))]).toEqual([
      own,
      null,
      "this Mac",
    ]);
  });

  it("says someone else, not this phone's own name, when it drops the typing", async () => {
    const own = thisDevice();
    const byMe = `session_held: pty ${PTY} is being typed on by ${JSON.stringify(own)} (connection 4); held_for=typing; retry_after_ms=11000`;
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(byMe),
    );
    const { connection } = session(own);
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();

    const shown = linkNotice() ?? "";
    expect([
      shown.includes("Someone else is typing."),
      shown.includes(own),
      painted.join(""),
    ]).toEqual([true, false, ""]);
  });

  // The limit bounds what one keystroke is held for IN TOTAL. Held first by
  // the Mac's burst and then by the link going away, it must still go at the
  // declared limit: a fresh window per reason holds the same keystroke for as
  // many limits as there are reasons.
  it("counts a burst hold and an away link against one limit for the same keystroke", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(6_000)),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    // 6 s of the 10 s limit is spent waiting out the Mac's burst.
    connection.sendInput("x");
    await settle();
    await vi.advanceTimersByTimeAsync(1_000);
    setLinkStatus("lost");

    // 3 999 ms more takes the total hold to 9 999 + 1 ms of the refusal's own
    // accounting: still inside the limit.
    await vi.advanceTimersByTimeAsync(3_999);
    const inside = linkNotice();
    await vi.advanceTimersByTimeAsync(2);
    await settle();

    expect([inside, painted.join(""), linkNotice()]).toEqual([
      null,
      "",
      expect.stringContaining(LINK_DROP),
    ]);
    vi.useRealTimers();
  });

  // The time an away link spent holding a keystroke is spent: it must still
  // count once the link is back and the Mac is the one holding it off.
  it("charges time the link was away to the keystroke once the link returns", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(5_001)),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    connection.sendInput("x");
    await vi.advanceTimersByTimeAsync(5_000);
    setLinkStatus("live");
    await settle();

    // 5 000 away + a 5 001 ms burst hold passes the declared 10 000.
    expect([painted.join(""), linkNotice()]).toEqual([
      "",
      expect.stringContaining(`Typing in Terminal ${PTY} was not sent.`),
    ]);
    vi.useRealTimers();
  });

  // The clock belongs to the keystroke, not to the link: an absence that held
  // nothing must cost the next keystroke nothing, or a phone that was in a
  // pocket drops the first thing typed after it comes out.
  it("charges nothing for an absence that held no keystroke", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    // Away for 9 s of the declared 10 s with nothing typed, then back.
    setLinkStatus("lost");
    await vi.advanceTimersByTimeAsync(9_000);
    setLinkStatus("live");
    await settle();

    // Away again, and only now one keystroke: its own hold starts here.
    setLinkStatus("lost");
    connection.sendInput("x");
    await vi.advanceTimersByTimeAsync(1_500);
    await settle();
    const duringAway = painted.join("");

    setLinkStatus("live");
    await settle();

    expect([duringAway, painted.join(""), typedBytes()]).toEqual([
      "",
      "",
      ["x"],
    ]);
    vi.useRealTimers();
  });

  // The same rule one path over: the queue can empty DURING an away window,
  // because a write already in flight when the link drops still lands. From
  // that moment the window is holding nothing, and time it keeps counting is
  // charged to whatever is typed next — dropping it early and saying it was
  // held for the whole declared limit when it was not.
  it("charges nothing for the part of an away window that held no keystroke", async () => {
    vi.useFakeTimers();
    const landings: (() => void)[] = [];
    tauri.invoke.mockImplementation((cmd: string) => {
      if (cmd === "remote_pty_attach") return Promise.resolve(mine());
      return new Promise<null>((resolve) => {
        landings.push(() => resolve(null));
      });
    });
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    // The write is in flight when the link drops, so the away clock arms with
    // that byte still at the head of the queue.
    connection.sendInput("a");
    await settle();
    setLinkStatus("lost");
    expect(typedBytes()).toEqual(["a"]);

    // It lands anyway; the queue is empty from here on.
    landings.shift()?.();
    await settle();

    // Nine seconds of the declared ten pass with nothing queued at all.
    await vi.advanceTimersByTimeAsync(9_000);
    const beforeTyping = linkNotice();

    // Only now is something typed, so its own hold starts here.
    connection.sendInput("b");
    await vi.advanceTimersByTimeAsync(9_999);
    const atLimit = linkNotice();
    await vi.advanceTimersByTimeAsync(2);
    await settle();

    expect([beforeTyping, atLimit, linkNotice(), painted.join("")]).toEqual([
      null,
      null,
      expect.stringContaining(LINK_DROP),
      "",
    ]);
    vi.useRealTimers();
  });

  // The bound is on the head keystroke's hold, so a later keystroke joining
  // the queue must not restart it: one window per keystroke holds the same
  // away link for ever and says nothing while it does.
  it("drops once at the bound while an away link keeps taking keystrokes", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    setLinkStatus("lost");
    const said: string[] = [];
    const off = onLinkNotices(() => {
      const now = linkNotice();
      if (now !== null) said.push(now);
    });
    let firstDropAtMs: number | null = null;
    try {
      for (let second = 0; second < 20; second++) {
        connection.sendInput("x");
        await vi.advanceTimersByTimeAsync(1_000);
        if (firstDropAtMs === null && said.length > 0) {
          firstDropAtMs = (second + 1) * 1_000;
        }
      }
      await settle();
    } finally {
      off();
    }

    expect([firstDropAtMs, said.length, painted.join("")]).toEqual([
      11_000,
      1,
      "",
    ]);
    vi.useRealTimers();
  });

  // The server closes a viewer only once `waited > limit`; the phone must
  // agree at exactly the limit or the two disagree about the same keystroke.
  it("still holds a keystroke whose wait reaches the limit exactly, and drops it past", async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(held(5_000)),
    );
    const { connection } = session();
    const painted: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.attach(PTY);
    await settle();

    connection.sendInput("x");
    await settle();
    // Two 5 000 ms refusals: the second lands the total on 10 000 exactly.
    await vi.advanceTimersByTimeAsync(5_001);
    await settle();
    const atLimit = [linkNotice(), typedBytes().length] as const;

    // The third pushes the total past it.
    await vi.advanceTimersByTimeAsync(5_001);
    await settle();

    expect([atLimit[0], atLimit[1], linkNotice(), painted.join("")]).toEqual([
      null,
      2,
      expect.stringContaining(`Typing in Terminal ${PTY} was not sent.`),
      "",
    ]);
    vi.useRealTimers();
  });

  // The same predicate the desktop applies in `past_wait_limit`, at the same
  // three points: a limit both sides read differently drops or holds the
  // keystroke on one side only.
  it("permits a hold of exactly the limit and refuses one past it", () => {
    expect([
      pastWaitLimit(9_999, 10_000),
      pastWaitLimit(10_000, 10_000),
      pastWaitLimit(10_001, 10_000),
    ]).toEqual([false, false, true]);
  });

  it("raises a refusal that is not a wait instead of only painting it", async () => {
    const refusal =
      "pty_write: pty 7 belongs to the desktop; a phone reaches it only by attaching";
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.reject(refusal),
    );
    const { connection } = session();
    const painted: string[] = [];
    const errors: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.on("error", (e) => errors.push(e.message));
    connection.attach(PTY);
    await settle();
    connection.sendInput("x");
    await settle();

    expect(painted.join("")).toContain("typing refused");
    expect(errors.join("")).toContain(refusal);
  });

  // The phone's OWN burst: nothing holds it off, so the only thing that can
  // reorder it is this side sending the next chunk before the last landed.
  it("sends its own burst one chunk at a time, in the order it was typed", async () => {
    const landings: (() => void)[] = [];
    let inFlight = 0;
    let overlapped = false;
    tauri.invoke.mockImplementation((cmd: string) => {
      if (cmd === "remote_pty_attach") return Promise.resolve(mine());
      inFlight += 1;
      if (inFlight > 1) overlapped = true;
      return new Promise<null>((resolve) => {
        landings.push(() => {
          inFlight -= 1;
          resolve(null);
        });
      });
    });
    const { connection } = session();
    connection.attach(PTY);
    await settle();

    for (const key of ["a", "b", "c"]) connection.sendInput(key);
    await settle();
    // Each lands only when the one before it has: three writes, never a race.
    while (landings.length > 0) {
      landings.shift()?.();
      await settle();
    }

    expect([typedBytes(), overlapped]).toEqual([["a", "b", "c"], false]);
  });

  it("refuses to invent a resend bound the desktop did not declare", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve({ cols: 80, rows: 24 })
        : Promise.reject(held(120)),
    );
    const { connection } = session();
    const painted: string[] = [];
    const errors: string[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.on("error", (e) => errors.push(e.message));
    connection.attach(PTY);
    await settle();
    connection.sendInput("x");
    await settle();

    expect(painted.join("")).toContain(
      "the desktop sets no time to hold typing for",
    );
    expect(painted.join("")).not.toMatch(RAW_KEY);
    expect(errors).toHaveLength(1);
  });

  // The session the phone left is gone when it comes back: the terminal says
  // so in its own grid rather than sitting there taking keystrokes.
  it("paints and raises a refused reattach rather than going quiet", async () => {
    let attachable = true;
    tauri.invoke.mockImplementation((cmd: string) => {
      if (cmd !== "remote_pty_attach") return Promise.resolve(null);
      return attachable
        ? Promise.resolve(mine())
        : Promise.reject(
            "remote_pty_attach: pty 7 is not a shared live desktop session",
          );
    });
    const { connection } = session();
    const painted: string[] = [];
    const errors: string[] = [];
    const closes: unknown[] = [];
    connection.on("frame", (f) => {
      if (f.kind === "output") painted.push(new TextDecoder().decode(f.data));
    });
    connection.on("error", (e) => errors.push(e.message));
    connection.on("close", (info) => closes.push(info));
    connection.attach(PTY);
    await settle();

    attachable = false;
    setLinkStatus("lost");
    setLinkStatus("live");
    await settle();

    expect(painted.join("")).toContain("refused the attach");
    expect(errors.join("")).toContain("not a shared live desktop session");
    expect(closes).toHaveLength(1);
  });

  // Locking twice is the ordinary case, not a one-off: the second unlock must
  // reattach exactly as the first did.
  it("reattaches across two lock cycles", async () => {
    tauri.invoke.mockImplementation((cmd: string) =>
      cmd === "remote_pty_attach"
        ? Promise.resolve(mine())
        : Promise.resolve(null),
    );
    const { connection } = session();
    const closes: unknown[] = [];
    connection.on("close", (info) => closes.push(info));
    connection.attach(PTY);
    await settle();

    for (let cycle = 0; cycle < 2; cycle++) {
      setLinkStatus("lost");
      stream()({ end: true, index: 0 });
      setLinkStatus("live");
      await settle();
    }

    connection.sendInput("ls\r");
    await settle();
    expect([attaches().length, closes, writes().length]).toEqual([3, [], 1]);
  });
});

describe("the computer's list of terminals, as it crosses the link", () => {
  beforeEach(() => tauri.reset());

  it("a list of terminals is read as one", async () => {
    const listed = [{ id: 3, cols: 80, rows: 24, shell_pid: 300 }];
    tauri.invoke.mockResolvedValue(listed);
    await expect(listDesktopSessions()).resolves.toEqual(listed);
  });

  // The phone's very first read, still on its way when the pairing ends,
  // answers for the computer that is gone.
  it("the first read, landing after the pairing ended, is never held", async () => {
    vi.resetModules();
    const status = await import("@/lib/remote/linkStatus");
    const fresh = await import("./desktopSession");
    let answer: (v: unknown) => void = () => {};
    tauri.invoke.mockReturnValueOnce(new Promise((r) => (answer = r)));
    const read = fresh.listDesktopSessions();
    status.endPairing();
    answer([{ id: 3, cols: 80, rows: 24, shell_pid: 300 }]);
    await read;
    expect(fresh.heldDesktopListing()).toBeNull();
  });

  it("anything else is refused by a typed error that names the answer", async () => {
    for (const bad of [
      null,
      undefined,
      { sessions: [] },
      "terminals",
      [{ id: "1", cols: 80, rows: 24, shell_pid: 100 }],
      [{ id: 1, cols: 80, rows: 24 }],
      [null],
    ]) {
      tauri.invoke.mockResolvedValue(bad);
      const refused = await listDesktopSessions().then(
        () => null,
        (e: unknown) => e,
      );
      expect(refused).toBeInstanceOf(DesktopSessionsMalformed);
      expect(String(refused)).toMatch(/^Error: remote_sessions answered /);
    }
  });
});
