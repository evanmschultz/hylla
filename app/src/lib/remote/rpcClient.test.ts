// @vitest-environment jsdom

import { Channel, transformCallback } from "@tauri-apps/api/core";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { SocketEventMap, WebSocketLike } from "./connection";
import { CLOSE } from "./frames";
import { createRpcClient, RemoteError } from "./rpcClient";
import {
  type DesktopFrame,
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "./rpcFrames";

type Handlers = {
  [K in keyof SocketEventMap]: ((ev: SocketEventMap[K]) => void)[];
};

class FakeSocket implements WebSocketLike {
  readonly url = "ws://desktop.test/rpc";
  binaryType: BinaryType = "blob";
  readonly sent: PhoneFrame[] = [];
  closedWith: number | undefined;
  private readonly handlers: Handlers = {
    open: [],
    message: [],
    close: [],
    error: [],
  };

  addEventListener<K extends keyof SocketEventMap>(
    type: K,
    fn: (ev: SocketEventMap[K]) => void,
  ): void {
    (this.handlers[type] as ((ev: SocketEventMap[K]) => void)[]).push(fn);
  }

  send(data: Uint8Array<ArrayBuffer>): void {
    this.sent.push(decodePhoneFrame(data));
  }

  close(code?: number): void {
    this.closedWith = code ?? 1000;
  }

  deliver(frame: DesktopFrame): void {
    const data = encodeDesktopFrame(frame).buffer;
    for (const fn of this.handlers.message) fn({ data });
  }

  deliverRaw(data: unknown): void {
    for (const fn of this.handlers.message) fn({ data });
  }

  hangUp(code = 1006): void {
    for (const fn of this.handlers.close) fn({ code, reason: "" });
  }
}

let socket: FakeSocket;

beforeEach(() => {
  mockIPC(() => {
    throw new Error("the local runtime must not see a remote call");
  });
  socket = new FakeSocket();
});

afterEach(() => {
  clearMocks();
});

function channelIdOf(v: unknown): number {
  expect(typeof v).toBe("string");
  const m = /^__CHANNEL__:(\d+)$/.exec(v as string);
  expect(m).not.toBeNull();
  return Number(m?.[1]);
}

describe("rpc client", () => {
  it("pty_open with two Channels delivers CH frames in index order via runCallback; raw pty_write sends CALL_RAW with x-pty-id; close rejects in-flight calls typed", async () => {
    const client = createRpcClient(socket);
    expect(socket.binaryType).toBe("arraybuffer");

    const data: string[] = [];
    const exits: number[] = [];
    const onData = new Channel<ArrayBuffer>((buf) =>
      data.push(new TextDecoder().decode(buf)),
    );
    const onExit = new Channel<number>((code) => exits.push(code));

    const opened = client.invoke<number>("pty_open", {
      cols: 80,
      rows: 24,
      cwd: null,
      onData,
      onExit,
    });

    expect(socket.sent).toHaveLength(1);
    const call = socket.sent[0];
    if (call.kind !== "CALL") throw new Error(`sent ${call.kind}`);
    expect(call.cmd).toBe("pty_open");
    expect(call.args).toMatchObject({ cols: 80, rows: 24, cwd: null });
    const dataId = channelIdOf(call.args.onData);
    const exitId = channelIdOf(call.args.onExit);
    expect(dataId).toBe(onData.id);
    expect(exitId).toBe(onExit.id);

    const bytes = (s: string) => new TextEncoder().encode(s);
    // Streamed output may overtake the reply and arrive out of order.
    socket.deliver({
      kind: "CH_RAW",
      channel: dataId,
      index: 2,
      bytes: bytes("c"),
    });
    socket.deliver({
      kind: "CH_RAW",
      channel: dataId,
      index: 0,
      bytes: bytes("a"),
    });
    expect(data).toEqual(["a"]);
    socket.deliver({ kind: "OK_JSON", id: call.id, value: 7 });
    socket.deliver({
      kind: "CH_RAW",
      channel: dataId,
      index: 1,
      bytes: bytes("b"),
    });
    expect(data).toEqual(["a", "b", "c"]);
    socket.deliver({ kind: "CH_END", channel: dataId, index: 3 });
    socket.deliver({ kind: "CH_JSON", channel: exitId, index: 0, payload: 0 });
    socket.deliver({ kind: "CH_END", channel: exitId, index: 1 });
    expect(exits).toEqual([0]);
    expect(await opened).toBe(7);

    const written = client.invoke("pty_write", bytes("ls\r"), {
      headers: { "x-pty-id": "7" },
    });
    const raw = socket.sent[1];
    if (raw.kind !== "CALL_RAW") throw new Error(`sent ${raw.kind}`);
    expect(raw.cmd).toBe("pty_write");
    expect(raw.headers).toEqual([["x-pty-id", "7"]]);
    expect(new TextDecoder().decode(raw.body)).toBe("ls\r");
    socket.deliver({ kind: "OK_JSON", id: raw.id, value: null });
    expect(await written).toBeNull();

    const refused = client.invoke("pty_close", { id: 99 });
    socket.deliver({
      kind: "ERR",
      id: socket.sent[2].id,
      message: "no session",
    });
    await expect(refused).rejects.toBe("no session");

    const hanging = [
      client.invoke("get_launch_dir"),
      client.invoke("pty_write", new Uint8Array([1]).buffer, {
        headers: { "x-pty-id": "7" },
      }),
    ].map((p) => p.catch((e: unknown) => e));
    socket.hangUp();
    for (const err of await Promise.all(hanging)) {
      expect(err).toBeInstanceOf(RemoteError);
      expect((err as RemoteError).kind).toBe("disconnected");
    }
    const late = await client.invoke("get_launch_dir").catch((e: unknown) => e);
    expect((late as RemoteError).kind).toBe("disconnected");
  });

  // Pause is never unpairing. A phone told it was rejected reads that as
  // "this desktop dropped me", and the user's next move is to pair again.
  it("says the desktop paused the link rather than that it rejected the phone", async () => {
    const client = createRpcClient(socket);
    const why: string[] = [];
    client.onClose((e) => why.push(e.message));

    socket.hangUp(CLOSE.PAUSED);

    expect(why).toEqual(["the desktop paused the link"]);
  });

  it("answers an OK_RAW reply with an ArrayBuffer, as Tauri's raw response does", async () => {
    const client = createRpcClient(socket);
    const read = client.invoke<ArrayBuffer>("fs_read_bytes", { path: "/x" });
    socket.deliver({
      kind: "OK_RAW",
      id: socket.sent[0].id,
      bytes: Uint8Array.of(1, 2),
    });
    const got = await read;
    expect(got).toBeInstanceOf(ArrayBuffer);
    expect([...new Uint8Array(got)]).toEqual([1, 2]);
  });

  it("delivers an EVENT frame to its listen handler through runCallback", async () => {
    const client = createRpcClient(socket);
    const seen: unknown[] = [];
    const handler = transformCallback((e: unknown) => seen.push(e));
    const listening = client.invoke("plugin:event|listen", {
      event: "fs-changed",
      target: { kind: "Any" },
      handler,
    });
    socket.deliver({ kind: "OK_JSON", id: socket.sent[0].id, value: 3 });
    await listening;
    socket.deliver({
      kind: "EVENT",
      handler,
      event: "fs-changed",
      id: 3,
      payload: { path: "/a" },
    });
    expect(seen).toEqual([
      { event: "fs-changed", id: 3, payload: { path: "/a" } },
    ]);
  });

  it("refuses headers on a JSON call rather than dropping them", async () => {
    const client = createRpcClient(socket);
    const err = await client
      .invoke("pty_resize", { id: 1 }, { headers: { "x-pty-id": "1" } })
      .catch((e: unknown) => e);
    expect((err as RemoteError).kind).toBe("unsupported");
    expect(socket.sent).toHaveLength(0);
  });

  it("fails the link typed on a reply for no in-flight call, closing the socket", async () => {
    const client = createRpcClient(socket);
    const pending = client.invoke("get_launch_dir");
    socket.deliver({ kind: "OK_JSON", id: 4242, value: 1 });
    const err = await pending.catch((e: unknown) => e);
    expect((err as RemoteError).kind).toBe("protocol");
    expect((err as Error).message).toContain("4242");
    expect(socket.closedWith).toBeDefined();
  });

  it("fails the link typed on a channel frame for a channel it never sent", async () => {
    const client = createRpcClient(socket);
    const pending = client.invoke("get_launch_dir");
    socket.deliver({ kind: "CH_END", channel: 5, index: 0 });
    expect(((await pending.catch((e: unknown) => e)) as RemoteError).kind).toBe(
      "protocol",
    );
  });

  it("fails the link typed on a text frame", async () => {
    const client = createRpcClient(socket);
    const pending = client.invoke("get_launch_dir");
    socket.deliverRaw("hello");
    expect(((await pending.catch((e: unknown) => e)) as RemoteError).kind).toBe(
      "protocol",
    );
  });

  it("ends every live channel when the link drops, after the close listeners ran", () => {
    const delivered: [number, unknown][] = [];
    const order: string[] = [];
    const client = createRpcClient(socket, {
      runCallback: (id, data) => {
        order.push("channel");
        delivered.push([id, data]);
      },
    });
    client.onClose(() => order.push("close-listener"));
    void client
      .invoke("remote_pty_attach", { id: 7, onData: "__CHANNEL__:41" })
      .catch(() => {});
    socket.deliver({ kind: "CH_JSON", channel: 41, index: 0, payload: 1 });
    socket.hangUp();

    expect(delivered).toEqual([
      [41, { message: 1, index: 0 }],
      [41, { end: true, index: 1 }],
    ]);
    // A consumer tells a dropped link from an ended session by the close
    // listener, so the listener must have run before the channel's end.
    expect(order).toEqual(["channel", "close-listener", "channel"]);
  });

  // A call the link dropped under may have reached the desktop and done its
  // work; one refused before it left certainly did not. A caller showing
  // "not sent" needs the difference, or it invites doing the work twice.
  it("tells a call that never left from one the link dropped under", async () => {
    const client = createRpcClient(socket);
    const inFlight = client
      .invoke("hylla_card_answer")
      .catch((e: unknown) => e);
    socket.hangUp();
    const late = client.invoke("hylla_card_answer").catch((e: unknown) => e);

    const throwing = new FakeSocket();
    throwing.send = () => {
      throw new Error("socket is closing");
    };
    const refused = createRpcClient(throwing)
      .invoke("hylla_card_answer")
      .catch((e: unknown) => e);

    expect(
      [await inFlight, await late, await refused].map((e) => [
        (e as RemoteError).kind,
        (e as RemoteError).unsent,
      ]),
    ).toEqual([
      ["disconnected", false],
      ["disconnected", true],
      ["disconnected", true],
    ]);
  });

  it("close() rejects in-flight calls typed and closes the socket", async () => {
    const client = createRpcClient(socket);
    const pending = client.invoke("get_launch_dir").catch((e: unknown) => e);
    client.close();
    expect(((await pending) as RemoteError).kind).toBe("disconnected");
    expect(socket.closedWith).toBe(1000);
  });
});
