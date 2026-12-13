// @vitest-environment jsdom

import { createHash } from "node:crypto";
import { desktop } from "@/features/kanban/desktop.test-support";
import { BoardReader } from "@/lib/boardReader";
import { tauriInvoke } from "@/lib/hylla/transport";
import { installRpcLink } from "@/mobile/ipc/link";
import { Channel, transformCallback } from "@tauri-apps/api/core";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BoardRequestPending, boardTransfer } from "./boardTransfer";
import type { SendOptions, SocketEventMap, WebSocketLike } from "./connection";
import { SHIPPED_MAX_FRAME } from "./frameBound.test-support";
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
  /** What each send was asked beside its frame, by command. */
  readonly sendOptions: [string, SendOptions | undefined][] = [];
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

  send(data: Uint8Array<ArrayBuffer>, options?: SendOptions): void {
    const frame = decodePhoneFrame(data, SHIPPED_MAX_FRAME);
    this.sent.push(frame);
    this.sendOptions.push([frame.cmd, options]);
  }

  close(code?: number): void {
    this.closedWith = code ?? 1000;
  }

  deliver(frame: DesktopFrame): void {
    const data = encodeDesktopFrame(frame, SHIPPED_MAX_FRAME).buffer;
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

/** The bound a real link's ADMIT declares, as the desktop ships it. */
const BOUND = { maxFrame: SHIPPED_MAX_FRAME };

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
  it.each([
    1023, 1024, 1025, 8191, 8192, 8193, 10239, 10240, 10241,
  ])("preserves replay size triples and following output in a %i-byte JSON frame", async (length) => {
    const client = createRpcClient(socket, BOUND);
    const received: unknown[] = [];
    const channel = new Channel<unknown>((message) => received.push(message));
    const attached = client.invoke("remote_pty_attach", {
      id: 7,
      onData: channel,
    });
    const call = socket.sent[0];
    const sizes = Array.from(
      { length: Math.floor((length - 100) / 24) },
      (_, n) => [Math.floor(n / 2) * 4096, 126, 60 + (n % 2)],
    );
    const payload = { replay: "sizes", sizes };
    const encoded = encodeDesktopFrame(
      { kind: "CH_JSON", channel: channel.id, index: 0, payload },
      SHIPPED_MAX_FRAME,
    );
    expect(encoded.length).toBeLessThanOrEqual(length);
    const padded = new Uint8Array(length);
    padded.fill(32);
    padded.set(encoded);
    socket.deliverRaw(padded.buffer);
    socket.deliver({
      kind: "CH_RAW",
      channel: channel.id,
      index: 1,
      bytes: new TextEncoder().encode("sentinel"),
    });
    socket.deliver({ kind: "OK_JSON", id: call.id, value: null });
    await attached;
    expect(received[0]).toEqual(payload);
    expect(new TextDecoder().decode(received[1] as ArrayBuffer)).toBe(
      "sentinel",
    );
    expect(socket.closedWith).toBeUndefined();
    client.close();
  });

  it("pty_open with two Channels delivers CH frames in index order via runCallback; raw pty_write sends CALL_RAW with x-pty-id; close rejects in-flight calls typed", async () => {
    const client = createRpcClient(socket, BOUND);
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
  it("says the computer paused the link rather than that it rejected the phone", async () => {
    const client = createRpcClient(socket, BOUND);
    const why: string[] = [];
    client.onClose((e) => why.push(e.message));

    socket.hangUp(CLOSE.PAUSED);

    expect(why).toEqual(["the computer paused the link"]);
  });

  it("answers an OK_RAW reply with an ArrayBuffer, as Tauri's raw response does", async () => {
    const client = createRpcClient(socket, BOUND);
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
    const client = createRpcClient(socket, BOUND);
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
    const client = createRpcClient(socket, BOUND);
    const err = await client
      .invoke("pty_resize", { id: 1 }, { headers: { "x-pty-id": "1" } })
      .catch((e: unknown) => e);
    expect((err as RemoteError).kind).toBe("unsupported");
    expect(socket.sent).toHaveLength(0);
  });

  it("fails the link typed on a reply for no in-flight call, closing the socket", async () => {
    const client = createRpcClient(socket, BOUND);
    const pending = client.invoke("get_launch_dir");
    socket.deliver({ kind: "OK_JSON", id: 4242, value: 1 });
    const err = await pending.catch((e: unknown) => e);
    expect((err as RemoteError).kind).toBe("protocol");
    expect((err as Error).message).toContain("4242");
    expect(socket.closedWith).toBeDefined();
  });

  it("fails the link typed on a channel frame for a channel it never sent", async () => {
    const client = createRpcClient(socket, BOUND);
    const pending = client.invoke("get_launch_dir");
    socket.deliver({ kind: "CH_END", channel: 5, index: 0 });
    expect(((await pending.catch((e: unknown) => e)) as RemoteError).kind).toBe(
      "protocol",
    );
  });

  it("fails the link typed on a text frame", async () => {
    const client = createRpcClient(socket, BOUND);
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
      ...BOUND,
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
    const client = createRpcClient(socket, BOUND);
    const inFlight = client
      .invoke("hylla_card_answer")
      .catch((e: unknown) => e);
    socket.hangUp();
    const late = client.invoke("hylla_card_answer").catch((e: unknown) => e);

    const throwing = new FakeSocket();
    throwing.send = () => {
      throw new Error("socket is closing");
    };
    const refused = createRpcClient(throwing, BOUND)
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
    const client = createRpcClient(socket, BOUND);
    const pending = client.invoke("get_launch_dir").catch((e: unknown) => e);
    client.close();
    expect(((await pending) as RemoteError).kind).toBe("disconnected");
    expect(socket.closedWith).toBe(1000);
  });

  it("a quiet call asks its socket to send quietly, and any other call asks nothing", async () => {
    const client = createRpcClient(socket, BOUND);
    const quiet = client
      .invoke("hylla_kanban_board_mark", {}, { pace: "quiet" })
      .catch(() => undefined);
    const typed = client.invoke("hylla_draft_save", {}).catch(() => undefined);
    expect(socket.sendOptions).toEqual([
      ["hylla_kanban_board_mark", { pace: "quiet" }],
      ["hylla_draft_save", undefined],
    ]);
    client.close();
    await Promise.all([quiet, typed]);
  });

  // A part is the rest of the same answer, so it is as quiet as the call it belongs to.
  it("the parts of a quiet call's held answer are asked for quietly, and the parts of any other are not", async () => {
    const body = new TextEncoder().encode(JSON.stringify({ at: 3 }));
    const sha256 = createHash("sha256").update(body).digest("hex");
    const client = createRpcClient(socket, BOUND);
    for (const [cmd, options] of [
      ["hylla_kanban_board_since", { pace: "quiet" }],
      ["hylla_kanban_card", undefined],
    ] as const) {
      const answer = client.invoke(cmd, {}, options);
      const call = socket.sent[socket.sent.length - 1];
      const asked = socket.sent.length + 1;
      socket.deliver({
        kind: "OK_SPLIT",
        id: call.id,
        split: {
          token: 4,
          kind: "json",
          total_bytes: body.length,
          part_bytes: body.length,
          sha256,
        },
      });
      await vi.waitFor(() => expect(socket.sent.length).toBe(asked));
      socket.deliver({
        kind: "OK_RAW",
        id: socket.sent[asked - 1].id,
        bytes: body,
      });
      expect(await answer).toEqual({ at: 3 });
    }
    expect(socket.sendOptions).toEqual([
      ["hylla_kanban_board_since", { pace: "quiet" }],
      ["rpc_part", { pace: "quiet" }],
      ["hylla_kanban_card", undefined],
      ["rpc_part", undefined],
    ]);
    client.close();
  });

  /**
   * Plays the desktop for one held answer: announces it, then answers each
   * `rpc_part` the client asks for with the bytes at that offset. `tamper`
   * changes the body the parts are cut from, as a misplaced part would.
   */
  async function splitAnswer(
    cmd: string,
    body: Uint8Array,
    kind: "json" | "raw",
    partBytes: number,
    tamper?: (b: Uint8Array) => Uint8Array,
  ): Promise<{ result: unknown; parts: number[] }> {
    const client = createRpcClient(socket, BOUND);
    const result = client.invoke(cmd, {}).catch((e: unknown) => e);
    const call = socket.sent[0];
    const sha = createHash("sha256").update(body).digest("hex");
    socket.deliver({
      kind: "OK_SPLIT",
      id: call.id,
      split: {
        token: 4,
        kind,
        total_bytes: body.length,
        part_bytes: partBytes,
        sha256: sha,
      },
    });
    const served = tamper ? tamper(body) : body;
    const parts: number[] = [];
    let at = 0;
    while (at < body.length) {
      await vi.waitFor(() => expect(socket.sent.length).toBe(parts.length + 2));
      const ask = socket.sent[parts.length + 1];
      if (ask.kind !== "CALL") throw new Error(`sent ${ask.kind}`);
      expect([ask.cmd, ask.args]).toEqual([
        "rpc_part",
        { token: 4, offset: at },
      ]);
      const part = served.slice(at, at + partBytes);
      socket.deliver({ kind: "OK_RAW", id: ask.id, bytes: part });
      parts.push(part.length);
      at += part.length;
    }
    return { result: await result, parts };
  }

  it.each([
    0, 72,
  ])("completes a slow board read from write %i across multiple deadlines", async (since) => {
    vi.useFakeTimers();
    const client = createRpcClient(socket, BOUND);
    installRpcLink(client);
    const cmd = "hylla_kanban_board_since";
    mockIPC((name, args) => client.invoke(name, args));
    try {
      const result = tauriInvoke(cmd, { request: { since } });
      const value = { since, at: 90 };
      const body = new TextEncoder().encode(JSON.stringify(value));
      const width = Math.ceil(body.byteLength / 3);
      await vi.advanceTimersByTimeAsync(0);
      socket.deliver({
        kind: "OK_SPLIT",
        id: socket.sent[0].id,
        split: {
          token: 5,
          kind: "json",
          total_bytes: body.length,
          part_bytes: width,
          sha256: createHash("sha256").update(body).digest("hex"),
        },
      });
      for (let offset = 0; offset < body.length; offset += width) {
        await vi.advanceTimersByTimeAsync(6000);
        expect(boardTransfer.snapshot()).toEqual({
          received: offset,
          total: body.length,
        });
        const ask = socket.sent[socket.sent.length - 1];
        expect(ask).toMatchObject({
          cmd: "rpc_part",
          args: { token: 5, offset },
        });
        socket.deliver({
          kind: "OK_RAW",
          id: ask.id,
          bytes: body.slice(offset, offset + width),
        });
      }
      expect(await result).toEqual(value);
      expect(boardTransfer.snapshot()).toBeNull();
      expect(socket.sent.filter((f) => f.cmd === cmd)).toHaveLength(1);
    } finally {
      client.close();
      vi.useRealTimers();
    }
  });

  it.each([
    ["hylla_kanban_board_since", "The board is busy.", true],
    ["hylla_kanban_board_since", "The board is busy", false],
    ["hylla_kanban_board_mark", "The board is busy.", false],
  ] as const)("classifies the ERR for %s: %s", async (cmd, message, pending) => {
    const client = createRpcClient(socket, BOUND);
    const reply = client.invoke(cmd);
    socket.deliver({ kind: "ERR", id: socket.sent[0].id, message });
    if (pending)
      await expect(reply).rejects.toBeInstanceOf(BoardRequestPending);
    else await expect(reply).rejects.toBe(message);
  });

  it("stops after a missing first reply and manual retry sends a fresh request", async () => {
    vi.useFakeTimers();
    const rpc = createRpcClient(socket, BOUND);
    installRpcLink(rpc);
    const cmd = "hylla_kanban_board_since";
    const d = desktop({
      hylla_kanban_board_since: (args) => rpc.invoke(cmd, args),
    });
    const reader = new BoardReader(d.client);
    const stop = reader.watch(() => {}, 1000);
    try {
      await vi.advanceTimersByTimeAsync(120_000);
      expect(reader.current.retryStopped).toBe(true);
      const count = socket.sent.length;
      const next = reader.refresh();
      await vi.advanceTimersByTimeAsync(0);
      expect(socket.sent).toHaveLength(count + 1);
      socket.deliver({
        kind: "ERR",
        id: socket.sent[count].id,
        message: "Test stopped the new read",
      });
      await next;
    } finally {
      stop();
      rpc.close();
      vi.useRealTimers();
    }
  });

  it("takes a board reply built after ten seconds within the desktop's declared wait", async () => {
    vi.useFakeTimers();
    const client = createRpcClient(socket, { ...BOUND, acceptSplits: true });
    try {
      socket.deliver({
        kind: "OK_JSON",
        id: socket.sent[0].id,
        value: { board_start_wait_ms: 45_000 },
      });
      await vi.advanceTimersByTimeAsync(0);
      const read = client
        .invoke("hylla_kanban_board_since")
        .catch((e: unknown) => e);
      await vi.advanceTimersByTimeAsync(20_000);
      socket.deliver({
        kind: "OK_JSON",
        id: socket.sent[1].id,
        value: { at: 75 },
      });
      expect(await read).toEqual({ at: 75 });
    } finally {
      client.close();
      vi.useRealTimers();
    }
  });

  it("keeps the failed board read visible when cancellation is unavailable on an old desktop", async () => {
    const client = createRpcClient(socket, BOUND);
    try {
      installRpcLink(client);
      mockIPC((cmd, args) => client.invoke(cmd, args));
      const result = tauriInvoke("hylla_kanban_board_since").catch(String);
      await vi.waitFor(() => expect(socket.sent).toHaveLength(1));
      socket.deliver({
        kind: "OK_SPLIT",
        id: socket.sent[0].id,
        split: {
          kind: "json",
          token: 5,
          total_bytes: 4,
          part_bytes: 2,
          sha256: "0".repeat(64),
        },
      });
      socket.deliver({
        kind: "ERR",
        id: socket.sent[1].id,
        message: "The board part is no longer available.",
      });
      await vi.waitFor(() =>
        expect(socket.sent[2]?.cmd).toBe("rpc_parts_cancel"),
      );
      socket.deliver({
        kind: "ERR",
        id: socket.sent[2].id,
        message: "rpc_parts_cancel is not declared in this desktop",
      });
      expect(await result).toMatch(
        /board part is no longer available.*update the desktop app/i,
      );
    } finally {
      client.close();
    }
  });

  it.each([
    true,
    false,
  ])("negotiated release is best effort; valid payload: %s", async (valid) => {
    const client = createRpcClient(socket, { ...BOUND, acceptSplits: true });
    try {
      socket.deliver({
        kind: "OK_JSON",
        id: socket.sent[0].id,
        value: { explicit_release: true },
      });
      await Promise.resolve();
      const result = client.invoke("hylla_kanban_board_since").catch(String);
      const bytes = new TextEncoder().encode("1");
      socket.deliver({
        kind: "OK_SPLIT",
        id: socket.sent[1].id,
        split: {
          kind: "json",
          token: 7,
          total_bytes: 1,
          part_bytes: 1,
          sha256: createHash("sha256").update(bytes).digest("hex"),
        },
      });
      expect(socket.sent[2]).toMatchObject({
        cmd: "rpc_part",
        args: { keep_until_release: true },
      });
      if (valid)
        socket.deliver({ kind: "OK_RAW", id: socket.sent[2].id, bytes });
      else
        socket.deliver({
          kind: "ERR",
          id: socket.sent[2].id,
          message: "Original part error",
        });
      await vi.waitFor(() =>
        expect(socket.sent[3]).toMatchObject({
          cmd: "rpc_parts_cancel",
          args: { token: 7 },
        }),
      );
      socket.deliver({
        kind: "ERR",
        id: socket.sent[3].id,
        message: "Release failed",
      });
      expect(await result).toEqual(valid ? 1 : "Original part error");
    } finally {
      client.close();
    }
  });

  it("waits for the original final part without queuing a duplicate", async () => {
    vi.useFakeTimers();
    const client = createRpcClient(socket, BOUND);
    try {
      const result = client.invoke("hylla_kanban_board_since");
      const bytes = new TextEncoder().encode("1234");
      socket.deliver({
        kind: "OK_SPLIT",
        id: socket.sent[0].id,
        split: {
          kind: "json",
          token: 7,
          total_bytes: 4,
          part_bytes: 2,
          sha256: createHash("sha256").update(bytes).digest("hex"),
        },
      });
      socket.deliver({
        kind: "OK_RAW",
        id: socket.sent[1].id,
        bytes: bytes.slice(0, 2),
      });
      await vi.advanceTimersByTimeAsync(10_001);
      const original = socket.sent[2];
      expect(socket.sent).toHaveLength(3);
      socket.deliver({
        kind: "OK_RAW",
        id: original.id,
        bytes: bytes.slice(2),
      });
      expect(await result).toBe(1234);
    } finally {
      client.close();
      vi.useRealTimers();
    }
  });

  it("an answer held on the desktop is read part by part, checked, and resolves as the call's own answer", async () => {
    const value = { cards: Array.from({ length: 300 }, (_, i) => `card ${i}`) };
    const text = new TextEncoder().encode(JSON.stringify(value));
    const json = await splitAnswer(
      "hylla_kanban_board_since",
      text,
      "json",
      1000,
    );
    expect(json.result).toEqual(value);
    expect(json.parts).toEqual(
      Array.from({ length: Math.ceil(text.length / 1000) }, (_, i) =>
        Math.min(1000, text.length - i * 1000),
      ),
    );

    socket = new FakeSocket();
    const bytes = Uint8Array.from({ length: 2501 }, (_, i) => (i * 7) % 251);
    const raw = await splitAnswer("hylla_attachment_read", bytes, "raw", 1000);
    expect(new Uint8Array(raw.result as ArrayBuffer)).toEqual(bytes);
  });

  it("parts that do not make the held answer fail the call loudly, naming it", async () => {
    // Period 251, so the two halves differ and swapping them changes the body.
    const bytes = Uint8Array.from({ length: 2048 }, (_, i) => (i * 7) % 251);
    const swapped = await splitAnswer(
      "hylla_kanban_board_since",
      bytes,
      "raw",
      1024,
      (b) => Uint8Array.from([...b.slice(1024), ...b.slice(0, 1024)]),
    );
    expect(swapped.result).toBeInstanceOf(RemoteError);
    expect((swapped.result as RemoteError).kind).toBe("protocol");
    expect((swapped.result as RemoteError).message).toContain(
      "hylla_kanban_board_since",
    );
  });

  it("says it reads split answers first on the link only when asked to, and a desktop that refuses it is warned of, not fatal", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    createRpcClient(socket, BOUND);
    expect(socket.sent).toEqual([]);

    const accepting = new FakeSocket();
    const client = createRpcClient(accepting, { ...BOUND, acceptSplits: true });
    const asked = client.invoke("get_launch_dir");
    expect(accepting.sent.map((f) => f.cmd)).toEqual([
      "rpc_split_accept",
      "get_launch_dir",
    ]);
    // A desktop built before splits refuses the call by name.
    accepting.deliver({
      kind: "ERR",
      id: accepting.sent[0].id,
      message: '"rpc_split_accept" is not declared',
    });
    accepting.deliver({
      kind: "OK_JSON",
      id: accepting.sent[1].id,
      value: "/w",
    });
    expect(await asked).toBe("/w");
    await vi.waitFor(() =>
      expect(warn).toHaveBeenCalledWith(
        expect.stringContaining("does not read split answers"),
      ),
    );
    warn.mockRestore();
  });

  it("holds every frame to the bound the link declared, not to one of its own", async () => {
    const declared = 4096;
    const client = createRpcClient(socket, { maxFrame: declared });
    const big = client
      .invoke("fs_write_file", { path: "/x", text: "a".repeat(declared) })
      .catch((e: unknown) => e);
    expect(String(await big)).toContain(`the limit is ${declared}`);
    expect(socket.sent).toEqual([]);

    const pending = client.invoke("get_launch_dir").catch((e: unknown) => e);
    socket.deliver({
      kind: "OK_JSON",
      id: socket.sent[0].id,
      value: "b".repeat(declared),
    });
    const err = (await pending) as RemoteError;
    expect([err.kind, err.message.includes(`${declared}`)]).toEqual([
      "protocol",
      true,
    ]);
    expect(() => createRpcClient(new FakeSocket(), { maxFrame: 0 })).toThrow(
      RemoteError,
    );
  });
});
