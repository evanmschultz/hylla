// @vitest-environment jsdom

import { ConnectionError } from "@/lib/remote/connection";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DesktopIpc, LinkedDesktop } from "../terminalBoundary.test-support";
import {
  attachRemote,
  NOT_SENT,
  type RemoteHandlers,
  TypingNotSent,
} from "./remote-bridge";

// The desktop's own commands, across IPC: a resize is the only one here.
const ipc = new DesktopIpc().install();
const desktopCommand = (cmd: string) => {
  if (cmd === "pty_resize") return null;
  throw new Error(`unexpected ${cmd}`);
};

let desktop: LinkedDesktop;
beforeEach(() => {
  ipc.reset();
  desktop = new LinkedDesktop(ipc, desktopCommand);
});

function handlers(): RemoteHandlers & { order: string[] } {
  const order: string[] = [];
  return {
    order,
    onData: vi.fn((b: Uint8Array) =>
      order.push(`data:${new TextDecoder().decode(b)}`),
    ),
    onSize: vi.fn((c: number, r: number) => order.push(`size:${c}x${r}`)),
    onReplayBegin: vi.fn((t: boolean) => order.push(`replay-begin:${t}`)),
    onReplaySizes: vi.fn(() => order.push("replay-sizes")),
    onReplayEnd: vi.fn(() => order.push("replay-end")),
    onClose: vi.fn(),
  };
}

/** Whether the link has been closed by this phone, once the native queue ran. */
const linkClosed = () => vi.waitFor(() => expect(desktop.link.closes).toBe(1));

describe("attachRemote", () => {
  it("attaches the declared session and routes frames in stream order", async () => {
    const connection = await desktop.open();
    const h = handlers();
    const pty = attachRemote({ connection, sessionId: 7 }, h);
    expect(pty.id).toBe(7);
    await vi.waitFor(() => expect(desktop.attached()).toEqual([7]));
    desktop.send({ kind: "replay-begin", truncated: true });
    desktop.send({ kind: "output", data: new TextEncoder().encode("snap") });
    desktop.send({ kind: "replay-end" });
    desktop.send({ kind: "size", cols: 100, rows: 30 });
    expect(h.order).toEqual([
      "replay-begin:true",
      "data:snap",
      "replay-end",
      "size:100x30",
    ]);
  });

  it("close() detaches without sending a kill", async () => {
    const connection = await desktop.open();
    const h = handlers();
    const pty = attachRemote({ connection, sessionId: 1 }, h);
    await pty.close();
    await pty.close();
    await linkClosed();
    // The link's own close reached the connection, and nothing heard it here:
    // the attach let go of every listener when it closed.
    expect(connection.state).toBe("closed");
    expect(desktop.typed()).toEqual([]);
    expect(h.onClose).not.toHaveBeenCalled();
  });

  /**
   * The phone's screen goes to the desktop, which keeps it for the moment this
   * phone takes control; it is never typed into the terminal.
   */
  it("resize tells the desktop this phone's screen and types nothing", async () => {
    const connection = await desktop.open();
    const pty = attachRemote({ connection, sessionId: 1 }, handlers());
    await pty.resize(43, 28);
    await pty.close();
    await pty.resize(50, 30);
    await linkClosed();
    expect([ipc.argsOf("pty_resize"), desktop.typed()]).toEqual([
      [{ id: 1, cols: 43, rows: 28 }],
      [],
    ]);
  });

  it("write forwards input and never emits an empty frame", async () => {
    const connection = await desktop.open();
    const pty = attachRemote({ connection, sessionId: 1 }, handlers());
    await pty.write("");
    await pty.write("ls\r");
    await vi.waitFor(() => expect(desktop.typed()).toEqual(["ls\r"]));
  });

  /**
   * The socket closes before its close event lands. A keystroke in that gap
   * reached nobody, so it is refused where the caller says so in the pane,
   * never resolved as if it had been typed.
   */
  it("a keystroke after the socket closed is refused, never resolved as typed", async () => {
    const connection = await desktop.open();
    const pty = attachRemote({ connection, sessionId: 1 }, handlers());
    connection.close();
    const refused = await pty.write("ls\r").then(
      () => null,
      (e: unknown) => e,
    );
    expect(refused).toBeInstanceOf(TypingNotSent);
    expect((refused as ConnectionError).kind).toBe("state");
    expect((refused as ConnectionError).message).toBe(NOT_SENT);
    await linkClosed();
    expect(desktop.typed()).toEqual([]);
  });

  it("a keystroke into an attach that has ended is refused, never resolved as typed", async () => {
    const connection = await desktop.open();
    const pty = attachRemote({ connection, sessionId: 1 }, handlers());
    desktop.end({ kind: "close", code: 1001, reason: "" });
    await expect(pty.write("ls\r")).rejects.toThrow(NOT_SENT);
    expect(desktop.typed()).toEqual([]);
  });

  /**
   * The native side refuses the frame after the write has returned: the link
   * fails, and the attach ends with the link's error, never a rejection the
   * caller's fire-and-forget would leave unhandled.
   */
  it("a send the link refuses resolves, ends the attach and reaches onClose", async () => {
    const connection = await desktop.open();
    const h = handlers();
    desktop.link.onSend = (frame) => {
      if (decodeKind(frame) === "input") throw "socket send failed";
    };
    const pty = attachRemote({ connection, sessionId: 1 }, h);
    await expect(pty.write("ls\r")).resolves.toBeUndefined();
    await vi.waitFor(() => expect(h.onClose).toHaveBeenCalledTimes(1));
    const [info, err] = (h.onClose as ReturnType<typeof vi.fn>).mock.calls[0];
    expect(info).toMatchObject({ kind: "abnormal", code: 1006 });
    expect((info as { reason: string }).reason).toContain("socket send failed");
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).kind).toBe("transport");
    // Nothing more goes once the attach is over, and the caller hears so.
    await expect(pty.write("more")).rejects.toThrow(NOT_SENT);
    expect(desktop.typed()).toEqual(["ls\r"]);
  });

  it("a desktop-side close reaches onClose with the last error", async () => {
    const connection = await desktop.open();
    const h = handlers();
    attachRemote({ connection, sessionId: 1 }, h);
    desktop.end({ kind: "error", message: "websocket error" });
    expect(h.onClose).toHaveBeenCalledTimes(1);
    const [info, err] = (h.onClose as ReturnType<typeof vi.fn>).mock.calls[0];
    expect(info).toEqual({
      kind: "abnormal",
      code: 1006,
      reason: "websocket error",
    });
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).kind).toBe("transport");
  });

  it("a desktop that ends the session says so through onClose, with no error", async () => {
    const connection = await desktop.open();
    const h = handlers();
    attachRemote({ connection, sessionId: 1 }, h);
    desktop.end({ kind: "close", code: 1001, reason: "" });
    expect(h.onClose).toHaveBeenCalledWith(
      { kind: "session-ended", code: 1001, reason: "" },
      null,
    );
  });

  it("a failed attach leaves no listeners behind", async () => {
    // Before the desktop's SESSIONS, the connection cannot attach.
    const { connect } = await import("@/lib/remote/connection");
    const connection = connect();
    const h = handlers();
    expect(() => attachRemote({ connection, sessionId: 1 }, h)).toThrow(
      ConnectionError,
    );
    // The connection goes on to end: nothing of the failed attach hears it.
    connection.close();
    await linkClosed();
    expect(connection.state).toBe("closed");
    expect(h.onClose).not.toHaveBeenCalled();
  });

  it("a SESSIONS frame after attach is a protocol error surfaced through onClose", async () => {
    const connection = await desktop.open();
    const h = handlers();
    attachRemote({ connection, sessionId: 1 }, h);
    desktop.send({ kind: "sessions", sessions: [] });
    await linkClosed();
    await vi.waitFor(() => expect(h.onClose).toHaveBeenCalledTimes(1));
    const [info, err] = (h.onClose as ReturnType<typeof vi.fn>).mock.calls[0];
    expect(info).toMatchObject({ kind: "normal", code: 1000 });
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).kind).toBe("protocol");
  });
});

/** The client frame's kind, read from its tag. */
function decodeKind(frame: Uint8Array): "input" | "attach" | "other" {
  return frame[0] === 0x00 ? "input" : frame[0] === 0x02 ? "attach" : "other";
}
