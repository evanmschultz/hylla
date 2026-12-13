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
import {
  BoardRequestPending,
  BoardTransferError,
  beginBoardTransfer,
} from "./boardTransfer";
import type { SendOptions, WebSocketLike } from "./connection";
import { CLOSE, type CloseInfo, decodeClose } from "./frames";
import {
  type DesktopFrame,
  decodeDesktopFrame,
  encodePhoneFrame,
  type PhoneFrame,
  type RpcSplit,
} from "./rpcFrames";

/** The desktop's call that hands over one part of an answer it holds. */
const PART_CMD = "rpc_part";
const BOARD_CMD = "hylla_kanban_board_since";
const BOARD_PAGE_WAIT_MS = 10_000;
class BoardPageTimeout extends BoardTransferError {}

/** A stalled page must not hold the board reader or stop other link traffic. */
async function boardPage<T>(answer: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      answer,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () =>
            reject(
              new BoardPageTimeout("The board page took too long to answer."),
            ),
          BOARD_PAGE_WAIT_MS,
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}
/**
 * The call that tells the desktop this client reads split answers. Until it,
 * the desktop answers whole, as to a phone built before splits.
 */
const SPLIT_ACCEPT_CMD = "rpc_split_accept";

const utf8Strict = new TextDecoder("utf-8", { fatal: true });

async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const subtle = globalThis.crypto?.subtle;
  if (subtle === undefined) {
    throw new RemoteError(
      "unsupported",
      "this webview has no crypto.subtle, so a split answer cannot be checked",
    );
  }
  const digest = new Uint8Array(await subtle.digest("SHA-256", bytes));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
}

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
  /**
   * The largest frame either end sends: the bound the desktop declared in its
   * sealed ADMIT, as `link_open` reports it.
   */
  maxFrame: number;
  /**
   * Say first on the link that this client reads split answers, so a reply
   * larger than one part arrives in parts rather than refused.
   */
  acceptSplits?: boolean;
}

/** Tauri's own invoke options, and how the link paces the call's frame. */
export type RpcInvokeOptions = Partial<InvokeOptions> & SendOptions;

export interface RpcClient {
  invoke<T>(
    cmd: string,
    args?: InvokeArgs,
    options?: RpcInvokeOptions,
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
  /** What was called, so an answer read in parts can name it. */
  cmd: string;
  abandoned?: boolean;
  /** The call's pace, which its parts share: they are the rest of its answer. */
  send: SendOptions | undefined;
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
  options: RpcClientOptions,
): RpcClient {
  const runCallback = options.runCallback ?? runtimeRunCallback();
  const { maxFrame } = options;
  if (!Number.isSafeInteger(maxFrame) || maxFrame <= 0) {
    throw new RemoteError(
      "protocol",
      `the link's frame bound ${String(maxFrame)} is not a byte count; the desktop declares it in ADMIT`,
    );
  }
  const pending = new Map<number, Pending>();
  let explicitRelease = false;
  let boardStartWaitMs = BOARD_PAGE_WAIT_MS;
  /** Live channel to the index its next message takes, so a link that drops can end it in order. */
  const channels = new Map<number, number>();
  const closeListeners: ((reason: RemoteError) => void)[] = [];
  let boardStart: {
    id: number;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;
  let nextId = 1;
  let ended: RemoteError | null = null;

  socket.binaryType = "arraybuffer";

  const end = (reason: RemoteError) => {
    if (ended) return;
    ended = reason;
    if (boardStart) clearTimeout(boardStart.timer);
    boardStart = null;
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
    if (boardStart?.id === id) {
      clearTimeout(boardStart.timer);
      boardStart = null;
    }
    return p;
  };

  const route = (channel: number, kind: string): boolean => {
    if (channels.has(channel)) return true;
    violate(
      `desktop sent ${kind} for channel ${channel}, which no call carried`,
    );
    return false;
  };

  /**
   * An answer the desktop held because it is larger than one part: every
   * part asked for in turn, so the desktop never queues more than one and a
   * terminal's output passes between them. Taken as the answer only when its
   * length and SHA-256 match; anything else fails the call loudly.
   */
  const readSplit = async (
    { cmd, send }: Pending,
    split: RpcSplit,
    progress?: (received: number | null) => void,
  ): Promise<unknown> => {
    const retain = cmd === BOARD_CMD && explicitRelease;
    const body = new Uint8Array(split.total_bytes);
    let at = 0;
    while (at < split.total_bytes) {
      const ask = () =>
        invoke<ArrayBuffer>(
          PART_CMD,
          {
            token: split.token,
            offset: at,
            ...(retain && { keep_until_release: true }),
          },
          send,
        );
      const page = ask();
      let part: Uint8Array;
      try {
        part = new Uint8Array(
          await (cmd === BOARD_CMD
            ? boardPage(page).catch((error: unknown) => {
                if (!(error instanceof BoardPageTimeout) || ended) throw error;
                // Replies arrive in order. Another request for this offset can
                // only queue behind the original and delay the next part.
                return boardPage(page);
              })
            : page),
        );
      } catch (error) {
        if (cmd === BOARD_CMD && !ended) {
          const cleanup = boardPage(
            invoke("rpc_parts_cancel", { token: split.token }, send),
          );
          void cleanup.catch((cause: unknown) =>
            console.warn(
              "board: could not release the unfinished reply",
              cause,
            ),
          );
          if (!retain) {
            const why = error instanceof Error ? error.message : String(error);
            throw new BoardTransferError(
              `${why} Update the desktop app so this device can release unfinished board replies.`,
            );
          }
        }
        throw error;
      }
      if (
        part.length === 0 ||
        part.length > split.part_bytes ||
        at + part.length > split.total_bytes
      ) {
        throw new RemoteError(
          "protocol",
          `\`${cmd}\`: part at ${at} is ${part.length} bytes, outside a ${split.total_bytes}-byte answer in parts of ${split.part_bytes}`,
        );
      }
      body.set(part, at);
      at += part.length;
      progress?.(at);
    }
    const hash = await sha256Hex(body);
    if (hash !== split.sha256) {
      if (retain)
        void boardPage(
          invoke("rpc_parts_cancel", { token: split.token }, send),
        ).catch((cause: unknown) =>
          console.warn("board: could not release the damaged reply", cause),
        );
      throw new RemoteError(
        "protocol",
        `\`${cmd}\`: the ${split.total_bytes} bytes read in parts do not match the answer the desktop held`,
      );
    }
    if (retain)
      void boardPage(
        invoke("rpc_parts_cancel", { token: split.token }, send),
      ).catch((cause: unknown) =>
        console.warn("board: could not release the verified reply", cause),
      );
    if (split.kind === "raw") return body.buffer;
    try {
      return JSON.parse(utf8Strict.decode(body));
    } catch (e) {
      throw new RemoteError(
        "protocol",
        `\`${cmd}\`: the answer read in parts is not JSON: ${e instanceof Error ? e.message : String(e)}`,
      );
    }
  };

  const receive = (f: DesktopFrame) => {
    switch (f.kind) {
      case "OK_JSON":
        settle(f.id, f.kind)?.resolve(f.value);
        return;
      case "OK_SPLIT": {
        const expired = pending.get(f.id)?.abandoned;
        const p = settle(f.id, f.kind);
        if (expired) {
          void boardPage(
            invoke("rpc_parts_cancel", { token: f.split.token }, p?.send),
          ).catch((e: unknown) => console.warn("board: cancel failed", e));
          return;
        }
        if (p) {
          const progress =
            p.cmd === BOARD_CMD
              ? beginBoardTransfer(f.split.total_bytes)
              : undefined;
          readSplit(p, f.split, progress)
            .finally(() => progress?.(null))
            .then(p.resolve, p.reject);
        }
        return;
      }
      case "OK_RAW":
        settle(f.id, f.kind)?.resolve(f.bytes.slice().buffer);
        return;
      case "ERR": {
        const call = settle(f.id, f.kind);
        if (!call) return;
        call.reject(
          call.cmd === BOARD_CMD && f.message === "The board is busy."
            ? new BoardRequestPending()
            : f.message,
        );
        return;
      }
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
      frame = decodeDesktopFrame(new Uint8Array(ev.data), maxFrame);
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
          ? "the computer paused the link"
          : `link to the computer closed (${ev.code}${ev.reason ? ` ${ev.reason}` : ""})`,
        decodeClose(ev.code, ev.reason),
      ),
    );
  });

  socket.addEventListener("error", (ev) => {
    // The native link reports why it failed; a browser WebSocket error carries nothing.
    const why = ev instanceof Error ? `: ${ev.message}` : "";
    end(new RemoteError("disconnected", `link to the computer failed${why}`));
  });

  const frameFor = (
    id: number,
    cmd: string,
    args: InvokeArgs | undefined,
    invokeOptions: RpcInvokeOptions | undefined,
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

  function invoke<T>(
    cmd: string,
    args?: InvokeArgs,
    invokeOptions?: RpcInvokeOptions,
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
        maxFrame,
      );
    } catch (e) {
      return Promise.reject(e);
    }
    const send: SendOptions | undefined =
      invokeOptions?.pace === "quiet" ? { pace: "quiet" } : undefined;
    return new Promise<T>((resolve, reject) => {
      if (cmd === BOARD_CMD) {
        if (boardStart !== null) {
          reject(new BoardRequestPending());
          return;
        }
        boardStart = {
          id,
          timer: setTimeout(() => {
            if (boardStart?.id !== id) return;
            const call = pending.get(id);
            if (call) call.abandoned = true;
            boardStart = null;
            reject(
              new BoardTransferError("The board took too long to answer."),
            );
          }, boardStartWaitMs),
        };
      }
      pending.set(id, {
        resolve: resolve as (value: unknown) => void,
        reject,
        cmd,
        send,
      });
      // Registered before sending: a stream's first message may overtake the reply.
      for (const c of carried) channels.set(c, 0);
      try {
        socket.send(bytes, send);
      } catch (e) {
        pending.delete(id);
        if (boardStart?.id === id) {
          clearTimeout(boardStart.timer);
          boardStart = null;
        }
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
  }

  if (options.acceptSplits === true) {
    // First on the link, so the desktop takes it before any later call: an
    // answer to a call sent right after may already come split. A desktop
    // built before splits refuses it by name and answers whole, as before.
    invoke<{ explicit_release?: boolean; board_start_wait_ms?: number }>(
      SPLIT_ACCEPT_CMD,
      {},
    )
      .then((reply) => {
        explicitRelease = reply?.explicit_release === true;
        const wait = reply?.board_start_wait_ms;
        if (typeof wait === "number" && Number.isSafeInteger(wait) && wait > 0)
          boardStartWaitMs = Math.min(wait, 2_147_483_647);
      })
      .catch((e: unknown) => {
        if (e instanceof RemoteError && e.kind === "disconnected") return;
        console.warn(
          `link: the desktop does not read split answers, so an answer larger than one frame is refused: ${e instanceof Error ? e.message : String(e)}`,
        );
      });
  }

  return {
    invoke,
    close() {
      if (ended) return;
      end(
        new RemoteError(
          "disconnected",
          "link to the computer was closed by this device",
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
