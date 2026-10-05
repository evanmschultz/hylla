import { ConnectionError } from "@/lib/remote/connection";
import { describe, expect, it, vi } from "vitest";
import { attachRemote, type RemoteHandlers } from "./remote-bridge";
import { fakeConnection } from "./remoteFake.test-support";

const invoke = vi.hoisted(() =>
  vi.fn(async (_cmd: string, _args?: unknown) => null as unknown),
);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
}));

function handlers(): RemoteHandlers & { order: string[] } {
  const order: string[] = [];
  return {
    order,
    onData: vi.fn((b: Uint8Array) =>
      order.push(`data:${new TextDecoder().decode(b)}`),
    ),
    onSize: vi.fn((c: number, r: number) => order.push(`size:${c}x${r}`)),
    onReplayBegin: vi.fn((t: boolean) => order.push(`replay-begin:${t}`)),
    onReplayEnd: vi.fn(() => order.push("replay-end")),
    onClose: vi.fn(),
  };
}

describe("attachRemote", () => {
  it("attaches the declared session and routes frames in stream order", () => {
    const conn = fakeConnection();
    const h = handlers();
    const pty = attachRemote({ connection: conn, sessionId: 7 }, h);
    expect(conn.attach).toHaveBeenCalledWith(7);
    expect(pty.id).toBe(7);
    conn.emit("frame", { kind: "replay-begin", truncated: true });
    conn.emit("frame", {
      kind: "output",
      data: new TextEncoder().encode("snap"),
    });
    conn.emit("frame", { kind: "replay-end" });
    conn.emit("frame", { kind: "size", cols: 100, rows: 30 });
    expect(h.order).toEqual([
      "replay-begin:true",
      "data:snap",
      "replay-end",
      "size:100x30",
    ]);
  });

  it("close() detaches without sending a kill", async () => {
    const conn = fakeConnection();
    const h = handlers();
    const pty = attachRemote({ connection: conn, sessionId: 1 }, h);
    await pty.close();
    await pty.close();
    expect(conn.sendInput).not.toHaveBeenCalled();
    expect(conn.close).toHaveBeenCalledTimes(1);
    expect(conn.listenerCount()).toBe(0);
    expect(h.onClose).not.toHaveBeenCalled();
  });

  /**
   * The phone's screen goes to the desktop, which keeps it for the moment this
   * phone takes control; it is never typed into the terminal.
   */
  it("resize tells the desktop this phone's screen and types nothing", async () => {
    invoke.mockClear();
    const conn = fakeConnection();
    const pty = attachRemote({ connection: conn, sessionId: 1 }, handlers());
    await pty.resize(43, 28);
    await pty.close();
    await pty.resize(50, 30);
    expect([
      invoke.mock.calls,
      conn.sendInput.mock.calls.length,
      conn.close.mock.calls.length,
    ]).toEqual([[["pty_resize", { id: 1, cols: 43, rows: 28 }]], 0, 1]);
  });

  it("write forwards input and never emits an empty frame", async () => {
    const conn = fakeConnection();
    const pty = attachRemote({ connection: conn, sessionId: 1 }, handlers());
    await pty.write("");
    await pty.write("ls\r");
    expect(conn.sendInput.mock.calls).toEqual([["ls\r"]]);
  });

  it("a keystroke after the socket closed resolves instead of rejecting", async () => {
    const conn = fakeConnection();
    conn.sendInput.mockImplementation(() => {
      if (conn.state !== "attached") throw new ConnectionError("state", "x");
    });
    const pty = attachRemote({ connection: conn, sessionId: 1 }, handlers());
    conn.close();
    await expect(pty.write("ls\r")).resolves.toBeUndefined();
    expect(conn.sendInput).not.toHaveBeenCalled();
  });

  it("a send that throws resolves, ends the attach and reaches onClose", async () => {
    const conn = fakeConnection();
    const h = handlers();
    const boom = new ConnectionError("transport", "socket send failed");
    conn.sendInput.mockImplementation(() => {
      throw boom;
    });
    const pty = attachRemote({ connection: conn, sessionId: 1 }, h);
    await expect(pty.write("ls\r")).resolves.toBeUndefined();
    expect(h.onClose).toHaveBeenCalledTimes(1);
    expect(h.onClose).toHaveBeenCalledWith(null, boom);
    expect(conn.close).toHaveBeenCalledTimes(1);
    expect(conn.listenerCount()).toBe(0);
    await expect(pty.write("more")).resolves.toBeUndefined();
    expect(conn.sendInput).toHaveBeenCalledTimes(1);
  });

  it("a non-ConnectionError send throw reaches onClose as a ConnectionError", async () => {
    const conn = fakeConnection();
    const h = handlers();
    conn.sendInput.mockImplementation(() => {
      throw new TypeError("seal failed");
    });
    const pty = attachRemote({ connection: conn, sessionId: 1 }, h);
    await expect(pty.write("ls\r")).resolves.toBeUndefined();
    const [info, err] = (h.onClose as ReturnType<typeof vi.fn>).mock.calls[0];
    expect(info).toBeNull();
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).message).toContain("seal failed");
  });

  it("a desktop-side close reaches onClose with the last error", () => {
    const conn = fakeConnection();
    const h = handlers();
    attachRemote({ connection: conn, sessionId: 1 }, h);
    const err = new ConnectionError("transport", "websocket error");
    conn.emit("error", err);
    const info = { kind: "session-ended" as const, code: 1001, reason: "" };
    conn.emit("close", info);
    expect(h.onClose).toHaveBeenCalledWith(info, err);
    expect(conn.listenerCount()).toBe(0);
  });

  it("a failed attach leaves no listeners behind", () => {
    const conn = fakeConnection();
    conn.attach.mockImplementation(() => {
      throw new ConnectionError("state", "cannot ATTACH in state connecting");
    });
    expect(() =>
      attachRemote({ connection: conn, sessionId: 1 }, handlers()),
    ).toThrow(ConnectionError);
    expect(conn.listenerCount()).toBe(0);
  });

  it("a SESSIONS frame after attach is a protocol error surfaced through onClose", () => {
    const conn = fakeConnection();
    const h = handlers();
    attachRemote({ connection: conn, sessionId: 1 }, h);
    conn.emit("frame", { kind: "sessions", sessions: [] });
    expect(conn.close).toHaveBeenCalledTimes(1);
    const info = { kind: "normal" as const, code: 1000, reason: "" };
    conn.emit("close", info);
    const [, err] = (h.onClose as ReturnType<typeof vi.fn>).mock.calls[0];
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).kind).toBe("protocol");
  });
});
