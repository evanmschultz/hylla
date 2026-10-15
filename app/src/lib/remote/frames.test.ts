import {
  CLOSE,
  type ClientFrame,
  decodeClientFrame,
  decodeClose,
  decodeClosePayload,
  decodeServerFrame,
  encodeClientFrame,
  encodeClosePayload,
  encodeServerFrame,
  FrameError,
  type ServerFrame,
} from "@/lib/remote/frames";
import { describe, expect, it } from "vitest";

const ascii = (s: string): number[] => [...s].map((c) => c.charCodeAt(0));
const bytes = (xs: number[]): Uint8Array => Uint8Array.from(xs);

// Fixtures are the literal wire bytes the desktop terminal server speaks.
const TOKEN = "0123456789abcdef".repeat(4);
const SESSIONS_JSON =
  '[{"id":3,"cols":80,"rows":24,"shell_pid":101},{"id":5,"cols":80,"rows":24,"shell_pid":102}]';

const CLIENT_FIXTURES: Array<[string, ClientFrame, number[]]> = [
  ["ATTACH 3", { kind: "attach", sessionId: 3 }, [0x02, 0x33]],
  ["ATTACH 12", { kind: "attach", sessionId: 12 }, [0x02, 0x31, 0x32]],
  [
    "ATTACH u32 max",
    { kind: "attach", sessionId: 4294967295 },
    [0x02, ...ascii("4294967295")],
  ],
  ["Input l", { kind: "input", data: bytes([0x6c]) }, [0x00, 0x6c]],
  [
    "Input e-acute",
    { kind: "input", data: bytes([0xc3, 0xa9]) },
    [0x00, 0xc3, 0xa9],
  ],
  ["Input Enter", { kind: "input", data: bytes([0x0d]) }, [0x00, 0x0d]],
];

const SERVER_FIXTURES: Array<[string, ServerFrame, number[]]> = [
  [
    "SESSIONS",
    {
      kind: "sessions",
      sessions: [
        { id: 3, cols: 80, rows: 24, shellPid: 101 },
        { id: 5, cols: 80, rows: 24, shellPid: 102 },
      ],
    },
    [0x03, ...ascii(SESSIONS_JSON)],
  ],
  [
    "SESSIONS empty",
    { kind: "sessions", sessions: [] },
    [0x03, ...ascii("[]")],
  ],
  [
    "Size",
    { kind: "size", cols: 100, rows: 30 },
    [0x01, ...ascii('{"cols":100,"rows":30}')],
  ],
  [
    "Replay-begin complete",
    { kind: "replay-begin", truncated: false },
    [0x02, 0x00],
  ],
  [
    "Replay-begin truncated",
    { kind: "replay-begin", truncated: true },
    [0x02, 0x01],
  ],
  ["Replay-end", { kind: "replay-end" }, [0x02, 0x02]],
  [
    "Output",
    { kind: "output", data: bytes(ascii("line3000\r\n")) },
    [0x00, ...ascii("line3000\r\n")],
  ],
];

const CLOSE_FIXTURES: Array<[number, string, string]> = [
  [4000, "rejected", "rejected"],
  [4001, "send_timeout", "dead-viewer"],
  [4001, "pong_timeout", "dead-viewer"],
  [4004, "unknown_session", "unknown-session"],
  [1001, "session ended", "session-ended"],
  [1003, "unsupported data", "unsupported"],
];

describe("terminal frame codec", () => {
  it.each(
    CLIENT_FIXTURES,
  )("client %s round-trips byte-exactly", (_name, frame, wire) => {
    expect([...encodeClientFrame(frame)]).toEqual(wire);
    const decoded = decodeClientFrame(bytes(wire));
    expect(decoded).toEqual(frame);
    expect([...encodeClientFrame(decoded)]).toEqual(wire);
  });

  it.each(
    SERVER_FIXTURES,
  )("server %s round-trips byte-exactly", (_name, frame, wire) => {
    expect([...encodeServerFrame(frame)]).toEqual(wire);
    const decoded = decodeServerFrame(bytes(wire));
    expect(decoded).toEqual(frame);
    expect([...encodeServerFrame(decoded)]).toEqual(wire);
  });

  it.each(
    CLOSE_FIXTURES,
  )("close %i %s round-trips byte-exactly and classifies", (code, reason, kind) => {
    const wire = [code >> 8, code & 0xff, ...ascii(reason)];
    expect([...encodeClosePayload(code, reason)]).toEqual(wire);
    expect(decodeClosePayload(bytes(wire))).toEqual({ code, reason });
    expect(decodeClose(code, reason).kind).toBe(kind);
  });

  it("names each contract close code", () => {
    expect(CLOSE).toEqual({
      REJECTED: 4000,
      DEAD_VIEWER: 4001,
      UNKNOWN_SESSION: 4004,
      // Distinct from REJECTED: a pause leaves the phone enrolled, and
      // `CLOSE_PAUSED` in `src-tauri/src/modules/remote/rpc.rs` is the twin.
      PAUSED: 4006,
      // A restarting listener leaves the phone enrolled; `CLOSE_RESTARTING`
      // in `src-tauri/src/modules/remote/server.rs` is the twin.
      RESTARTING: 4010,
      // An unpaired phone that proved its key; `CLOSE_REMOVED` in
      // `src-tauri/src/modules/remote/server.rs` is the twin.
      REMOVED: 4011,
      SESSION_ENDED: 1001,
      UNSUPPORTED: 1003,
    });
  });

  it("reads an unpairing apart from a rejection, and its close fits the control frame", () => {
    const payload = encodeClosePayload(CLOSE.REMOVED, "device_removed");
    expect([
      decodeClose(CLOSE.REMOVED, "device_removed").kind,
      decodeClosePayload(payload),
      payload.length <= 125,
    ]).toEqual([
      "device-removed",
      { code: 4011, reason: "device_removed" },
      true,
    ]);
  });

  it("reads a restarting desktop apart from a rejection", () => {
    expect(decodeClose(CLOSE.RESTARTING, "desktop_restarting").kind).toBe(
      "desktop-restarting",
    );
  });

  it("reads the desktop's pause apart from a rejection", () => {
    expect([
      decodeClose(CLOSE.PAUSED, "desktop_paused").kind,
      decodeClose(CLOSE.REJECTED, "rejected").kind,
    ]).toEqual(["desktop-paused", "rejected"]);
  });

  const REFUSED_SERVER: Array<[string, number[]]> = [
    ["empty frame", []],
    ["unknown tag", [0x07, 0x41]],
    ["replay without marker", [0x02]],
    ["replay unknown marker", [0x02, 0x03]],
    ["replay trailing byte", [0x02, 0x02, 0x00]],
    ["size missing rows", [0x01, ...ascii('{"cols":80}')]],
    ["size over u16", [0x01, ...ascii('{"cols":65536,"rows":24}')]],
    ["size extra key", [0x01, ...ascii('{"cols":80,"rows":24,"x":1}')]],
    ["sessions not array", [0x03, ...ascii("{}")]],
    [
      "sessions unsorted",
      [
        0x03,
        ...ascii(
          '[{"id":5,"cols":80,"rows":24,"shell_pid":1},{"id":3,"cols":80,"rows":24,"shell_pid":2}]',
        ),
      ],
    ],
    [
      "sessions negative id",
      [0x03, ...ascii('[{"id":-1,"cols":80,"rows":24,"shell_pid":1}]')],
    ],
    ["sessions bad JSON", [0x03, ...ascii("[")]],
  ];
  it.each(REFUSED_SERVER)("server decode refuses %s", (_name, wire) => {
    expect(() => decodeServerFrame(bytes(wire))).toThrow(FrameError);
  });

  const REFUSED_CLIENT: Array<[string, number[]]> = [
    ["empty frame", []],
    ["unknown tag", [0x07, 0x41]],
    ["empty input", [0x00]],
    // The Noise handshake admits the phone; a plaintext AUTH is no frame at all.
    ["a well-formed v1 AUTH", [0x01, 0x01, ...ascii(TOKEN)]],
    ["attach empty id", [0x02]],
    ["attach non-digit", [0x02, ...ascii("3a")]],
    ["attach leading zero", [0x02, ...ascii("03")]],
    ["attach over u32", [0x02, ...ascii("4294967296")]],
  ];
  it.each(REFUSED_CLIENT)("client decode refuses %s", (_name, wire) => {
    expect(() => decodeClientFrame(bytes(wire))).toThrow(FrameError);
  });

  it("refuses to encode frames the server would reject", () => {
    expect(() => encodeClientFrame({ kind: "attach", sessionId: 1.5 })).toThrow(
      FrameError,
    );
    expect(() =>
      encodeClientFrame({ kind: "input", data: new Uint8Array(0) }),
    ).toThrow(FrameError);
    expect(() => encodeClosePayload(999, "")).toThrow(FrameError);
    expect(() => encodeClosePayload(4000, "x".repeat(124))).toThrow(FrameError);
  });
});
