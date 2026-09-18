import { describe, expect, it } from "vitest";
import {
  connect,
  ConnectionError,
  type ConnectionEvents,
  PLAINTEXT_RECORD_LAYER,
  parsePairingLink,
  type RecordLayer,
  type SocketEventMap,
  type WebSocketLike,
} from "@/lib/remote/connection";
import { encodeServerFrame } from "@/lib/remote/frames";

const TOKEN = "0123456789abcdef".repeat(4);
const LINK = `http://192.168.1.20:8787/#t=${TOKEN}`;

class FakeSocket implements WebSocketLike {
  binaryType: BinaryType = "blob";
  readonly sent: Uint8Array[] = [];
  closedWith: { code?: number; reason?: string } | null = null;
  private readonly listeners: {
    [K in keyof SocketEventMap]: Array<(ev: SocketEventMap[K]) => void>;
  } = { open: [], message: [], close: [], error: [] };

  constructor(readonly url: string) {}

  addEventListener<K extends keyof SocketEventMap>(
    type: K,
    fn: (ev: SocketEventMap[K]) => void,
  ): void {
    this.listeners[type].push(fn);
  }

  send(data: Uint8Array<ArrayBuffer>): void {
    this.sent.push(Uint8Array.from(data));
  }

  close(code?: number, reason?: string): void {
    this.closedWith = { code, reason };
  }

  emit<K extends keyof SocketEventMap>(type: K, ev: SocketEventMap[K]): void {
    for (const fn of this.listeners[type]) fn(ev);
  }

  serverSends(frame: Uint8Array): void {
    this.emit("message", { data: frame.slice().buffer });
  }
}

function open(recordLayer?: RecordLayer) {
  let socket: FakeSocket | undefined;
  const conn = connect(parsePairingLink(LINK), {
    createSocket: (url) => {
      socket = new FakeSocket(url);
      return socket;
    },
    recordLayer,
  });
  if (!socket) throw new Error("no socket created");
  const events: Array<{ type: string; payload: unknown }> = [];
  const record =
    <K extends keyof ConnectionEvents>(type: K) =>
    (payload: ConnectionEvents[K]) =>
      events.push({ type, payload });
  conn.on("sessions", record("sessions"));
  conn.on("frame", record("frame"));
  conn.on("close", record("close"));
  conn.on("error", record("error"));
  return { conn, socket, events };
}

const tokenBytes = new TextEncoder().encode(TOKEN);
function containsToken(frame: Uint8Array): boolean {
  outer: for (let i = 0; i + tokenBytes.length <= frame.length; i++) {
    for (let j = 0; j < tokenBytes.length; j++) {
      if (frame[i + j] !== tokenBytes[j]) continue outer;
    }
    return true;
  }
  return false;
}

describe("remote connection", () => {
  it("parses a pairing link into a token-free ws endpoint", () => {
    const ep = parsePairingLink(LINK);
    expect(ep.wsUrl).toBe("ws://192.168.1.20:8787/ws");
    expect(ep.token).toBe(TOKEN);
    expect(() => parsePairingLink("http://h:1/")).toThrow(ConnectionError);
    expect(() => parsePairingLink("http://h:1/#t=abc")).toThrow(
      ConnectionError,
    );
  });

  it("labels the plaintext transport insecure", () => {
    const { conn } = open();
    expect(conn.transport).toEqual({ kind: "ws-plaintext", insecure: true });
    expect(PLAINTEXT_RECORD_LAYER.insecure).toBe(true);
  });

  it("sends AUTH as the first frame and the token nowhere else", () => {
    const { conn, socket, events } = open();
    expect(socket.binaryType).toBe("arraybuffer");
    expect(socket.url).not.toContain(TOKEN);
    socket.emit("open", {});
    expect(socket.sent).toHaveLength(1);
    expect([...socket.sent[0]]).toEqual([0x01, 0x01, ...tokenBytes]);

    socket.serverSends(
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
    socket.serverSends(encodeServerFrame({ kind: "size", cols: 80, rows: 24 }));
    socket.serverSends(
      encodeServerFrame({ kind: "replay-begin", truncated: false }),
    );
    socket.serverSends(encodeServerFrame({ kind: "replay-end" }));
    conn.sendInput("ls\r");
    conn.sendInput(Uint8Array.from([0xc3, 0xa9]));

    expect(socket.sent.map((f) => [...f])).toEqual([
      [0x01, 0x01, ...tokenBytes],
      [0x02, 0x33],
      [0x00, 0x6c, 0x73, 0x0d],
      [0x00, 0xc3, 0xa9],
    ]);
    expect(socket.sent.filter(containsToken)).toHaveLength(1);
    expect(containsToken(socket.sent[0])).toBe(true);
    expect(events.filter((e) => e.type === "frame")).toHaveLength(3);
  });

  it("surfaces a close before AUTH as a typed error", () => {
    const { socket, events, conn } = open();
    socket.emit("close", { code: 1006, reason: "" });
    const err = events.find((e) => e.type === "error")?.payload;
    expect(err).toBeInstanceOf(ConnectionError);
    expect((err as ConnectionError).kind).toBe("closed-before-auth");
    expect(socket.sent).toHaveLength(0);
    expect(conn.state).toBe("closed");
  });

  it("surfaces the uniform pre-auth refusal as a typed rejected error", () => {
    const { socket, events } = open();
    socket.emit("open", {});
    socket.emit("close", { code: 4000, reason: "rejected" });
    const err = events.find((e) => e.type === "error")?.payload;
    expect((err as ConnectionError).kind).toBe("rejected");
    expect(events.find((e) => e.type === "close")?.payload).toEqual({
      kind: "rejected",
      code: 4000,
      reason: "rejected",
    });
  });

  it("refuses input and attach outside the handshake order", () => {
    const { conn, socket } = open();
    expect(() => conn.attach(3)).toThrow(ConnectionError);
    socket.emit("open", {});
    expect(() => conn.sendInput("x")).toThrow(ConnectionError);
    expect(socket.sent).toHaveLength(1);
  });

  it("fails loud on a text frame from the server", () => {
    const { socket, events } = open();
    socket.emit("open", {});
    socket.emit("message", { data: "hello" });
    const err = events.find((e) => e.type === "error")?.payload;
    expect((err as ConnectionError).kind).toBe("protocol");
    expect(socket.closedWith).not.toBeNull();
  });

  it("passes every frame through the record layer seam", () => {
    const sealed: number[][] = [];
    const layer: RecordLayer = {
      insecure: false,
      seal: (f) => {
        sealed.push([...f]);
        return Uint8Array.from([0xee, ...f]);
      },
      open: (r) => r.slice(1),
    };
    const { socket, events } = open(layer);
    socket.emit("open", {});
    expect([...socket.sent[0]]).toEqual([0xee, 0x01, 0x01, ...tokenBytes]);
    socket.serverSends(
      Uint8Array.from([
        0xee,
        ...encodeServerFrame({ kind: "sessions", sessions: [] }),
      ]),
    );
    expect(sealed).toHaveLength(1);
    expect(events[0]).toEqual({ type: "sessions", payload: [] });
  });
});
