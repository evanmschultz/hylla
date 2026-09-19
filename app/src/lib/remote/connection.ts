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

/** The subset of the browser WebSocket this module drives, so tests need no socket. */
export interface WebSocketLike {
  readonly url: string;
  binaryType: BinaryType;
  addEventListener<K extends keyof SocketEventMap>(
    type: K,
    fn: (ev: SocketEventMap[K]) => void,
  ): void;
  send(data: Uint8Array<ArrayBuffer>): void;
  close(code?: number, reason?: string): void;
}

export interface PairedEndpoint {
  wsUrl: string;
  token: string;
}

/** The desktop's terminal endpoint; the sealed handshake binds it. */
export const TERMINAL_PATH = "/ws";

export type ConnectionErrorKind =
  | "bad-link"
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

/** `http://host:port/#t=<hex>` -> ws endpoint; the token comes from the fragment and never enters a URL. */
export function parsePairingLink(link: string): PairedEndpoint {
  let url: URL;
  try {
    url = new URL(link);
  } catch {
    throw new ConnectionError("bad-link", "pairing link is not a URL");
  }
  if (url.protocol !== "http:") {
    throw new ConnectionError("bad-link", "pairing link must be http:");
  }
  const token = new URLSearchParams(url.hash.slice(1)).get("t") ?? "";
  if (!/^[0-9a-f]{64}$/.test(token)) {
    throw new ConnectionError(
      "bad-link",
      "pairing link fragment carries no 64-hex token",
    );
  }
  return { wsUrl: `ws://${url.host}/ws`, token };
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
