/**
 * The phone's `invoke` over the paired link: every desktop command becomes a
 * CALL or CALL_RAW frame and every reply, channel message and event re-enters
 * the webview through the runtime's own `runCallback`, so `Channel` ordering and
 * `listen` handlers behave exactly as they do against a local backend.
 */

import {
  type InvokeArgs,
  type InvokeOptions,
  SERIALIZE_TO_IPC_FN,
} from "@tauri-apps/api/core";
import type { WebSocketLike } from "./connection";
import { CLOSE, type CloseInfo, decodeClose } from "./frames";
import {
  type DesktopFrame,
  decodeDesktopFrame,
  encodePhoneFrame,
  type PhoneFrame,
} from "./rpcFrames";

export type RemoteErrorKind = "disconnected" | "protocol" | "unsupported";

export class RemoteError extends Error {
  override readonly name = "RemoteError";

  constructor(
    readonly kind: RemoteErrorKind,
    message: string,
    /** The link's own close, when the desktop ended it: what tells a pause or a revocation from a drop. */
    readonly close?: CloseInfo,
    /**
     * The call never left the phone, so the desktop did nothing. False when
     * the link dropped under a call already sent: the desktop may have done it.
     */
    readonly unsent: boolean = false,
  ) {
    super(message);
  }
}

/** `window.__TAURI_INTERNALS__.runCallback`: the path Tauri itself uses to answer the webview. */
export type RunCallback = (id: number, data: unknown) => void;

export interface RpcClientOptions {
  runCallback?: RunCallback;
}

export interface RpcClient {
  invoke<T>(
    cmd: string,
    args?: InvokeArgs,
    options?: InvokeOptions,
  ): Promise<T>;
  /** Rejects every in-flight call as `disconnected`; later calls reject the same way. */
  close(): void;
  readonly closed: boolean;
  /** Runs once when the link ends, however it ends. */
  onClose(fn: (reason: RemoteError) => void): void;
}

// Tauri's Rust side recognises a Channel argument by this prefix on its serialized form.
const CHANNEL_PREFIX = "__CHANNEL__:";

interface Pending {
  resolve(value: unknown): void;
  reject(reason: unknown): void;
}

function runtimeRunCallback(): RunCallback {
  const internals = (
    globalThis as { __TAURI_INTERNALS__?: { runCallback?: unknown } }
  ).__TAURI_INTERNALS__;
  const run = internals?.runCallback;
  if (typeof run !== "function") {
    throw new Error(
      "the Tauri runtime has no __TAURI_INTERNALS__.runCallback; the rpc client cannot deliver replies",
    );
  }
  return (id, data) => run.call(internals, id, data);
}

function isPlainObject(v: object): boolean {
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
}

/** Tauri's IPC serialization (`process-ipc-message-fn.js`), noting every Channel it passes. */
function toIpc(v: unknown, channels: number[]): unknown {
  if (typeof v === "string") {
    if (v.startsWith(CHANNEL_PREFIX)) {
      const id = Number(v.slice(CHANNEL_PREFIX.length));
      if (Number.isInteger(id)) channels.push(id);
    }
    return v;
  }
  if (typeof v !== "object" || v === null) return v;
  if (v instanceof Map) return toIpc(Object.fromEntries(v.entries()), channels);
  if (v instanceof Uint8Array) return Array.from(v);
  if (v instanceof ArrayBuffer) return Array.from(new Uint8Array(v));
  if (SERIALIZE_TO_IPC_FN in v) {
    const serialize = (v as Record<string, unknown>)[SERIALIZE_TO_IPC_FN];
    if (typeof serialize === "function") {
      return toIpc(serialize.call(v), channels);
    }
  }
  if (Array.isArray(v)) return v.map((x) => toIpc(x, channels));
  if (!isPlainObject(v)) return v;
  const out: Record<string, unknown> = {};
  for (const [k, x] of Object.entries(v)) out[k] = toIpc(x, channels);
  return out;
}

function rawBody(args: ArrayBuffer | ArrayBufferView): Uint8Array {
  return args instanceof ArrayBuffer
    ? new Uint8Array(args)
    : new Uint8Array(args.buffer, args.byteOffset, args.byteLength);
}

export function createRpcClient(
  socket: WebSocketLike,
  options: RpcClientOptions = {},
): RpcClient {
  const runCallback = options.runCallback ?? runtimeRunCallback();
  const pending = new Map<number, Pending>();
  /** Live channel to the index its next message takes, so a link that drops can end it in order. */
  const channels = new Map<number, number>();
  const closeListeners: ((reason: RemoteError) => void)[] = [];
  let nextId = 1;
  let ended: RemoteError | null = null;

  socket.binaryType = "arraybuffer";

  const end = (reason: RemoteError) => {
    if (ended) return;
    ended = reason;
    const calls = [...pending.values()];
    const live = [...channels.entries()];
    pending.clear();
    channels.clear();
    for (const p of calls) p.reject(reason);
    // Before the channel ends: a stream reader tells a dropped link from a
    // session the desktop closed only by what the close listeners already did.
    for (const fn of closeListeners) fn(reason);
    for (const [channel, index] of live)
      runCallback(channel, { end: true, index });
  };

  const violate = (message: string) => {
    if (ended) return;
    end(new RemoteError("protocol", message));
    socket.close(1000, "protocol");
  };

  const settle = (id: number, kind: string): Pending | undefined => {
    const p = pending.get(id);
    if (!p) {
      violate(`desktop sent ${kind} for id ${id}, which has no call in flight`);
      return undefined;
    }
    pending.delete(id);
    return p;
  };

  const route = (channel: number, kind: string): boolean => {
    if (channels.has(channel)) return true;
    violate(
      `desktop sent ${kind} for channel ${channel}, which no call carried`,
    );
    return false;
  };

  const receive = (f: DesktopFrame) => {
    switch (f.kind) {
      case "OK_JSON":
        settle(f.id, f.kind)?.resolve(f.value);
        return;
      case "OK_RAW":
        settle(f.id, f.kind)?.resolve(f.bytes.slice().buffer);
        return;
      case "ERR":
        // Tauri rejects with the command's serialized error, which is this string.
        settle(f.id, f.kind)?.reject(f.message);
        return;
      case "CH_JSON":
        if (route(f.channel, f.kind)) {
          channels.set(f.channel, f.index + 1);
          runCallback(f.channel, { message: f.payload, index: f.index });
        }
        return;
      case "CH_RAW":
        if (route(f.channel, f.kind)) {
          channels.set(f.channel, f.index + 1);
          runCallback(f.channel, {
            message: f.bytes.slice().buffer,
            index: f.index,
          });
        }
        return;
      case "CH_END":
        if (route(f.channel, f.kind)) {
          channels.delete(f.channel);
          runCallback(f.channel, { end: true, index: f.index });
        }
        return;
      case "EVENT":
        runCallback(f.handler, {
          event: f.event,
          id: f.id,
          payload: f.payload,
        });
        return;
    }
  };

  socket.addEventListener("message", (ev) => {
    if (ended) return;
    if (!(ev.data instanceof ArrayBuffer)) {
      violate("desktop sent a non-binary rpc frame");
      return;
    }
    let frame: DesktopFrame;
    try {
      frame = decodeDesktopFrame(new Uint8Array(ev.data));
    } catch (e) {
      violate(e instanceof Error ? e.message : String(e));
      return;
    }
    receive(frame);
  });

  socket.addEventListener("close", (ev) => {
    end(
      new RemoteError(
        "disconnected",
        // A pause is not an unpairing, and the phone is the only place the
        // difference is visible: told it was rejected, the user pairs again.
        ev.code === CLOSE.PAUSED
          ? "the desktop paused the link"
          : `link to the desktop closed (${ev.code}${ev.reason ? ` ${ev.reason}` : ""})`,
        decodeClose(ev.code, ev.reason),
      ),
    );
  });

  socket.addEventListener("error", (ev) => {
    // The native link reports why it failed; a browser WebSocket error carries nothing.
    const why = ev instanceof Error ? `: ${ev.message}` : "";
    end(new RemoteError("disconnected", `link to the desktop failed${why}`));
  });

  const frameFor = (
    id: number,
    cmd: string,
    args: InvokeArgs | undefined,
    invokeOptions: InvokeOptions | undefined,
    carried: number[],
  ): PhoneFrame => {
    if (args instanceof ArrayBuffer || ArrayBuffer.isView(args)) {
      return {
        kind: "CALL_RAW",
        id,
        cmd,
        // `Headers` is what Tauri's own raw path builds, so names arrive lower-cased as there.
        headers: [...new Headers(invokeOptions?.headers ?? {}).entries()],
        body: rawBody(args),
      };
    }
    if (Array.isArray(args)) {
      throw new RemoteError(
        "unsupported",
        `\`${cmd}\`: a number[] raw body has no byte form the desktop can trust; pass a Uint8Array`,
      );
    }
    if (invokeOptions?.headers !== undefined) {
      throw new RemoteError(
        "unsupported",
        `\`${cmd}\`: a CALL frame carries no headers; only a raw (ArrayBuffer/Uint8Array) call can send them`,
      );
    }
    return {
      kind: "CALL",
      id,
      cmd,
      args: toIpc(args ?? {}, carried) as Record<string, unknown>,
    };
  };

  return {
    invoke<T>(
      cmd: string,
      args?: InvokeArgs,
      invokeOptions?: InvokeOptions,
    ): Promise<T> {
      if (ended) {
        return Promise.reject(
          new RemoteError(
            "disconnected",
            `${ended.message}: cannot run \`${cmd}\``,
            undefined,
            true,
          ),
        );
      }
      const id = nextId++;
      const carried: number[] = [];
      let bytes: Uint8Array<ArrayBuffer>;
      try {
        bytes = encodePhoneFrame(
          frameFor(id, cmd, args, invokeOptions, carried),
        );
      } catch (e) {
        return Promise.reject(e);
      }
      return new Promise<T>((resolve, reject) => {
        pending.set(id, {
          resolve: resolve as (value: unknown) => void,
          reject,
        });
        // Registered before sending: a stream's first message may overtake the reply.
        for (const c of carried) channels.set(c, 0);
        try {
          socket.send(bytes);
        } catch (e) {
          pending.delete(id);
          reject(
            new RemoteError(
              "disconnected",
              `\`${cmd}\` could not be sent: ${e instanceof Error ? e.message : String(e)}`,
              undefined,
              true,
            ),
          );
        }
      });
    },
    close() {
      if (ended) return;
      end(
        new RemoteError(
          "disconnected",
          "link to the desktop was closed by this device",
        ),
      );
      socket.close(1000);
    },
    get closed() {
      return ended !== null;
    },
    onClose(fn) {
      if (ended) fn(ended);
      else closeListeners.push(fn);
    },
  };
}
