/**
 * Binary frames of the phone↔desktop RPC link; the peer of the desktop's
 * `remote/rpc/frames.rs`, held to the same bytes by `rpc-vectors.json`.
 * Ids, channels and indices are big-endian u32. A JSON or raw body runs to the
 * end of its frame, so one frame carries exactly one message.
 *
 * The two directions reuse tag values, so each direction has its own decoder.
 *
 * JSON bodies go through `JSON.stringify`/`JSON.parse`, so these round-trip by
 * value, not always by byte, against serde_json: non-integral floats may print
 * differently, integer-like object keys are reordered, a duplicated key keeps
 * its last value, and integers past 2^53 lose precision.
 *
 * Every encode and decode takes the frame bound the desktop declared in its
 * sealed ADMIT (`link_open` reports it), so this side holds the same number
 * the link does and no bound of its own.
 */

export type RpcFrameKind =
  | "CALL"
  | "CALL_RAW"
  | "OK_JSON"
  | "OK_RAW"
  | "ERR"
  | "OK_SPLIT"
  | "CH_JSON"
  | "CH_RAW"
  | "CH_END"
  | "EVENT";

/**
 * An answer larger than one part, held on the desktop: the phone reads
 * `total_bytes` from offset 0 with `rpc_part`, each part at most `part_bytes`,
 * and takes it as the answer only once its SHA-256 matches.
 */
export interface RpcSplit {
  token: number;
  kind: "json" | "raw";
  total_bytes: number;
  part_bytes: number;
  /** Lower-case hex. */
  sha256: string;
}

export type RpcDirection = "phone→desktop" | "desktop→phone";

/**
 * `out_of_range` has no Rust twin: there the field types make it
 * unrepresentable, here a `number` can hold anything.
 */
export type RpcFrameErrorReason =
  | "empty"
  | "unknown_kind"
  | "truncated"
  | "trailing"
  | "json"
  | "header_too_long"
  | "oversized"
  | "out_of_range";

export class RpcFrameError extends Error {
  override readonly name = "RpcFrameError";

  /** `null` when the frame never got as far as naming a kind. */
  constructor(
    readonly reason: RpcFrameErrorReason,
    readonly kind: RpcFrameKind | null,
    message: string,
  ) {
    super(message);
  }
}

export type PhoneFrame =
  | { kind: "CALL"; id: number; cmd: string; args: Record<string, unknown> }
  | {
      kind: "CALL_RAW";
      id: number;
      cmd: string;
      /** Pairs, not a record: the desktop keeps the order the phone sent. */
      headers: [string, string][];
      body: Uint8Array;
    };

export type DesktopFrame =
  | { kind: "OK_JSON"; id: number; value: unknown }
  | { kind: "OK_RAW"; id: number; bytes: Uint8Array }
  | { kind: "ERR"; id: number; message: string }
  | { kind: "OK_SPLIT"; id: number; split: RpcSplit }
  | { kind: "CH_JSON"; channel: number; index: number; payload: unknown }
  | { kind: "CH_RAW"; channel: number; index: number; bytes: Uint8Array }
  | { kind: "CH_END"; channel: number; index: number }
  | {
      kind: "EVENT";
      handler: number;
      event: string;
      id: number;
      payload: unknown;
    };

const TAG: Record<RpcFrameKind, number> = {
  CALL: 0x10,
  CALL_RAW: 0x11,
  OK_JSON: 0x10,
  OK_RAW: 0x11,
  ERR: 0x12,
  OK_SPLIT: 0x13,
  CH_JSON: 0x20,
  CH_RAW: 0x21,
  CH_END: 0x22,
  EVENT: 0x30,
};

const PHONE_KINDS: readonly RpcFrameKind[] = ["CALL", "CALL_RAW"];
const DESKTOP_KINDS: readonly RpcFrameKind[] = [
  "OK_JSON",
  "OK_RAW",
  "ERR",
  "OK_SPLIT",
  "CH_JSON",
  "CH_RAW",
  "CH_END",
  "EVENT",
];

const SPLIT_FIELDS = [
  "token",
  "kind",
  "total_bytes",
  "part_bytes",
  "sha256",
] as const;

/** Serde's `Split`: every field, nothing else, each its declared type. */
function splitOf(kind: RpcFrameKind, v: unknown): RpcSplit {
  const [token, splitKind, total, part, sha] = fields(kind, v, SPLIT_FIELDS);
  const count = (n: unknown, what: string): number => {
    if (typeof n !== "number" || !Number.isSafeInteger(n) || n < 0) {
      throw jsonError(kind, `${what} is not a byte count`);
    }
    return n;
  };
  if (splitKind !== "json" && splitKind !== "raw") {
    throw jsonError(kind, "kind is neither json nor raw");
  }
  return {
    token: u32Field(kind, token, "token"),
    kind: splitKind,
    total_bytes: count(total, "total_bytes"),
    part_bytes: count(part, "part_bytes"),
    sha256: str(kind, sha, "sha256"),
  };
}

const U16_MAX = 0xffff;
const U32_MAX = 0xffffffff;

const utf8 = new TextEncoder();
// fatal: serde_json refuses malformed UTF-8, so U+FFFD would accept what the desktop refuses.
const utf8Strict = new TextDecoder("utf-8", { fatal: true });
// With the u flag a paired surrogate is one code point, so only a lone one matches.
const LONE_SURROGATE = /[\ud800-\udfff]/u;

function jsonError(kind: RpcFrameKind, cause: string): RpcFrameError {
  return new RpcFrameError(
    "json",
    kind,
    `${kind} frame JSON is invalid: ${cause}`,
  );
}

function withinLimit(kind: RpcFrameKind, len: number, maxFrame: number): void {
  if (len > maxFrame) {
    throw new RpcFrameError(
      "oversized",
      kind,
      `${kind} frame is ${len} bytes; the limit is ${maxFrame}`,
    );
  }
}

function checkU32(kind: RpcFrameKind, field: string, n: number): void {
  if (!Number.isInteger(n) || n < 0 || n > U32_MAX) {
    throw new RpcFrameError(
      "out_of_range",
      kind,
      `${kind} frame ${field} ${n} is not a u32`,
    );
  }
}

// serde_json cannot hold a lone surrogate or a non-finite number, and
// JSON.stringify would emit the first and silently null the second.
function toJson(kind: RpcFrameKind, value: unknown): string {
  let text: string | undefined;
  try {
    text = JSON.stringify(value, (key: string, v: unknown) => {
      if (LONE_SURROGATE.test(key)) {
        throw new Error(`key ${JSON.stringify(key)} holds a lone surrogate`);
      }
      if (typeof v === "string" && LONE_SURROGATE.test(v)) {
        throw new Error("a string holds a lone surrogate");
      }
      if (typeof v === "number" && !Number.isFinite(v)) {
        throw new Error(`${v} is not a JSON number`);
      }
      return v;
    });
  } catch (e) {
    throw jsonError(kind, e instanceof Error ? e.message : String(e));
  }
  if (text === undefined) throw jsonError(kind, "value has no JSON form");
  return text;
}

class Writer {
  private readonly parts: Uint8Array[];
  private len = 1;

  constructor(
    private readonly kind: RpcFrameKind,
    private readonly maxFrame: number,
  ) {
    this.parts = [Uint8Array.of(TAG[kind])];
  }

  u32(field: string, n: number): this {
    checkU32(this.kind, field, n);
    const b = new Uint8Array(4);
    new DataView(b.buffer).setUint32(0, n);
    return this.bytes(b);
  }

  json(value: unknown): this {
    return this.bytes(utf8.encode(toJson(this.kind, value)));
  }

  bytes(b: Uint8Array): this {
    this.parts.push(b);
    this.len += b.length;
    return this;
  }

  finish(): Uint8Array<ArrayBuffer> {
    withinLimit(this.kind, this.len, this.maxFrame);
    const out = new Uint8Array(this.len);
    let at = 0;
    for (const p of this.parts) {
      out.set(p, at);
      at += p.length;
    }
    return out;
  }
}

class Reader {
  private pos = 1;

  private constructor(
    readonly kind: RpcFrameKind,
    private readonly frame: Uint8Array,
  ) {}

  static open(
    direction: RpcDirection,
    kinds: readonly RpcFrameKind[],
    frame: Uint8Array,
    maxFrame: number,
  ): Reader {
    if (frame.length === 0) {
      throw new RpcFrameError("empty", null, `empty ${direction} rpc frame`);
    }
    const tag = frame[0];
    const kind = kinds.find((k) => TAG[k] === tag);
    if (kind === undefined) {
      throw new RpcFrameError(
        "unknown_kind",
        null,
        `unknown ${direction} rpc frame kind 0x${tag.toString(16).padStart(2, "0")}`,
      );
    }
    withinLimit(kind, frame.length, maxFrame);
    return new Reader(kind, frame);
  }

  take(n: number): Uint8Array {
    const end = this.pos + n;
    if (end > this.frame.length) {
      throw new RpcFrameError(
        "truncated",
        this.kind,
        `${this.kind} frame truncated: needs ${end} bytes, has ${this.frame.length}`,
      );
    }
    const b = this.frame.subarray(this.pos, end);
    this.pos = end;
    return b;
  }

  u16(): number {
    const b = this.take(2);
    return (b[0] << 8) | b[1];
  }

  u32(): number {
    const b = this.take(4);
    return new DataView(b.buffer, b.byteOffset, 4).getUint32(0);
  }

  rest(): Uint8Array {
    return this.frame.slice(this.pos);
  }

  /** An absent body is a cut frame, not a malformed document. */
  json(): unknown {
    if (this.pos === this.frame.length) {
      throw new RpcFrameError(
        "truncated",
        this.kind,
        `${this.kind} frame truncated: needs ${this.pos + 1} bytes, has ${this.frame.length}`,
      );
    }
    return parse(this.kind, this.frame.subarray(this.pos));
  }

  end(): void {
    const extra = this.frame.length - this.pos;
    if (extra > 0) {
      throw new RpcFrameError(
        "trailing",
        this.kind,
        `${this.kind} frame has ${extra} trailing bytes`,
      );
    }
  }
}

function parse(kind: RpcFrameKind, b: Uint8Array): unknown {
  try {
    return JSON.parse(utf8Strict.decode(b));
  } catch (e) {
    throw jsonError(kind, e instanceof Error ? e.message : String(e));
  }
}

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/**
 * Serde's derived struct shape: an object with exactly these keys, or an
 * array holding them in declaration order.
 */
function fields(
  kind: RpcFrameKind,
  v: unknown,
  names: readonly string[],
): unknown[] {
  if (Array.isArray(v)) {
    if (v.length !== names.length) {
      throw jsonError(kind, `expected ${names.length} fields, got ${v.length}`);
    }
    return v;
  }
  if (!isObject(v)) throw jsonError(kind, "body is not an object");
  for (const k of Object.keys(v)) {
    if (!names.includes(k)) throw jsonError(kind, `unknown field \`${k}\``);
  }
  return names.map((n) => {
    if (!(n in v)) throw jsonError(kind, `missing field \`${n}\``);
    return v[n];
  });
}

function str(kind: RpcFrameKind, v: unknown, what: string): string {
  if (typeof v !== "string") throw jsonError(kind, `${what} is not a string`);
  return v;
}

function u32Field(kind: RpcFrameKind, v: unknown, what: string): number {
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > U32_MAX) {
    throw jsonError(kind, `${what} is not a u32`);
  }
  return v;
}

export function encodePhoneFrame(
  f: PhoneFrame,
  maxFrame: number,
): Uint8Array<ArrayBuffer> {
  const w = new Writer(f.kind, maxFrame);
  switch (f.kind) {
    case "CALL":
      if (!isObject(f.args)) throw jsonError(f.kind, "args is not an object");
      return w.u32("id", f.id).json({ cmd: f.cmd, args: f.args }).finish();
    case "CALL_RAW": {
      // Written by hand so duplicate and integer-like header names keep their
      // place, as serde's ordered map writes them.
      const pairs = f.headers.map(
        ([name, value]) =>
          `${toJson(f.kind, str(f.kind, name, "header name"))}:${toJson(f.kind, str(f.kind, value, "header value"))}`,
      );
      const head = utf8.encode(
        `{"cmd":${toJson(f.kind, f.cmd)},"headers":{${pairs.join(",")}}}`,
      );
      if (head.length > U16_MAX) {
        throw new RpcFrameError(
          "header_too_long",
          f.kind,
          `${f.kind} header JSON is ${head.length} bytes; its length field holds at most ${U16_MAX}`,
        );
      }
      return w
        .u32("id", f.id)
        .bytes(Uint8Array.of(head.length >> 8, head.length & 0xff))
        .bytes(head)
        .bytes(f.body)
        .finish();
    }
  }
}

export function decodePhoneFrame(b: Uint8Array, maxFrame: number): PhoneFrame {
  const r = Reader.open("phone→desktop", PHONE_KINDS, b, maxFrame);
  const kind = r.kind;
  switch (kind) {
    case "CALL": {
      const id = r.u32();
      const [cmd, args] = fields(kind, r.json(), ["cmd", "args"]);
      if (!isObject(args)) throw jsonError(kind, "args is not an object");
      return { kind, id, cmd: str(kind, cmd, "cmd"), args };
    }
    case "CALL_RAW": {
      const id = r.u32();
      const len = r.u16();
      const [cmd, headers] = fields(kind, parse(kind, r.take(len)), [
        "cmd",
        "headers",
      ]);
      if (!isObject(headers)) throw jsonError(kind, "headers is not an object");
      return {
        kind,
        id,
        cmd: str(kind, cmd, "cmd"),
        headers: Object.entries(headers).map(([name, value]) => [
          name,
          str(kind, value, `header ${JSON.stringify(name)}`),
        ]),
        body: r.rest(),
      };
    }
    default:
      throw new Error(`unreachable device frame kind ${kind}`);
  }
}

export function encodeDesktopFrame(
  f: DesktopFrame,
  maxFrame: number,
): Uint8Array<ArrayBuffer> {
  const w = new Writer(f.kind, maxFrame);
  switch (f.kind) {
    case "OK_JSON":
      return w.u32("id", f.id).json(f.value).finish();
    case "OK_RAW":
      return w.u32("id", f.id).bytes(f.bytes).finish();
    case "ERR":
      return w
        .u32("id", f.id)
        .json(str(f.kind, f.message, "message"))
        .finish();
    case "OK_SPLIT": {
      // Field order as serde writes them, so the bytes match the desktop's.
      const s = splitOf(f.kind, f.split);
      return w
        .u32("id", f.id)
        .json({
          token: s.token,
          kind: s.kind,
          total_bytes: s.total_bytes,
          part_bytes: s.part_bytes,
          sha256: s.sha256,
        })
        .finish();
    }
    case "CH_JSON":
      return w
        .u32("channel", f.channel)
        .u32("index", f.index)
        .json(f.payload)
        .finish();
    case "CH_RAW":
      return w
        .u32("channel", f.channel)
        .u32("index", f.index)
        .bytes(f.bytes)
        .finish();
    case "CH_END":
      return w.u32("channel", f.channel).u32("index", f.index).finish();
    case "EVENT":
      checkU32(f.kind, "id", f.id);
      // JSON.stringify would drop the key, which the desktop reads as a missing field.
      if (f.payload === undefined) {
        throw jsonError(f.kind, "payload has no JSON form");
      }
      return w
        .u32("handler", f.handler)
        .json({
          event: str(f.kind, f.event, "event"),
          id: f.id,
          payload: f.payload,
        })
        .finish();
  }
}

export function decodeDesktopFrame(
  b: Uint8Array,
  maxFrame: number,
): DesktopFrame {
  const r = Reader.open("desktop→phone", DESKTOP_KINDS, b, maxFrame);
  const kind = r.kind;
  switch (kind) {
    case "OK_JSON":
      return { kind, id: r.u32(), value: r.json() };
    case "OK_RAW":
      return { kind, id: r.u32(), bytes: r.rest() };
    case "ERR":
      return { kind, id: r.u32(), message: str(kind, r.json(), "message") };
    case "OK_SPLIT":
      return { kind, id: r.u32(), split: splitOf(kind, r.json()) };
    case "CH_JSON":
      return { kind, channel: r.u32(), index: r.u32(), payload: r.json() };
    case "CH_RAW":
      return { kind, channel: r.u32(), index: r.u32(), bytes: r.rest() };
    case "CH_END": {
      const channel = r.u32();
      const index = r.u32();
      r.end();
      return { kind, channel, index };
    }
    case "EVENT": {
      const handler = r.u32();
      const [event, id, payload] = fields(kind, r.json(), [
        "event",
        "id",
        "payload",
      ]);
      return {
        kind,
        handler,
        event: str(kind, event, "event"),
        id: u32Field(kind, id, "id"),
        payload,
      };
    }
    default:
      throw new Error(`unreachable desktop kind ${kind}`);
  }
}
