/**
 * The phone's link to its desktop, as the `WebSocketLike` the terminal
 * connection and the rpc client drive. Socket, Noise handshake and keys live in
 * the phone's native `link_*` commands; this side only ever holds plaintext app
 * frames, so there is no pairing secret here to leak and no plaintext path to
 * fall back to.
 */

import { Channel, invoke } from "@tauri-apps/api/core";
import type { LinkRoute, SocketEventMap, WebSocketLike } from "./connection";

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

/** Also reads the native `{kind, message}` rejection every `link_*` command sends. */
function message(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (
    typeof e === "object" &&
    e !== null &&
    "message" in e &&
    typeof e.message === "string"
  ) {
    return e.message;
  }
  return String(e);
}

/**
 * The desktop's own refusal of the handshake, as `link_open` reports it. It
 * ends the link with the desktop's code rather than {@link LINK_FAILED}, so a
 * refusal reads as the desktop answering no and never as a desktop not reached.
 */
function refusal(e: unknown): { code: number; reason: string } | null {
  if (typeof e !== "object" || e === null) return null;
  const o = e as Record<string, unknown>;
  if (
    o.kind === "refused" &&
    typeof o.code === "number" &&
    typeof o.reason === "string"
  ) {
    return { code: o.code, reason: o.reason };
  }
  return null;
}

/**
 * The phone's own refusal to start the link, carrying the native `kind`
 * (`LinkCommandError::kind`, `mobile/src-tauri/src/link_commands.rs`). A locked
 * phone, a missing pairing or an unreadable pin never reach the network, so the
 * close code can only say the link failed; naming it a lost network would state
 * the one cause that is certainly wrong and would retry what no retry changes.
 */
export class PhoneLinkError extends Error {
  override readonly name = "PhoneLinkError";
  constructor(
    readonly kind: string,
    message: string,
  ) {
    super(message);
  }
}

/**
 * An unreachable desktop whose LAN address got "No route to host": what iOS
 * answers while this app's Local Network permission is off. Still the
 * network, never this phone's fault, so it redials like any unreachable one.
 */
export class LocalNetworkBlocked extends Error {
  override readonly name = "LocalNetworkBlocked";
}

function localNetwork(e: unknown): LocalNetworkBlocked | undefined {
  if (typeof e !== "object" || e === null) return undefined;
  const o = e as Record<string, unknown>;
  return o.kind === "unreachable" && o.hint === "local-network"
    ? new LocalNetworkBlocked(message(e))
    : undefined;
}

/**
 * `unreachable` IS the desktop, and nothing else here is. Every other kind
 * travels with its name for `lastFault` to place — including `unknown`, which
 * the native side could place no better and which stays unplaced there.
 */
function phoneFault(e: unknown): PhoneLinkError | undefined {
  if (typeof e !== "object" || e === null) return undefined;
  const kind = (e as Record<string, unknown>).kind;
  if (typeof kind !== "string" || kind === "unreachable") return undefined;
  return new PhoneLinkError(kind, message(e));
}

/**
 * The native side holds ONE link, so `link_open`, `link_send` and `link_close` are ordered on
 * one queue. A React cleanup cannot await `close()` — `WebSocketLike.close` returns void — so
 * without this a redial reaches the native side before the close of the link it replaces, and
 * that close then ends the session that replaced it. Queueing puts the ordering where the caller
 * cannot forget it. `link_send` rides the same queue because `link_send` is async natively and
 * frames must keep their order. `link_abandon` stays off it: what it frees is the call holding
 * this queue.
 */
let native: Promise<unknown> = Promise.resolve();

function queued<T>(call: () => Promise<T>): Promise<T> {
  const next = native.then(call, call);
  // A failed call must not stall every later one; its own caller still sees the rejection.
  native = next.catch(() => undefined);
  return next;
}

/** `link_send`'s body is the raw frame, so the link it names travels in a header. */
const LINK_ID_HEADER = "x-hylla-link-id";
/** Present only as `quiet`, on a frame of a call marked quiet; the native side refuses any other value. */
const LINK_PACE_HEADER = "x-hylla-link-pace";

/**
 * How long a close may stay unsettled before its link is abandoned. Null while no
 * bound is declared: nothing then tells a slow close from a stuck one, so the
 * close is left to take as long as it takes.
 */
let closeBoundMs: number | null = null;

/** Sets that bound for every close asked for from now on. */
export function setNativeCloseBound(ms: number | null): void {
  closeBoundMs = ms;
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
  let linkId: string | null = null;
  const endOwnLink = () => {
    if (linkId === null) return Promise.resolve();
    const id = linkId;
    return queued(() => invoke("link_close", { linkId: id }));
  };
  let abandoned = false;
  const abandonOwnLink = () => {
    if (linkId === null || abandoned) return;
    abandoned = true;
    void invoke("link_abandon", { linkId }).catch((e: unknown) => {
      console.error("hylla: the native link was not abandoned:", message(e));
    });
  };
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

  // The error carries what the close code cannot: a caller that wants the phone's
  // own reason reads it here, before the close that follows.
  const fail = (why: string, cause?: PhoneLinkError | LocalNetworkBlocked) => {
    if (phase === "closed") return;
    emit("error", cause ?? new Error(why));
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
    void endOwnLink().catch(() => undefined);
  };

  const channel = new Channel<unknown>(receive);

  const closeNative = (code: number, reason: string) => {
    // Started here, not when the close reaches native: a close queued behind a
    // stuck send never gets there, and that is the close this must free.
    const watch =
      closeBoundMs === null ? null : setTimeout(abandonOwnLink, closeBoundMs);
    void endOwnLink()
      // A link the desktop already ended has nothing left to close; the phone's
      // close still completes.
      .catch(() => undefined)
      .then(() => {
        if (watch !== null) clearTimeout(watch);
        finish(code, reason);
      });
  };

  let requested = { code: PHONE_CLOSE, reason: "" };
  let maxFrame: number | null = null;
  let route: LinkRoute | null = null;

  queued(() => invoke<unknown>("link_open", { path, channel })).then(
    (opened) => {
      const identity =
        typeof opened === "object" && opened !== null
          ? (opened as Record<string, unknown>).link_id
          : undefined;
      if (typeof identity !== "string" || identity.length === 0) {
        console.error(
          "hylla: the native link opened without its link identity",
        );
        fail("the native link opened without its link identity");
        return;
      }
      linkId = identity;
      const declared =
        typeof opened === "object" && opened !== null
          ? (opened as Record<string, unknown>).max_frame
          : undefined;
      if (typeof declared !== "number" || !Number.isSafeInteger(declared)) {
        // The native side and this webview ship together; a link that does
        // not say its frame bound cannot be framed to, so it is not used.
        fail(
          `the native link opened without the desktop's frame bound (got ${JSON.stringify(opened)})`,
        );
        void endOwnLink().catch(() => undefined);
        return;
      }
      maxFrame = declared;
      const via = (opened as Record<string, unknown>).route;
      route =
        via === "lan" || via === "tailscale" || via === "other" ? via : null;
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
    (e: unknown) => {
      const no = refusal(e);
      if (no === null) {
        fail(message(e), phoneFault(e) ?? localNetwork(e));
        return;
      }
      if (phase === "closed") return;
      emit("error", new Error(message(e)));
      finish(no.code, no.reason);
    },
  );

  return {
    url: path,
    get maxFrame() {
      return maxFrame;
    },
    get route() {
      return route;
    },
    // Frames always arrive as ArrayBuffer; kept for the WebSocket shape.
    binaryType: "arraybuffer",
    addEventListener(type, fn) {
      listeners[type].push(fn);
    },
    send(data, options) {
      const named = linkId;
      if (phase !== "open" || named === null) {
        throw new Error(`the link to the computer is not open (${phase})`);
      }
      // Copied now: the caller may reuse its buffer before the send runs.
      const frame = data.slice();
      // Named because this socket's frames carry its session's protocol state,
      // which the link that replaced it must never act on.
      const headers: Record<string, string> = { [LINK_ID_HEADER]: named };
      if (options?.pace === "quiet") headers[LINK_PACE_HEADER] = "quiet";
      void queued(() => invoke("link_send", frame, { headers })).catch(
        (e: unknown) => fail(`send failed: ${message(e)}`),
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
    abandon: abandonOwnLink,
  };
}
