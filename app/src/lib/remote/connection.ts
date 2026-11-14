import {
  type CloseInfo,
  decodeClose,
  decodeServerFrame,
  encodeClientFrame,
  FrameError,
  type ServerFrame,
  type SessionInfo,
} from "@/lib/remote/frames";
import { openNativeLink } from "@/lib/remote/nativeLink";

export interface SocketEventMap {
  open: unknown;
  message: { data: unknown };
  close: { code: number; reason: string };
  error: unknown;
}

export interface SendOptions {
  /**
   * `quiet`: the frame of a call marked quiet, by its name and not by its
   * cause. The native link sends a cover beat after an unmarked small frame
   * to hide typing rhythm; a quiet frame does not start or extend it, though
   * one queued ahead of a typed frame can delay that frame and its tail. A
   * socket that is not the sealed link ignores it.
   */
  pace?: "quiet";
}

/** The subset of the browser WebSocket this module drives, so tests need no socket. */
export interface WebSocketLike {
  readonly url: string;
  binaryType: BinaryType;
  addEventListener<K extends keyof SocketEventMap>(
    type: K,
    fn: (ev: SocketEventMap[K]) => void,
  ): void;
  send(data: Uint8Array<ArrayBuffer>, options?: SendOptions): void;
  close(code?: number, reason?: string): void;
  /**
   * Once open, the largest frame the desktop declared in its sealed ADMIT;
   * null before then. Absent on a socket that is not the sealed link.
   */
  readonly maxFrame?: number | null;
  /**
   * Once open, which of the desktop's networks the link runs over; null
   * before then. Absent on a socket that is not the sealed link.
   */
  readonly route?: LinkRoute | null;
  /**
   * Ends the link at once with no sealed close, for a call stuck on a peer that
   * stopped reading. Absent on a socket that is not the sealed link.
   */
  abandon?(): void;
}

/** `LinkOpened.route` in `mobile/src-tauri/src/link_commands.rs`. */
export type LinkRoute = "lan" | "tailscale" | "other";

/** The desktop's terminal endpoint; the sealed handshake binds it. */
export const TERMINAL_PATH = "/ws";

export type ConnectionErrorKind =
  | "closed-before-auth"
  | "rejected"
  | "protocol"
  | "transport"
  | "state";

export class ConnectionError extends Error {
  override readonly name = "ConnectionError";
  constructor(
    readonly kind: ConnectionErrorKind,
    message: string,
    readonly close?: CloseInfo,
  ) {
    super(message);
  }
}

export type ConnectionState =
  | "connecting"
  | "authenticating"
  | "authenticated"
  | "attached"
  | "closed";

export interface ConnectionEvents {
  sessions: SessionInfo[];
  frame: ServerFrame;
  close: CloseInfo;
  error: ConnectionError;
}

export interface ConnectOptions {
  /** Test seam: opens the link at a desktop endpoint path in place of the native link. */
  openLink?: (path: string) => WebSocketLike;
}

type Listener<K extends keyof ConnectionEvents> = (
  payload: ConnectionEvents[K],
) => void;

export interface RemoteConnection {
  readonly state: ConnectionState;
  readonly transport: { kind: "native-sealed"; insecure: false };
  on<K extends keyof ConnectionEvents>(type: K, fn: Listener<K>): () => void;
  attach(sessionId: number): void;
  sendInput(data: string | Uint8Array): void;
  close(): void;
  /**
   * Whether the attached session's output is reaching this view right now.
   * False while the link is away and until the attach over a new link has
   * answered: the screen is then the last one sent, not the terminal as it is.
   * Absent on a connection that cannot outlive its link.
   */
  readonly streaming?: boolean;
  /** Hears every change of {@link streaming}; returns the unsubscribe. */
  onStreaming?(fn: (streaming: boolean) => void): () => void;
  /**
   * Whether any of the session's output has reached this view. An answered
   * attach is not a screen: a shell just started has drawn nothing yet. Kept
   * here rather than by whoever listens, since a view drawn again later must
   * know a quiet screen from one still on its way.
   */
  readonly drawn?: boolean;
}

/**
 * The terminal surface over the phone's native sealed link. The Noise
 * handshake is the admission, so no AUTH frame exists: once the link is open
 * the desktop speaks first with SESSIONS.
 */
export function connect(options: ConnectOptions = {}): RemoteConnection {
  const openLink = options.openLink ?? openNativeLink;
  const listeners: {
    [K in keyof ConnectionEvents]: Set<Listener<K>>;
  } = {
    sessions: new Set(),
    frame: new Set(),
    close: new Set(),
    error: new Set(),
  };
  let state: ConnectionState = "connecting";
  let opened = false;
  let closeEmitted = false;

  const emit = <K extends keyof ConnectionEvents>(
    type: K,
    payload: ConnectionEvents[K],
  ) => {
    for (const fn of listeners[type]) fn(payload);
  };

  const socket = openLink(TERMINAL_PATH);
  socket.binaryType = "arraybuffer";

  const send = (bytes: Uint8Array<ArrayBuffer>) => socket.send(bytes);

  const fail = (err: ConnectionError) => {
    if (state === "closed") return;
    state = "closed";
    emit("error", err);
    socket.close(1000, err.kind);
  };

  socket.addEventListener("open", () => {
    if (state === "closed") return;
    opened = true;
    state = "authenticating";
  });

  socket.addEventListener("message", (ev) => {
    if (state === "closed") return;
    if (!(ev.data instanceof ArrayBuffer)) {
      fail(new ConnectionError("protocol", "server sent a non-binary frame"));
      return;
    }
    let frame: ServerFrame;
    try {
      frame = decodeServerFrame(new Uint8Array(ev.data));
    } catch (e) {
      const msg = e instanceof FrameError ? e.message : String(e);
      fail(new ConnectionError("protocol", msg));
      return;
    }
    if (state === "authenticating") {
      if (frame.kind !== "sessions") {
        fail(
          new ConnectionError(
            "protocol",
            `expected SESSIONS, got ${frame.kind}`,
          ),
        );
        return;
      }
      state = "authenticated";
      emit("sessions", frame.sessions);
      return;
    }
    if (state === "attached") {
      emit("frame", frame);
      return;
    }
    fail(
      new ConnectionError("protocol", `unexpected ${frame.kind} in ${state}`),
    );
  });

  socket.addEventListener("close", (ev) => {
    const info = decodeClose(ev.code, ev.reason);
    const already = state === "closed";
    state = "closed";
    if (closeEmitted) return;
    closeEmitted = true;
    if (already) {
      emit("close", info);
      return;
    }
    if (!opened) {
      emit(
        "error",
        new ConnectionError(
          "closed-before-auth",
          `the link closed (${ev.code}${ev.reason ? ` ${ev.reason}` : ""}) before it opened`,
          info,
        ),
      );
    } else if (info.kind === "rejected") {
      emit(
        "error",
        new ConnectionError("rejected", "server refused the handshake", info),
      );
    }
    emit("close", info);
  });

  socket.addEventListener("error", () => {
    // The close that follows carries the reason; an open link's failure is still reported.
    if (state === "closed" || !opened) return;
    emit("error", new ConnectionError("transport", "link error"));
  });

  return {
    get state() {
      return state;
    },
    transport: { kind: "native-sealed", insecure: false },
    on(type, fn) {
      listeners[type].add(fn);
      return () => {
        listeners[type].delete(fn);
      };
    },
    attach(sessionId) {
      if (state !== "authenticated") {
        throw new ConnectionError("state", `cannot ATTACH in state ${state}`);
      }
      send(encodeClientFrame({ kind: "attach", sessionId }));
      state = "attached";
    },
    sendInput(data) {
      if (state !== "attached") {
        throw new ConnectionError(
          "state",
          `cannot send input in state ${state}`,
        );
      }
      const bytes =
        typeof data === "string" ? new TextEncoder().encode(data) : data;
      send(encodeClientFrame({ kind: "input", data: bytes }));
    },
    close() {
      if (state === "closed") return;
      state = "closed";
      socket.close(1000);
    },
  };
}
