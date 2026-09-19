import {
  ConnectionError,
  type ConnectionEvents,
  type ConnectionState,
  type RemoteConnection,
} from "@/lib/remote/connection";
import type { CloseInfo, ServerFrame } from "@/lib/remote/frames";
import type {
  TypingLease,
  TypingLeaseState,
} from "@/modules/terminal/lib/remote-bridge";
import { invoke, transformCallback } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** `LEASE_EVENT` in `src-tauri/src/modules/remote/rpc/pty.rs`. */
export const LEASE_EVENT = "remote://pty-lease";

type LeaseHolder = { device: string; connection: number };
type LeaseNotice = {
  id: number;
  holder: LeaseHolder;
  previous: LeaseHolder | null;
};

function isHolder(v: unknown): v is LeaseHolder {
  const h = v as LeaseHolder | null;
  return (
    typeof h === "object" &&
    h !== null &&
    typeof h.device === "string" &&
    typeof h.connection === "number"
  );
}

function isNotice(v: unknown): v is LeaseNotice {
  const n = v as LeaseNotice | null;
  return (
    typeof n === "object" &&
    n !== null &&
    typeof n.id === "number" &&
    isHolder(n.holder) &&
    (n.previous === null || isHolder(n.previous))
  );
}

/**
 * The holder's device named by the desktop's `session_held:` refusal
 * (`Held` in `share.rs`), or null for any other refusal. The name is a Rust
 * `{:?}` string, which JSON reads for every name a device can declare.
 */
export function heldBy(refusal: string): string | null {
  const m =
    /^session_held: pty \d+ is being typed on by ("(?:[^"\\]|\\.)*")/.exec(
      refusal,
    );
  if (!m) return null;
  try {
    return String(JSON.parse(m[1]));
  } catch {
    return m[1].slice(1, -1);
  }
}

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
 * terminal leaf drives, plus the typing lease the desktop keeps per session.
 * The stream arrives on a raw callback rather than a `Channel` because a
 * `Channel` never reports its end, and the end is how the phone learns the
 * desktop session is gone.
 */
export function desktopSession(device: string): {
  connection: RemoteConnection;
  lease: TypingLease;
} {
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

  let lease: TypingLeaseState = { kind: "open" };
  const leaseListeners = new Set<(s: TypingLeaseState) => void>();
  const setLease = (next: TypingLeaseState) => {
    lease = next;
    for (const fn of leaseListeners) fn(next);
  };
  // The desktop numbers this link's connection only in a take-over reply, so
  // until then a notice naming this device mid-take-over is taken as ours.
  let ownConnection: number | null = null;
  let unlisten: Promise<UnlistenFn | null> | null = null;

  const emit = <K extends keyof ConnectionEvents>(
    type: K,
    payload: ConnectionEvents[K],
  ) => {
    for (const fn of listeners[type]) fn(payload);
  };

  const end = (info: CloseInfo) => {
    if (state === "closed") return;
    state = "closed";
    void unlisten?.then((stop) => stop?.());
    unlisten = null;
    emit("close", info);
  };

  const onNotice = (payload: unknown) => {
    if (state !== "attached" || !isNotice(payload) || payload.id !== ptyId) {
      return;
    }
    const { holder } = payload;
    if (ownConnection !== null && holder.connection === ownConnection) return;
    if (
      ownConnection === null &&
      lease.kind === "taking-over" &&
      holder.device === device
    ) {
      return;
    }
    setLease({ kind: "lost", holder: holder.device });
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

  const connection: RemoteConnection = {
    get state() {
      return state;
    },
    // Every desktop command the phone sends rides its native sealed link.
    transport: { kind: "native-sealed", insecure: false },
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
      unlisten = listen(LEASE_EVENT, (event) => onNotice(event.payload)).then(
        (stop) => {
          // The session may have ended while the listener was registering.
          if (state === "closed") {
            stop();
            return null;
          }
          return stop;
        },
        (e: unknown) => {
          notice(`typing-lock notices are unavailable: ${String(e)}`);
          return null;
        },
      );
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
      }).then(
        () => {
          // The holder left. A `lost` view is not cleared here: a write sent
          // before the take-over can answer after its notice.
          if (lease.kind === "held") setLease({ kind: "open" });
        },
        (e: unknown) => {
          const holder = heldBy(String(e));
          if (holder === null) notice(`typing refused: ${String(e)}`);
          else if (lease.kind !== "taking-over") {
            setLease({ kind: "held", holder });
          }
        },
      );
    },
    close() {
      end({ kind: "normal", code: 1000, reason: "" });
    },
  };

  const typingLease: TypingLease = {
    current: () => lease,
    subscribe(fn) {
      leaseListeners.add(fn);
      return () => {
        leaseListeners.delete(fn);
      };
    },
    async takeOver() {
      if (state !== "attached" || ptyId === null) {
        setLease({
          kind: "failed",
          reason: `cannot take over in state ${state}`,
        });
        return;
      }
      setLease({ kind: "taking-over" });
      try {
        const reply = await invoke<{ holder: unknown }>(
          "remote_pty_take_over",
          { id: ptyId },
        );
        if (!isHolder(reply?.holder)) {
          throw new Error(
            `remote_pty_take_over answered without a holder: ${clean(JSON.stringify(reply) ?? String(reply))}`,
          );
        }
        ownConnection = reply.holder.connection;
        setLease({ kind: "open" });
      } catch (e) {
        setLease({
          kind: "failed",
          reason: e instanceof Error ? e.message : String(e),
        });
      }
    },
  };

  return { connection, lease: typingLease };
}
