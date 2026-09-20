/**
 * The phone's link to its desktop, as the `WebSocketLike` the terminal
 * connection and the rpc client drive. Socket, Noise handshake and keys live in
 * the phone's native `link_*` commands; this side only ever holds plaintext app
 * frames, so there is no pairing secret here to leak and no plaintext path to
 * fall back to.
 */

import { Channel, invoke } from "@tauri-apps/api/core";
import type { SocketEventMap, WebSocketLike } from "./connection";

/** WebSocket's "closed without a close frame": the link failed rather than ended. */
export const LINK_FAILED = 1006;
const PHONE_CLOSE = 1000;

/** The final message `link_open`'s channel carries; every earlier one is a raw frame. */
export type LinkEnd =
  | { kind: "close"; code: number; reason: string }
  | { kind: "error"; message: string };

function linkEnd(m: unknown): LinkEnd | null {
  if (typeof m !== "object" || m === null) return null;
  const o = m as Record<string, unknown>;
  if (
    o.kind === "close" &&
    typeof o.code === "number" &&
    typeof o.reason === "string"
  ) {
    return { kind: "close", code: o.code, reason: o.reason };
  }
  if (o.kind === "error" && typeof o.message === "string") {
    return { kind: "error", message: o.message };
  }
  return null;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The native side holds ONE link, so every `link_*` call is ordered on one queue. A React
 * cleanup cannot await `close()` — `WebSocketLike.close` returns void — so without this a
 * redial reaches the native side before the close of the link it replaces, and that close then
 * ends the session that replaced it. Queueing puts the ordering where the caller cannot forget
 * it. `link_send` rides the same queue because `link_send` is async natively and frames must
 * keep their order.
 */
let native: Promise<unknown> = Promise.resolve();

function queued<T>(call: () => Promise<T>): Promise<T> {
  const next = native.then(call, call);
  // A failed call must not stall every later one; its own caller still sees the rejection.
  native = next.catch(() => undefined);
  return next;
}

type Listeners = {
  [K in keyof SocketEventMap]: Array<(ev: SocketEventMap[K]) => void>;
};

/**
 * Opens the pinned desktop's endpoint at `path` (`/ws`, `/rpc`). `open` fires
 * once the native side has completed the sealed handshake; the desktop's sealed
 * CLOSE arrives as a `close` event with its own code and reason.
 */
export function openNativeLink(path: string): WebSocketLike {
  const listeners: Listeners = { open: [], message: [], close: [], error: [] };
  let phase: "opening" | "open" | "closing" | "closed" = "opening";
  // The native pump starts before `link_open` resolves, so the desktop's first
  // frame can overtake the reply; it waits here until `open` has fired.
  let early: unknown[] = [];

  const emit = <K extends keyof SocketEventMap>(
    type: K,
    ev: SocketEventMap[K],
  ) => {
    for (const fn of listeners[type]) fn(ev);
  };

  const finish = (code: number, reason: string) => {
    if (phase === "closed") return;
    phase = "closed";
    early = [];
    emit("close", { code, reason });
  };

  const fail = (why: string) => {
    if (phase === "closed") return;
    emit("error", new Error(why));
    finish(LINK_FAILED, why);
  };

  const receive = (m: unknown) => {
    if (phase === "closed") return;
    if (phase === "opening") {
      early.push(m);
      return;
    }
    const end = linkEnd(m);
    // The phone has asked to close: only the link's own end still matters.
    if (phase === "closing" && end === null) return;
    if (m instanceof ArrayBuffer) {
      emit("message", { data: m });
      return;
    }
    if (end?.kind === "close") {
      finish(end.code, end.reason);
      return;
    }
    if (end?.kind === "error") {
      fail(end.message);
      return;
    }
    fail(
      "the native link delivered a message that is neither a frame nor its end",
    );
    // The native side still holds a live link this side can no longer read.
    void queued(() => invoke("link_close")).catch(() => undefined);
  };

  const channel = new Channel<unknown>(receive);

  const closeNative = (code: number, reason: string) => {
    void queued(() => invoke("link_close"))
      // A link the desktop already ended has nothing left to close; the phone's
      // close still completes.
      .catch(() => undefined)
      .then(() => finish(code, reason));
  };

  let requested = { code: PHONE_CLOSE, reason: "" };

  queued(() => invoke("link_open", { path, channel })).then(
    () => {
      if (phase === "closing") {
        closeNative(requested.code, requested.reason);
        return;
      }
      if (phase !== "opening") return;
      phase = "open";
      emit("open", {});
      const held = early;
      early = [];
      for (const m of held) receive(m);
    },
    (e: unknown) => fail(message(e)),
  );

  return {
    url: path,
    // Frames always arrive as ArrayBuffer; kept for the WebSocket shape.
    binaryType: "arraybuffer",
    addEventListener(type, fn) {
      listeners[type].push(fn);
    },
    send(data) {
      if (phase !== "open") {
        throw new Error(`the link to the desktop is not open (${phase})`);
      }
      // Copied now: the caller may reuse its buffer before the send runs.
      const frame = data.slice();
      void queued(() => invoke("link_send", frame)).catch((e: unknown) =>
        fail(`send failed: ${message(e)}`),
      );
    },
    close(code = PHONE_CLOSE, reason = "") {
      if (phase === "closed" || phase === "closing") return;
      if (phase === "opening") {
        // `link_open` is in flight; the link is closed once it has opened.
        phase = "closing";
        requested = { code, reason };
        return;
      }
      phase = "closing";
      closeNative(code, reason);
    },
  };
}
