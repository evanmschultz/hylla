// @vitest-environment jsdom

import {
  ConnectionError,
  type ConnectionEvents,
  connect,
} from "@/lib/remote/connection";
import {
  CLOSE,
  decodeClientFrame,
  encodeServerFrame,
} from "@/lib/remote/frames";
import {
  LINK_FAILED,
  openNativeLink,
  PhoneLinkError,
} from "@/lib/remote/nativeLink";
import {
  ABANDONED,
  FakeNativeLink,
  LINK_ID_HEADER,
  NOT_OPEN,
  watchLinkIdHeaders,
} from "@/lib/remote/nativeLinkFake.test-support";
import { Channel, invoke } from "@tauri-apps/api/core";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let link: FakeNativeLink;

beforeEach(() => {
  link = new FakeNativeLink();
  mockIPC((cmd, args) => {
    const answered = link.handle(cmd, args);
    if (answered === undefined) throw `unexpected IPC command: ${cmd}`;
    return answered;
  });
  watchLinkIdHeaders();
});

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

const settle = () => new Promise((r) => setTimeout(r, 0));

/** `link_open` through the real `invoke`, as the webview makes it. */
async function openRaw(): Promise<string> {
  const opened = await invoke<{ link_id: string }>("link_open", {
    path: "/rpc",
    channel: new Channel<unknown>(() => {}),
  });
  return opened.link_id;
}

/** `link_send` through the real `invoke`, naming `linkId` as a send must. */
function sendNaming(linkId: string, byte: number): Promise<unknown> {
  return invoke("link_send", Uint8Array.from([byte]), {
    headers: { [LINK_ID_HEADER]: linkId },
  });
}

function watch(conn: ReturnType<typeof connect>) {
  const events: Array<{ type: string; payload: unknown }> = [];
  const record =
    <K extends keyof ConnectionEvents>(type: K) =>
    (payload: ConnectionEvents[K]) =>
      events.push({ type, payload });
  conn.on("sessions", record("sessions"));
  conn.on("frame", record("frame"));
  conn.on("close", record("close"));
  conn.on("error", record("error"));
  return events;
}

describe("native link", () => {
  it("the native stand-in drops an admitted old link before a failed replacement", () => {
    link.handle("link_open", { path: "/rpc", channel: { id: 1 } });
    expect(link.live).toBe(true);
    link.unreachable = true;
    expect(() =>
      link.handle("link_open", { path: "/rpc", channel: { id: 2 } }),
    ).toThrow();
    expect(link.live).toBe(false);
  });

  it("the native stand-in preserves a live link when the lock gate refuses", () => {
    link.handle("link_open", { path: "/rpc", channel: { id: 1 } });
    link.lock.locked = true;
    expect(() =>
      link.handle("link_open", { path: "/rpc", channel: { id: 2 } }),
    ).toThrow();
    expect(link.live).toBe(true);
  });

  it("the native stand-in counts only matching live closes", () => {
    const opened = link.handle("link_open", {
      path: "/rpc",
      channel: { id: 1 },
    }) as { link_id: string };
    link.handle("link_close", { linkId: "stale" });
    expect(link.closes).toBe(0);
    expect(link.live).toBe(true);
    link.handle("link_close", { linkId: opened.link_id });
    expect(link.closes).toBe(1);
    expect(link.live).toBe(false);
    link.handle("link_close", { linkId: opened.link_id });
    expect(link.closes).toBe(1);
  });

  // The reds below read the fake's record of a send's header, so this proves the
  // record works: an empty record then means the webview sent none.
  it("the native stand-in reads a send's link id off the real invoke path", async () => {
    const id = await openRaw();
    await invoke("link_send", Uint8Array.from([1]), {
      headers: new Headers({ "X-Hylla-Link-Id": id }),
    });
    await invoke("link_send", Uint8Array.from([2]));
    expect(link.sendLinkIds).toEqual([id, null]);
  });

  it("the native stand-in refuses a send naming a replaced link and writes only to the live one", async () => {
    const replaced = await openRaw();
    const current = await openRaw();
    await expect(sendNaming(replaced, 1)).rejects.toEqual(NOT_OPEN);
    expect(link.sent).toEqual([]);
    await sendNaming(current, 2);
    expect(link.sent).toEqual([Uint8Array.from([2])]);
  });

  it("the native stand-in refuses a send with no live link as not open", async () => {
    await expect(invoke("link_send", Uint8Array.from([1]))).rejects.toEqual(
      NOT_OPEN,
    );
    const id = await openRaw();
    link.end({ kind: "error", message: "gone" });
    await expect(sendNaming(id, 2)).rejects.toEqual(NOT_OPEN);
    expect(link.sent).toEqual([]);
  });

  it("the native stand-in's link_abandon returns a held send with the typed failure and ends that link with no close", async () => {
    const id = await openRaw();
    link.holdCalls.add("link_send");
    const stuck = expect(sendNaming(id, 1)).rejects.toEqual(ABANDONED);
    await settle();
    expect(link.sent).toEqual([]);

    await invoke("link_abandon", { linkId: id });

    await stuck;
    expect(link.abandons).toEqual([{ linkId: id, stuck: 1 }]);
    expect(link.live).toBe(false);
    expect(link.closes).toBe(0);
  });

  it("the native stand-in's link_abandon returns a held close the same way", async () => {
    const id = await openRaw();
    link.holdCalls.add("link_close");
    const stuck = expect(invoke("link_close", { linkId: id })).rejects.toEqual(
      ABANDONED,
    );
    await settle();

    await invoke("link_abandon", { linkId: id });

    await stuck;
    expect(link.closes).toBe(0);
    expect(link.live).toBe(false);
  });

  it("the native stand-in's link_abandon naming a stale id leaves the live link and its held send", async () => {
    const stale = await openRaw();
    const current = await openRaw();
    link.holdCalls.add("link_send");
    let settled = false;
    const send = sendNaming(current, 1).finally(() => {
      settled = true;
    });
    await settle();

    await invoke("link_abandon", { linkId: stale });
    await settle();

    expect(link.abandons).toEqual([{ linkId: stale, stuck: 0 }]);
    expect(settled).toBe(false);
    expect(link.live).toBe(true);
    expect(link.liveId).toBe(current);
    link.releaseHeld();
    await send;
    expect(link.sent).toEqual([Uint8Array.from([1])]);
  });

  it("the native stand-in's link_forget returns a held send with the typed failure", async () => {
    const id = await openRaw();
    link.holdCalls.add("link_send");
    const stuck = expect(sendNaming(id, 1)).rejects.toEqual(ABANDONED);
    await settle();
    await invoke("link_forget");
    await stuck;
  });

  it("a send names its own link in x-hylla-link-id", async () => {
    const socket = openNativeLink("/rpc");
    await settle();
    socket.send(Uint8Array.from([1]));
    await settle();
    expect(
      link.sendLinkIds,
      "link_send must name its own link in header x-hylla-link-id",
    ).toEqual(["0"]);
    expect(link.sent).toEqual([Uint8Array.from([1])]);
  });

  it("a quiet send says so in x-hylla-link-pace beside its link id, and any other send says nothing", async () => {
    const socket = openNativeLink("/rpc");
    await settle();
    socket.send(Uint8Array.from([1]), { pace: "quiet" });
    socket.send(Uint8Array.from([2]));
    await settle();
    expect(link.sendLinkIds).toEqual(["0", "0"]);
    expect(
      link.sendPaces,
      "only a quiet send may carry header x-hylla-link-pace, and only as quiet",
    ).toEqual(["quiet", null]);
    expect(link.sent).toEqual([Uint8Array.from([1]), Uint8Array.from([2])]);
  });

  // The old socket's frames carry that session's protocol state, so writing them
  // into the link that replaced it would act on them as the new session's.
  it("a send from a socket whose link was replaced fails that socket alone and never reaches the live link", async () => {
    const first = openNativeLink("/rpc");
    await settle();
    const firstEnds: unknown[] = [];
    first.addEventListener("close", (ev) => firstEnds.push(ev));
    const second = openNativeLink("/rpc");
    const secondEnds: unknown[] = [];
    second.addEventListener("close", (ev) => secondEnds.push(ev));
    await settle();

    first.send(Uint8Array.from([1]));
    await settle();

    expect(
      link.sent,
      "a send naming a replaced link must refuse, not write to the live link",
    ).toEqual([]);
    expect(firstEnds).toEqual([
      { code: LINK_FAILED, reason: "send failed: no link is open" },
    ]);
    second.send(Uint8Array.from([2]));
    await settle();
    expect(link.sent).toEqual([Uint8Array.from([2])]);
    expect(secondEnds).toEqual([]);
    second.close(1000);
    await settle();
  });

  it("connecting over the native link sends no AUTH frame, reports insecure false, and surfaces a sealed CLOSE as its code and reason", async () => {
    const conn = connect();
    const events = watch(conn);
    expect(conn.transport.insecure).toBe(false);
    await settle();

    expect(link.opened).toEqual(["/ws"]);
    // Admission is the sealed handshake: the desktop speaks first.
    link.deliver(
      encodeServerFrame({
        kind: "sessions",
        sessions: [{ id: 3, cols: 80, rows: 24, shellPid: 101 }],
      }),
    );
    expect(events[0]).toEqual({
      type: "sessions",
      payload: [{ id: 3, cols: 80, rows: 24, shellPid: 101 }],
    });
    conn.attach(3);
    conn.sendInput("ls\r");
    await settle();

    const kinds = link.sent.map((f) => decodeClientFrame(f).kind);
    expect(kinds).toEqual(["attach", "input"]);

    link.end({
      kind: "close",
      code: CLOSE.UNKNOWN_SESSION,
      reason: "unknown_session",
    });
    expect(events.filter((e) => e.type === "error")).toEqual([]);
    expect(events[events.length - 1]).toEqual({
      type: "close",
      payload: {
        kind: "unknown-session",
        code: CLOSE.UNKNOWN_SESSION,
        reason: "unknown_session",
      },
    });
    expect(conn.state).toBe("closed");
  });

  it("holds a frame that overtakes link_open's reply until open has fired", async () => {
    // Delivered from inside `link_open`, before its promise resolves.
    const handle = link.handle.bind(link);
    link.handle = (cmd, args) => {
      const r = handle(cmd, args);
      if (cmd === "link_open") link.deliver(Uint8Array.from([7]));
      return r;
    };
    const socket = openNativeLink("/rpc");
    const seen: string[] = [];
    socket.addEventListener("open", () => seen.push("open"));
    socket.addEventListener("message", (ev) =>
      seen.push(`frame ${new Uint8Array(ev.data as ArrayBuffer)[0]}`),
    );
    await settle();
    expect(seen).toEqual(["open", "frame 7"]);
  });

  it("sends each frame as one raw link_send, in order", async () => {
    const socket = openNativeLink("/rpc");
    await settle();
    const frame = Uint8Array.from([1, 2, 3]);
    socket.send(frame);
    frame[0] = 9;
    socket.send(Uint8Array.from([4]));
    await settle();
    expect(link.sent.map((f) => [...f])).toEqual([[1, 2, 3], [4]]);
  });

  it("a refused link_open surfaces as an error and a failed close carrying the reason", async () => {
    link.refuseOpen = { kind: "not-paired", message: "no desktop is paired" };
    const conn = connect();
    const events = watch(conn);
    await settle();
    const err = events.find((e) => e.type === "error")?.payload;
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).kind).toBe("closed-before-auth");
    expect((err as ConnectionError).message).toMatch(/no desktop is paired/);
    expect(events[events.length - 1]).toEqual({
      type: "close",
      payload: {
        kind: "abnormal",
        code: LINK_FAILED,
        reason: "no desktop is paired",
      },
    });
  });

  // The close code can only say the link failed, so the phone's own reason has
  // to arrive beside it or it is gone: 1006 alone reads as a lost network.
  it("a link this phone refused carries the native kind, and a desktop it could not reach does not", async () => {
    for (const kind of [
      "locked",
      "not-paired",
      "corrupt-pin",
      "identity",
      "crypto",
      "bad-link",
      "unstorable-timeout",
    ]) {
      link.refuseOpen = { kind, message: `${kind} happened` };
      const socket = openNativeLink("/rpc");
      const errors: unknown[] = [];
      socket.addEventListener("error", (e) => errors.push(e));
      await settle();
      expect(errors).toHaveLength(1);
      expect(errors[0]).toBeInstanceOf(PhoneLinkError);
      expect((errors[0] as PhoneLinkError).kind).toBe(kind);
      expect((errors[0] as PhoneLinkError).message).toBe(`${kind} happened`);
    }

    link.unreachable = true;
    const socket = openNativeLink("/rpc");
    const errors: unknown[] = [];
    socket.addEventListener("error", (e) => errors.push(e));
    await settle();
    expect(errors).toHaveLength(1);
    expect(errors[0]).not.toBeInstanceOf(PhoneLinkError);
    // A refused dial reaches no desktop: `ClientError::Unreachable` in
    // `crates/hylla-remote-link/src/client.rs`, every address tried and why,
    // never the websocket failing under a link that was up.
    expect((errors[0] as Error).message).toBe(
      "no desktop address answered: 192.168.1.20:4953: Connection refused (os error 61)",
    );
  });

  // A desktop that answered no is not a desktop that was never reached: only
  // its own code lets the phone stop redialling it.
  it("a handshake the desktop refused ends with the desktop's code, not as a failed link", async () => {
    link.refuseOpen = {
      kind: "refused",
      message: 'desktop refused the link: 4000 "rejected"',
      code: CLOSE.REJECTED,
      reason: "rejected",
    };
    const socket = openNativeLink("/rpc");
    const closes: unknown[] = [];
    socket.addEventListener("close", (ev) => closes.push(ev));
    await settle();
    expect(closes).toEqual([{ code: CLOSE.REJECTED, reason: "rejected" }]);
  });

  it("a native link error ends the link as failed", async () => {
    const socket = openNativeLink("/rpc");
    const closes: unknown[] = [];
    socket.addEventListener("close", (ev) => closes.push(ev));
    await settle();
    link.end({ kind: "error", message: "record failed to open" });
    expect(closes).toEqual([
      { code: LINK_FAILED, reason: "record failed to open" },
    ]);
  });

  it.each([
    "x",
    1.5,
    Number.MAX_SAFE_INTEGER + 1,
  ])("an invalid native frame bound %s closes only its opened identity", async (maxFrame) => {
    const closes: unknown[] = [];
    mockIPC((cmd, args) => {
      if (cmd === "link_open") return { link_id: "7", max_frame: maxFrame };
      if (cmd === "link_close") {
        closes.push(args);
        return null;
      }
      throw new Error(`unexpected command: ${cmd}`);
    });
    const socket = openNativeLink("/rpc");
    const errors: unknown[] = [];
    const ended: unknown[] = [];
    socket.addEventListener("error", (event) => errors.push(event));
    socket.addEventListener("close", (event) => ended.push(event));
    await settle();
    await settle();
    expect(errors).toHaveLength(1);
    expect(String(errors[0])).toContain("frame bound");
    expect(ended).toEqual([
      { code: LINK_FAILED, reason: expect.stringContaining("frame bound") },
    ]);
    expect(closes).toEqual([{ linkId: "7" }]);
  });

  it.each([
    undefined,
    null,
    "",
    7,
  ])("refuses an open with invalid link identity %s without closing another link", async (identity) => {
    const calls: string[] = [];
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    mockIPC((cmd) => {
      calls.push(cmd);
      if (cmd === "link_open") return { max_frame: 1024, link_id: identity };
      throw new Error(`unexpected command: ${cmd}`);
    });
    const socket = openNativeLink("/rpc");
    const errors: string[] = [];
    socket.addEventListener("error", (error) => errors.push(String(error)));
    await settle();
    expect(errors).toEqual([
      "Error: the native link opened without its link identity",
    ]);
    expect(log).toHaveBeenCalledWith(
      "hylla: the native link opened without its link identity",
    );
    expect(calls).toEqual(["link_open"]);
    expect(() => socket.send(Uint8Array.from([1]))).toThrow(/not open/);
  });

  it.each([
    null,
    undefined,
    false,
    7,
    "opened",
  ])("refuses a malformed native open response %j with the identity explanation", async (opened) => {
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const calls: string[] = [];
    mockIPC((cmd) => {
      calls.push(cmd);
      if (cmd === "link_open") return opened;
      throw new Error(`unexpected command: ${cmd}`);
    });
    const socket = openNativeLink("/rpc");
    const errors: string[] = [];
    socket.addEventListener("error", (error) => errors.push(String(error)));
    await settle();
    expect(errors).toEqual([
      "Error: the native link opened without its link identity",
    ]);
    expect(log).toHaveBeenCalledWith(
      "hylla: the native link opened without its link identity",
    );
    expect(calls).toEqual(["link_open"]);
  });

  it("closing a held open cannot close the replacement queued behind it", async () => {
    let release!: () => void;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    const closes: unknown[] = [];
    let opens = 0;
    mockIPC(async (cmd, args) => {
      if (cmd === "link_open" && opens++ === 0) await held;
      if (cmd === "link_close") closes.push(args);
      return link.handle(cmd, args);
    });
    const first = openNativeLink("/rpc");
    await settle();
    first.close(1000);
    const second = openNativeLink("/rpc");
    try {
      release();
      await settle();
      await settle();
      expect(closes).toEqual([{ linkId: "0" }]);
      expect(link.live).toBe(true);
      expect(link.closes).toBe(0);
      second.send(Uint8Array.from([9]));
      await settle();
      expect(link.sent).toEqual([Uint8Array.from([9])]);
    } finally {
      release();
      second.close(1000);
      await settle();
    }
  });

  it("closing from the phone calls link_close and then reports the close", async () => {
    const socket = openNativeLink("/rpc");
    const closes: unknown[] = [];
    socket.addEventListener("close", (ev) => closes.push(ev));
    await settle();
    socket.send(Uint8Array.from([1]));
    socket.close(1000);
    await settle();
    expect(link.calls).toEqual(["link_open", "link_send", "link_close"]);
    expect(closes).toEqual([{ code: 1000, reason: "" }]);
    expect(() => socket.send(Uint8Array.from([2]))).toThrow(/not open/);
  });
});
