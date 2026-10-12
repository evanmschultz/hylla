import { describe, expect, it } from "vitest";
import vectors from "./rpc-vectors.json";
import {
  type DesktopFrame,
  decodeDesktopFrame,
  decodePhoneFrame,
  encodeDesktopFrame,
  encodePhoneFrame,
  type PhoneFrame,
  RpcFrameError,
  type RpcFrameKind,
  type RpcSplit,
} from "./rpcFrames";

type Frame = PhoneFrame | DesktopFrame;

/**
 * The shipped bound the vectors carry; the desktop's `frames.rs` holds it to
 * `tuning.max_frame_bytes` in the shipped seed.
 */
const MAX_FRAME_BYTES: number = vectors.max_frame_bytes;

const ALL_KINDS: RpcFrameKind[] = [
  "CALL",
  "CALL_RAW",
  "OK_JSON",
  "OK_RAW",
  "ERR",
  "OK_SPLIT",
  "CH_JSON",
  "CH_RAW",
  "CH_END",
  "EVENT",
];

function unhex(s: string): Uint8Array {
  if (s.length % 2 !== 0) throw new Error(`odd hex length: ${s}`);
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = Number.parseInt(s.slice(2 * i, 2 * i + 2), 16);
  }
  return out;
}

function hex(b: Uint8Array): string {
  return Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
}

function expected(g: Record<string, unknown>): Frame {
  const n = (k: string) => g[k] as number;
  const s = (k: string) => g[k] as string;
  switch (g.kind as RpcFrameKind) {
    case "CALL":
      return {
        kind: "CALL",
        id: n("id"),
        cmd: s("cmd"),
        args: g.args as Record<string, unknown>,
      };
    case "CALL_RAW":
      return {
        kind: "CALL_RAW",
        id: n("id"),
        cmd: s("cmd"),
        headers: Object.entries(g.headers as Record<string, string>),
        body: unhex(s("body_hex")),
      };
    case "OK_JSON":
      return { kind: "OK_JSON", id: n("id"), value: g.value };
    case "OK_RAW":
      return { kind: "OK_RAW", id: n("id"), bytes: unhex(s("bytes_hex")) };
    case "ERR":
      return { kind: "ERR", id: n("id"), message: s("message") };
    case "OK_SPLIT":
      return {
        kind: "OK_SPLIT",
        id: n("id"),
        split: g.split as RpcSplit,
      };
    case "CH_JSON":
      return {
        kind: "CH_JSON",
        channel: n("channel"),
        index: n("index"),
        payload: g.payload,
      };
    case "CH_RAW":
      return {
        kind: "CH_RAW",
        channel: n("channel"),
        index: n("index"),
        bytes: unhex(s("bytes_hex")),
      };
    case "CH_END":
      return { kind: "CH_END", channel: n("channel"), index: n("index") };
    case "EVENT":
      return {
        kind: "EVENT",
        handler: n("handler"),
        event: s("event"),
        id: n("id"),
        payload: g.payload,
      };
  }
}

function decode(direction: string, b: Uint8Array): Frame {
  if (direction === "phone") return decodePhoneFrame(b, MAX_FRAME_BYTES);
  if (direction === "desktop") return decodeDesktopFrame(b, MAX_FRAME_BYTES);
  throw new Error(`unknown direction ${direction}`);
}

function encode(f: Frame): Uint8Array {
  return f.kind === "CALL" || f.kind === "CALL_RAW"
    ? encodePhoneFrame(f, MAX_FRAME_BYTES)
    : encodeDesktopFrame(f, MAX_FRAME_BYTES);
}

function refusal(f: () => unknown): RpcFrameError {
  try {
    f();
  } catch (e) {
    if (e instanceof RpcFrameError) return e;
    throw e;
  }
  throw new Error("not refused");
}

// Mirrors the Rust test: every shorter prefix of the fixed fields is cut.
function bodyStart(kind: RpcFrameKind, b: Uint8Array): number {
  switch (kind) {
    case "CH_JSON":
    case "CH_RAW":
    case "CH_END":
      return 9;
    case "CALL_RAW":
      return 7 + ((b[5] << 8) | b[6]);
    default:
      return 5;
  }
}

// A raw body cut short is still a whole, shorter body.
function everyPrefixIsCut(kind: RpcFrameKind): boolean {
  return kind !== "CALL_RAW" && kind !== "OK_RAW" && kind !== "CH_RAW";
}

describe("rpcFrames", () => {
  it("encodes and decodes every golden vector byte-for-byte", () => {
    const failures: string[] = [];
    const covered = new Set<RpcFrameKind>();
    for (const v of vectors.accepted) {
      const bytes = unhex(v.hex);
      const want = expected(v.frame as Record<string, unknown>);
      covered.add(want.kind);
      try {
        expect(decode(v.direction, bytes)).toStrictEqual(want);
      } catch (e) {
        failures.push(`${v.name}: decode ${String(e)}`);
      }
      try {
        const got = hex(encode(want));
        if (got !== v.hex) failures.push(`${v.name}: encoded ${got}`);
      } catch (e) {
        failures.push(`${v.name}: encode refused ${String(e)}`);
      }
      const start = bodyStart(want.kind, bytes);
      for (let cut = 1; cut < bytes.length; cut++) {
        if (cut >= start && !everyPrefixIsCut(want.kind)) continue;
        try {
          const e = refusal(() => decode(v.direction, bytes.subarray(0, cut)));
          if (e.kind !== want.kind || !e.message.includes(want.kind)) {
            failures.push(`${v.name}[..${cut}]: ${e.kind} ${e.message}`);
          } else if (cut < start && e.reason !== "truncated") {
            failures.push(`${v.name}[..${cut}]: ${e.message}`);
          }
        } catch (e) {
          failures.push(`${v.name}[..${cut}]: ${String(e)}`);
        }
      }
    }
    expect([...covered].sort()).toStrictEqual([...ALL_KINDS].sort());
    expect(failures).toStrictEqual([]);
  });

  it("refuses every refused vector with the same kind and reason as Rust", () => {
    const failures: string[] = [];
    for (const v of vectors.refused) {
      try {
        const e = refusal(() => decode(v.direction, unhex(v.hex)));
        const named = v.kind === null || e.message.includes(v.kind);
        if (e.kind !== v.kind || e.reason !== v.reason || !named) {
          failures.push(
            `${v.name}: want ${v.kind}/${v.reason}, got ${e.kind}/${e.reason} ${e.message}`,
          );
        }
      } catch (e) {
        failures.push(`${v.name}: ${String(e)}`);
      }
    }
    expect(failures).toStrictEqual([]);
  });

  it("bounds frames at the declared limit both ways", () => {
    const fits = encodeDesktopFrame(
      { kind: "OK_RAW", id: 1, bytes: new Uint8Array(MAX_FRAME_BYTES - 5) },
      MAX_FRAME_BYTES,
    );
    expect(fits.length).toBe(MAX_FRAME_BYTES);
    const over = refusal(() =>
      encodeDesktopFrame(
        { kind: "OK_RAW", id: 1, bytes: new Uint8Array(MAX_FRAME_BYTES - 4) },
        MAX_FRAME_BYTES,
      ),
    );
    expect([over.kind, over.reason]).toStrictEqual(["OK_RAW", "oversized"]);
    const wire = new Uint8Array(MAX_FRAME_BYTES + 1);
    wire[0] = 0x11;
    const cut = refusal(() => decodeDesktopFrame(wire, MAX_FRAME_BYTES));
    expect([cut.kind, cut.reason]).toStrictEqual(["OK_RAW", "oversized"]);
    expect(cut.message).toContain("OK_RAW");
    const longHead = refusal(() =>
      encodePhoneFrame(
        {
          kind: "CALL_RAW",
          id: 1,
          cmd: "x".repeat(0xffff),
          headers: [],
          body: new Uint8Array(),
        },
        MAX_FRAME_BYTES,
      ),
    );
    expect([longHead.kind, longHead.reason]).toStrictEqual([
      "CALL_RAW",
      "header_too_long",
    ]);
  });

  it("holds a non-default declared bound, not the shipped one", () => {
    const declared = 4096;
    const frame: DesktopFrame = {
      kind: "OK_RAW",
      id: 1,
      bytes: new Uint8Array(declared - 4),
    };
    const shipped = encodeDesktopFrame(frame, MAX_FRAME_BYTES);
    expect([
      refusal(() => encodeDesktopFrame(frame, declared)).reason,
      refusal(() => decodeDesktopFrame(shipped, declared)).reason,
      decodeDesktopFrame(shipped, declared + 1).kind,
    ]).toStrictEqual(["oversized", "oversized", "OK_RAW"]);
  });

  it("refuses to encode what the desktop could not decode", () => {
    const cases: [string, () => unknown][] = [
      ["id", () => encode({ kind: "CALL", id: -1, cmd: "a", args: {} })],
      ["nan", () => encode({ kind: "OK_JSON", id: 1, value: Number.NaN })],
      ["surrogate", () => encode({ kind: "ERR", id: 1, message: "\ud800" })],
      ["undefined", () => encode({ kind: "OK_JSON", id: 1, value: undefined })],
    ];
    for (const [what, f] of cases) {
      expect(refusal(f).kind, what).not.toBeNull();
    }
  });

  it("keeps CALL_RAW header order as sent", () => {
    const frame: PhoneFrame = {
      kind: "CALL_RAW",
      id: 2,
      cmd: "c",
      headers: [
        ["b", "1"],
        ["a", "2"],
      ],
      body: Uint8Array.of(1),
    };
    expect(decode("phone", encode(frame))).toStrictEqual(frame);
  });
});
