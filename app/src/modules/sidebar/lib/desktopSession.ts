import {
  ConnectionError,
  type ConnectionEvents,
  type ConnectionState,
  type RemoteConnection,
} from "@/lib/remote/connection";
import type { CloseInfo, ServerFrame } from "@/lib/remote/frames";
import { invoke, transformCallback } from "@tauri-apps/api/core";

/** A desktop terminal the phone may attach, as `remote_sessions` answers. */
export type DesktopSessionInfo = {
  id: number;
  cols: number;
  rows: number;
  shell_pid: number;
};

export function listDesktopSessions(): Promise<DesktopSessionInfo[]> {
  return invoke<DesktopSessionInfo[]>("remote_sessions");
}

/** Shown to whoever this device's typing lock refuses, so it must name one. */
export function thisDevice(): string {
  const platform = typeof navigator === "undefined" ? "" : navigator.platform;
  return platform.trim() || "phone";
}

/** Tauri's wire form of a Channel argument (`Channel.toJSON`). */
const CHANNEL_PREFIX = "__CHANNEL__:";

type ChannelMessage = { message: unknown; index: number };
type ChannelEnd = { end: true; index: number };

const ENDED: CloseInfo = {
  kind: "session-ended",
  code: 1000,
  reason: "the desktop session ended",
};

function toFrame(message: unknown): ServerFrame | null {
  // By tag, not `instanceof`: a buffer from another realm is still bytes.
  if (Object.prototype.toString.call(message) === "[object ArrayBuffer]") {
    return { kind: "output", data: new Uint8Array(message as ArrayBuffer) };
  }
  if (typeof message !== "object" || message === null) return null;
  const m = message as {
    size?: { cols?: unknown; rows?: unknown };
    replay?: unknown;
    truncated?: unknown;
  };
  if (typeof m.size?.cols === "number" && typeof m.size.rows === "number") {
    return { kind: "size", cols: m.size.cols, rows: m.size.rows };
  }
  if (m.replay === "begin" && typeof m.truncated === "boolean") {
    return { kind: "replay-begin", truncated: m.truncated };
  }
  if (m.replay === "end") return { kind: "replay-end" };
  return null;
}

function clean(text: string): string {
  return text.replace(/[\x00-\x1f\x7f]/g, " ");
}

/**
 * One desktop PTY over `remote_pty_attach`, shaped as the connection a remote
 * terminal leaf drives. The stream arrives on a raw callback rather than a
 * `Channel` because a `Channel` never reports its end, and the end is how the
 * phone learns the desktop session is gone.
 */
export function desktopSessionConnection(device: string): RemoteConnection {
  const listeners: {
    [K in keyof ConnectionEvents]: Set<(p: ConnectionEvents[K]) => void>;
  } = {
    sessions: new Set(),
    frame: new Set(),
    close: new Set(),
    error: new Set(),
  };
  let state: ConnectionState = "authenticated";
  let ptyId: number | null = null;

  const emit = <K extends keyof ConnectionEvents>(
    type: K,
    payload: ConnectionEvents[K],
  ) => {
    for (const fn of listeners[type]) fn(payload);
  };

  const end = (info: CloseInfo) => {
    if (state === "closed") return;
    state = "closed";
    emit("close", info);
  };

  const fail = (err: ConnectionError) => {
    if (state === "closed") return;
    emit("error", err);
    end({ kind: "other", code: 0, reason: err.message });
  };

  const notice = (text: string) =>
    emit("frame", {
      kind: "output",
      data: new TextEncoder().encode(
        `\r\n\x1b[31m[hylla] ${clean(text)}\x1b[0m\r\n`,
      ),
    });

  let next = 0;
  const held = new Map<number, ChannelMessage | ChannelEnd>();
  const receive = (raw: ChannelMessage | ChannelEnd) => {
    if (state !== "attached") return;
    held.set(raw.index, raw);
    for (let r = held.get(next); r !== undefined; r = held.get(next)) {
      held.delete(next);
      next += 1;
      if ("end" in r) {
        end(ENDED);
        return;
      }
      const frame = toFrame(r.message);
      if (frame === null) {
        fail(
          new ConnectionError(
            "protocol",
            `remote_pty_attach sent an unknown message: ${clean(JSON.stringify(r.message) ?? String(r.message))}`,
          ),
        );
        return;
      }
      emit("frame", frame);
    }
  };

  return {
    get state() {
      return state;
    },
    // The attach rides the app's paired link, whose banner owns its security notice.
    transport: { kind: "ws-plaintext", insecure: true },
    on(type, fn) {
      listeners[type].add(fn);
      return () => {
        listeners[type].delete(fn);
      };
    },
    attach(sessionId) {
      if (state !== "authenticated") {
        throw new ConnectionError("state", `cannot attach in state ${state}`);
      }
      state = "attached";
      ptyId = sessionId;
      const callback = transformCallback<ChannelMessage | ChannelEnd>(receive);
      invoke("remote_pty_attach", {
        id: sessionId,
        device,
        onData: `${CHANNEL_PREFIX}${callback}`,
      }).catch((e: unknown) =>
        fail(
          new ConnectionError(
            "rejected",
            `desktop session ${sessionId} refused the attach: ${String(e)}`,
          ),
        ),
      );
    },
    sendInput(data) {
      if (state !== "attached" || ptyId === null) {
        throw new ConnectionError(
          "state",
          `cannot send input in state ${state}`,
        );
      }
      const bytes =
        typeof data === "string" ? new TextEncoder().encode(data) : data;
      invoke("pty_write", bytes, {
        headers: { "x-pty-id": String(ptyId) },
      }).catch((e: unknown) => notice(`typing refused: ${String(e)}`));
    },
    close() {
      end({ kind: "normal", code: 1000, reason: "" });
    },
  };
}
