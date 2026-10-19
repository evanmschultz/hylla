/**
 * Terminal frames between the desktop server and a phone viewer, carried
 * inside the sealed link, which is the admission; no frame carries a
 * credential. Tag spaces are per direction: 0x00 is Input client-to-server
 * and Output server-to-client, so a decoder must know which side sent it.
 */

export const CLIENT_TAG = {
  INPUT: 0x00,
  ATTACH: 0x02,
} as const;

export const SERVER_TAG = {
  OUTPUT: 0x00,
  SIZE: 0x01,
  REPLAY: 0x02,
  SESSIONS: 0x03,
} as const;

export const REPLAY_MARKER = {
  BEGIN_COMPLETE: 0x00,
  BEGIN_TRUNCATED: 0x01,
  END: 0x02,
} as const;

export const CLOSE = {
  REJECTED: 4000,
  DEAD_VIEWER: 4001,
  UNKNOWN_SESSION: 4004,
  /** The desktop is holding every phone off. Enrolment stands. */
  PAUSED: 4006,
  /**
   * The desktop's listener is restarting, as saving its phone settings does.
   * Enrolment stands, and the phone dials again by itself.
   */
  RESTARTING: 4010,
  /**
   * The desktop unpaired this phone, told only to a phone that proved its key.
   * Redialling cannot change it: only pairing again does.
   */
  REMOVED: 4011,
  SESSION_ENDED: 1001,
  UNSUPPORTED: 1003,
} as const;

const U16_MAX = 0xffff;
const U32_MAX = 0xffffffff;
// RFC 6455 5.5: control payload <= 125 bytes, two of which are the code.
const CLOSE_REASON_MAX_BYTES = 123;

export class FrameError extends Error {
  override readonly name = "FrameError";
}

export interface SessionInfo {
  id: number;
  cols: number;
  rows: number;
  shellPid: number;
}

export type ClientFrame =
  | { kind: "attach"; sessionId: number }
  | { kind: "input"; data: Uint8Array };

export type ServerFrame =
  | { kind: "sessions"; sessions: SessionInfo[] }
  | { kind: "size"; cols: number; rows: number }
  | { kind: "replay-begin"; truncated: boolean }
  /**
   * The size each part of the replay was drawn at, `at` counted in its bytes;
   * between begin and the replay's first byte, in one or more frames.
   */
  | {
      kind: "replay-sizes";
      sizes: { at: number; cols: number; rows: number }[];
    }
  | { kind: "replay-end" }
  | { kind: "output"; data: Uint8Array };

export type CloseKind =
  | "rejected"
  | "dead-viewer"
  | "unknown-session"
  | "desktop-paused"
  | "desktop-restarting"
  | "device-removed"
  | "session-ended"
  | "unsupported"
  | "normal"
  | "abnormal"
  | "other";

export interface CloseInfo {
  kind: CloseKind;
  code: number;
  reason: string;
}

const utf8 = new TextEncoder();
// fatal: a malformed UTF-8 payload is a protocol violation, never U+FFFD.
const utf8Strict = new TextDecoder("utf-8", { fatal: true });

function frame(tag: number, payload: Uint8Array): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(1 + payload.length);
  out[0] = tag;
  out.set(payload, 1);
  return out;
}

function isUint(n: unknown, max: number): n is number {
  return typeof n === "number" && Number.isInteger(n) && n >= 0 && n <= max;
}

// Canonical decimal only, so decode(encode(x)) and encode(decode(b)) are both identity.
function parseCanonicalU32(text: string, what: string): number {
  if (!/^(0|[1-9][0-9]*)$/.test(text)) {
    throw new FrameError(`${what} is not a canonical decimal`);
  }
  const n = Number(text);
  if (!isUint(n, U32_MAX)) throw new FrameError(`${what} exceeds u32`);
  return n;
}

function parseJson(payload: Uint8Array, what: string): unknown {
  try {
    return JSON.parse(utf8Strict.decode(payload));
  } catch (e) {
    throw new FrameError(`${what} payload is not UTF-8 JSON: ${String(e)}`);
  }
}

function exactKeys(
  v: unknown,
  keys: readonly string[],
  what: string,
): Record<string, unknown> {
  if (typeof v !== "object" || v === null || Array.isArray(v)) {
    throw new FrameError(`${what} is not an object`);
  }
  const got = Object.keys(v).sort();
  const want = [...keys].sort();
  if (got.length !== want.length || got.some((k, i) => k !== want[i])) {
    throw new FrameError(
      `${what} keys ${JSON.stringify(got)} != ${JSON.stringify(want)}`,
    );
  }
  return v as Record<string, unknown>;
}

function uintField(
  obj: Record<string, unknown>,
  key: string,
  max: number,
  what: string,
): number {
  const v = obj[key];
  if (!isUint(v, max)) throw new FrameError(`${what}.${key} out of range`);
  return v;
}

function sizeJson(cols: number, rows: number): string {
  if (!isUint(cols, U16_MAX) || !isUint(rows, U16_MAX)) {
    throw new FrameError("size cols/rows must be u16");
  }
  return `{"cols":${cols},"rows":${rows}}`;
}

export function encodeClientFrame(f: ClientFrame): Uint8Array<ArrayBuffer> {
  switch (f.kind) {
    case "attach":
      if (!isUint(f.sessionId, U32_MAX)) {
        throw new FrameError("attach session id must be u32");
      }
      return frame(CLIENT_TAG.ATTACH, utf8.encode(String(f.sessionId)));
    case "input":
      // The server closes 1003 on an empty frame; never emit one.
      if (f.data.length === 0) throw new FrameError("input payload is empty");
      return frame(CLIENT_TAG.INPUT, f.data);
  }
}

export function decodeClientFrame(b: Uint8Array): ClientFrame {
  if (b.length === 0) throw new FrameError("empty client frame");
  const payload = b.subarray(1);
  switch (b[0]) {
    case CLIENT_TAG.ATTACH: {
      let text: string;
      try {
        text = utf8Strict.decode(payload);
      } catch {
        throw new FrameError("attach id is not ASCII");
      }
      return {
        kind: "attach",
        sessionId: parseCanonicalU32(text, "attach id"),
      };
    }
    case CLIENT_TAG.INPUT:
      if (payload.length === 0) throw new FrameError("input payload is empty");
      return { kind: "input", data: payload.slice() };
    default:
      throw new FrameError(`unknown client tag 0x${b[0].toString(16)}`);
  }
}

export function encodeServerFrame(f: ServerFrame): Uint8Array<ArrayBuffer> {
  switch (f.kind) {
    case "sessions": {
      // Field order mirrors the server's serde struct so the bytes match.
      const parts = f.sessions.map((s) => {
        if (
          !isUint(s.id, U32_MAX) ||
          !isUint(s.cols, U16_MAX) ||
          !isUint(s.rows, U16_MAX) ||
          !isUint(s.shellPid, U32_MAX)
        ) {
          throw new FrameError("session field out of range");
        }
        return `{"id":${s.id},"cols":${s.cols},"rows":${s.rows},"shell_pid":${s.shellPid}}`;
      });
      return frame(SERVER_TAG.SESSIONS, utf8.encode(`[${parts.join(",")}]`));
    }
    case "size":
      return frame(SERVER_TAG.SIZE, utf8.encode(sizeJson(f.cols, f.rows)));
    case "replay-begin":
      return Uint8Array.from([
        SERVER_TAG.REPLAY,
        f.truncated
          ? REPLAY_MARKER.BEGIN_TRUNCATED
          : REPLAY_MARKER.BEGIN_COMPLETE,
      ]);
    case "replay-end":
      return Uint8Array.from([SERVER_TAG.REPLAY, REPLAY_MARKER.END]);
    case "replay-sizes":
      // Only `remote_pty_attach` carries them; this wire has no tag for them.
      throw new FrameError("replay sizes have no frame on this wire");
    case "output":
      return frame(SERVER_TAG.OUTPUT, f.data);
  }
}

export function decodeServerFrame(b: Uint8Array): ServerFrame {
  if (b.length === 0) throw new FrameError("empty server frame");
  const payload = b.subarray(1);
  switch (b[0]) {
    case SERVER_TAG.OUTPUT:
      return { kind: "output", data: payload.slice() };
    case SERVER_TAG.SIZE: {
      const o = exactKeys(parseJson(payload, "size"), ["cols", "rows"], "size");
      return {
        kind: "size",
        cols: uintField(o, "cols", U16_MAX, "size"),
        rows: uintField(o, "rows", U16_MAX, "size"),
      };
    }
    case SERVER_TAG.REPLAY: {
      if (payload.length !== 1) {
        throw new FrameError(`replay marker frame length ${b.length} != 2`);
      }
      switch (payload[0]) {
        case REPLAY_MARKER.BEGIN_COMPLETE:
          return { kind: "replay-begin", truncated: false };
        case REPLAY_MARKER.BEGIN_TRUNCATED:
          return { kind: "replay-begin", truncated: true };
        case REPLAY_MARKER.END:
          return { kind: "replay-end" };
        default:
          throw new FrameError(`unknown replay marker ${payload[0]}`);
      }
    }
    case SERVER_TAG.SESSIONS: {
      const v = parseJson(payload, "sessions");
      if (!Array.isArray(v)) throw new FrameError("sessions is not an array");
      const sessions = v.map((item, i): SessionInfo => {
        const what = `sessions[${i}]`;
        const o = exactKeys(item, ["id", "cols", "rows", "shell_pid"], what);
        return {
          id: uintField(o, "id", U32_MAX, what),
          cols: uintField(o, "cols", U16_MAX, what),
          rows: uintField(o, "rows", U16_MAX, what),
          shellPid: uintField(o, "shell_pid", U32_MAX, what),
        };
      });
      for (let i = 1; i < sessions.length; i++) {
        if (sessions[i].id <= sessions[i - 1].id) {
          throw new FrameError("sessions not strictly sorted by id");
        }
      }
      return { kind: "sessions", sessions };
    }
    default:
      throw new FrameError(`unknown server tag 0x${b[0].toString(16)}`);
  }
}

function checkCloseCode(code: number): void {
  // RFC 6455 7.4.1: 1004 is reserved; 1005/1006/1015 are local-only and never sent.
  const reserved =
    code === 1004 || code === 1005 || code === 1006 || code === 1015;
  if (!Number.isInteger(code) || code < 1000 || code > 4999 || reserved) {
    throw new FrameError(`close code ${code} is not sendable`);
  }
}

export function encodeClosePayload(
  code: number,
  reason: string,
): Uint8Array<ArrayBuffer> {
  checkCloseCode(code);
  const r = utf8.encode(reason);
  if (r.length > CLOSE_REASON_MAX_BYTES) {
    throw new FrameError(`close reason ${r.length} bytes > 123`);
  }
  const out = new Uint8Array(2 + r.length);
  out[0] = code >> 8;
  out[1] = code & 0xff;
  out.set(r, 2);
  return out;
}

export function decodeClosePayload(b: Uint8Array): {
  code: number;
  reason: string;
} {
  if (b.length < 2) throw new FrameError("close payload shorter than a code");
  if (b.length - 2 > CLOSE_REASON_MAX_BYTES) {
    throw new FrameError("close reason too long");
  }
  const code = (b[0] << 8) | b[1];
  checkCloseCode(code);
  let reason: string;
  try {
    reason = utf8Strict.decode(b.subarray(2));
  } catch {
    throw new FrameError("close reason is not UTF-8");
  }
  return { code, reason };
}

export function decodeClose(code: number, reason: string): CloseInfo {
  const kind: CloseKind = (() => {
    switch (code) {
      case CLOSE.REJECTED:
        return "rejected";
      case CLOSE.DEAD_VIEWER:
        return "dead-viewer";
      case CLOSE.UNKNOWN_SESSION:
        return "unknown-session";
      case CLOSE.PAUSED:
        return "desktop-paused";
      case CLOSE.RESTARTING:
        return "desktop-restarting";
      case CLOSE.REMOVED:
        return "device-removed";
      case CLOSE.SESSION_ENDED:
        return "session-ended";
      case CLOSE.UNSUPPORTED:
        return "unsupported";
      case 1000:
        return "normal";
      case 1006:
        return "abnormal";
      default:
        return "other";
    }
  })();
  return { kind, code, reason };
}
