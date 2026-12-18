import { invoke } from "@tauri-apps/api/core";
import { HyllaClientError } from "./transport";
import type { EdgeFamily, GraphView, GraphViewQuery } from "./types";

/** One read, never part of the cached columns. Times use the page clock. */
export interface GraphReadTiming {
  asked: number;
  header?: number;
  body?: number;
  cached: boolean;
}

export function graphMark(
  stage:
    | "asked"
    | "header"
    | "body"
    | "projected"
    | "first draw"
    | "layout setup"
    | "layout started"
    | "settled",
): number {
  const name = `graph:${stage}`;
  // Keep the browser timeline bounded even when the head changes often.
  performance.clearMarks?.(name);
  performance.mark?.(name);
  return performance.now();
}

export interface GraphViewEdgeType {
  edgeFamily: EdgeFamily;
  relationKind: string | null;
}

export interface CompactView extends Omit<GraphView, "nodes" | "edges"> {
  readonly compact: true;
  /** Original core build, not time spent waiting on this open. */
  readonly preparationMs: number;
  readonly positions: Float32Array;
  readonly links: Uint32Array;
  readonly pointKinds: Uint32Array;
  readonly kindNames: readonly string[];
  /** Bit 0: enriched. Bit 1: has children. */
  readonly flags: Uint8Array;
  readonly edgeKinds: Uint32Array;
  readonly edgeTypes: readonly GraphViewEdgeType[];
  idAt(i: number): string;
  nameAt(i: number): string;
  indexOf(id: string): number | undefined;
}

export type GraphSource = GraphView | CompactView;

interface Header extends Omit<GraphView, "nodes" | "edges" | "truncated"> {
  version: number;
  token: string;
  snapshot: number;
  preparation_ms: number;
  link_count: number;
  kind_names: string[];
  edge_types: [EdgeFamily, string | null][];
  byte_length: number;
}

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const encoder = new TextEncoder();
const count = (n: number) => Number.isSafeInteger(n) && n >= 0;
const string = (s: unknown) => typeof s === "string";

function headerOf(raw: ArrayBuffer): Header {
  try {
    const h: Header = JSON.parse(utf8.decode(raw));
    const x = h.excluded;
    const textLength =
      h.byte_length - (21 * h.node_total + 12 * h.link_count + 4);
    if (
      h.version === 1 &&
      typeof h.token === "string" &&
      h.token.length &&
      Number.isSafeInteger(h.snapshot) &&
      Number.isFinite(h.preparation_ms) &&
      h.preparation_ms >= 0 &&
      count(h.node_total) &&
      count(h.edge_total) &&
      count(h.link_count) &&
      count(h.byte_length) &&
      count(textLength) &&
      textLength <= 0xffffffff &&
      textLength >= h.node_total &&
      (h.node_total !== 0 || (textLength === 0 && h.link_count === 0)) &&
      count(x.nodes) &&
      count(x.edges_left_out) &&
      count(x.edges_dangling_filtered) &&
      count(x.edges_dangling_unresolved) &&
      h.edge_total ===
        h.link_count +
          x.edges_dangling_filtered +
          x.edges_dangling_unresolved &&
      typeof x.nodes_by_kind === "object" &&
      !Array.isArray(x.nodes_by_kind) &&
      Object.values(x.nodes_by_kind).every(count) &&
      Object.values(x.nodes_by_kind).reduce((sum, n) => sum + n, 0) ===
        x.nodes &&
      Array.isArray(h.kind_names) &&
      h.kind_names.every(string) &&
      new Set(h.kind_names).size === h.kind_names.length &&
      Array.isArray(h.edge_types) &&
      h.edge_types.every(
        (pair) =>
          Array.isArray(pair) &&
          pair.length === 2 &&
          ((pair[0] === "depends_on" && string(pair[1])) ||
            ((pair[0] === "contains" || pair[0] === "defines_value_of") &&
              pair[1] === null)),
      ) &&
      Array.isArray(h.concept_groups) &&
      h.concept_groups.every(
        (g) =>
          string(g.concept_id) &&
          string(g.slug) &&
          string(g.summary) &&
          typeof g.summary_missing === "boolean" &&
          Array.isArray(g.members) &&
          g.members.every(string),
      )
    )
      return h;
  } catch (cause) {
    throw new HyllaClientError("decode", "Malformed graph header", { cause });
  }
  throw new HyllaClientError("decode", "Invalid graph header");
}

function invalid(column: string): never {
  throw new HyllaClientError("decode", `Invalid graph ${column}`);
}

/** Compare byte ranges without allocating a string or array per point. */
function compare(
  a: Uint8Array,
  i: number,
  end: number,
  b: Uint8Array,
  j: number,
  stop: number,
) {
  while (i < end && j < stop) {
    const diff = a[i++] - b[j++];
    if (diff) return diff;
  }
  return end - i - (stop - j);
}

/** Reject split, overlong, surrogate and out-of-range encodings without decoding names. */
function checkText(bytes: Uint8Array, start: number, end: number) {
  if (end < start || end > bytes.length) invalid("text offset");
  for (let i = start; i < end; ) {
    const lead = bytes[i++];
    if (lead < 128) continue;
    const extra = lead < 0xe0 ? 1 : lead < 0xf0 ? 2 : 3;
    if (
      lead < 0xc2 ||
      lead > 0xf4 ||
      i + extra > end ||
      (lead === 0xe0 && bytes[i] < 0xa0) ||
      (lead === 0xed && bytes[i] >= 0xa0) ||
      (lead === 0xf0 && bytes[i] < 0x90) ||
      (lead === 0xf4 && bytes[i] >= 0x90)
    )
      invalid("UTF-8");
    for (let j = 0; j < extra; j++) {
      if ((bytes[i++] & 0xc0) !== 0x80) invalid("UTF-8");
    }
  }
}

function columns(h: Header, buffer: ArrayBuffer): CompactView {
  const { node_total: n, link_count: l } = h;
  const positions = new Float32Array(buffer, 0, 2 * n);
  const links = new Uint32Array(buffer, positions.byteLength, 2 * l);
  const pointKinds = new Uint32Array(
    buffer,
    links.byteOffset + links.byteLength,
    n,
  );
  const edgeKinds = new Uint32Array(
    buffer,
    pointKinds.byteOffset + pointKinds.byteLength,
    l,
  );
  const offsets = new Uint32Array(
    buffer,
    edgeKinds.byteOffset + edgeKinds.byteLength,
    2 * n + 1,
  );
  const flags = new Uint8Array(
    buffer,
    offsets.byteOffset + offsets.byteLength,
    n,
  );
  const text = new Uint8Array(buffer, flags.byteOffset + n);
  if (offsets[0] !== 0 || offsets[2 * n] !== text.length)
    invalid("text length");
  for (let i = 0; i < n; i++) {
    const k = 2 * i;
    if (!Number.isFinite(positions[k]) || !Number.isFinite(positions[k + 1]))
      invalid("position");
    if (pointKinds[i] >= h.kind_names.length || flags[i] > 3) invalid("point");
    checkText(text, offsets[k], offsets[k + 1]);
    checkText(text, offsets[k + 1], offsets[k + 2]);
    if (
      offsets[k] === offsets[k + 1] ||
      (i &&
        compare(
          text,
          offsets[k - 2],
          offsets[k - 1],
          text,
          offsets[k],
          offsets[k + 1],
        ) >= 0)
    )
      invalid("id order");
  }
  for (let i = 0; i < l; i++) {
    if (
      links[2 * i] >= n ||
      links[2 * i + 1] >= n ||
      edgeKinds[i] >= h.edge_types.length
    )
      invalid("link");
  }
  function read(i: number, field: number) {
    if (!count(i) || i >= n) throw new RangeError("Graph point out of range");
    const k = 2 * i + field;
    return utf8.decode(text.subarray(offsets[k], offsets[k + 1]));
  }
  return {
    compact: true,
    preparationMs: h.preparation_ms,
    truncated: false,
    node_total: n,
    edge_total: h.edge_total,
    excluded: h.excluded,
    concept_groups: h.concept_groups,
    positions,
    links,
    pointKinds,
    flags,
    edgeKinds,
    kindNames: h.kind_names,
    edgeTypes: h.edge_types.map(([edgeFamily, relationKind]) => ({
      edgeFamily,
      relationKind,
    })),
    idAt: (i) => read(i, 0),
    nameAt: (i) => read(i, 1),
    indexOf(id) {
      const key = encoder.encode(id);
      let lo = 0;
      let hi = n;
      while (lo < hi) {
        const mid = Math.floor((lo + hi) / 2);
        const diff = compare(
          text,
          offsets[mid * 2],
          offsets[mid * 2 + 1],
          key,
          0,
          key.length,
        );
        if (!diff) return mid;
        if (diff < 0) lo = mid + 1;
        else hi = mid;
      }
      return undefined;
    },
  };
}

function joinParts(parts: ArrayBuffer[], length: number): ArrayBuffer {
  if (parts.length === 1) return parts[0];
  try {
    const bytes = new Uint8Array(length);
    let offset = 0;
    for (const part of parts) {
      bytes.set(new Uint8Array(part), offset);
      offset += part.byteLength;
    }
    return bytes.buffer;
  } catch (cause) {
    throw new HyllaClientError("decode", "Invalid graph byte length", {
      cause,
    });
  }
}

/** Only the most recent token is retained, and only by the client that opened it. */
export class CompactGraphReader {
  private last?: { token: string; header: Uint8Array; view: CompactView };

  async read(
    query: GraphViewQuery,
    signal: AbortSignal,
    timeoutMs: number,
    timing: GraphReadTiming,
  ): Promise<CompactView> {
    // Synchronous decoding can keep the give-up timer from running.
    const deadline = performance.now() + timeoutMs;
    function checkDeadline() {
      signal.throwIfAborted();
      if (performance.now() >= deadline) {
        throw new HyllaClientError(
          "tauri",
          `The graph read exceeded ${timeoutMs / 1000} s`,
          { timeoutMs },
        );
      }
    }
    checkDeadline();
    const raw = await invoke<ArrayBuffer>("hylla_graph_open", { query });
    checkDeadline();
    if (Object.prototype.toString.call(raw) !== "[object ArrayBuffer]")
      invalid("header");
    timing.header = graphMark("header");
    const header = new Uint8Array(raw);
    const previous = this.last;
    if (
      previous &&
      previous.header.length === header.length &&
      compare(previous.header, 0, header.length, header, 0, header.length) === 0
    ) {
      checkDeadline();
      timing.cached = true;
      timing.body = graphMark("body");
      return previous.view;
    }
    const h = headerOf(raw);
    const { token } = h;
    if (this.last?.token === token) invalid("header for cached token");

    // Only received bytes justify storage. A header alone cannot reserve a graph.
    const parts: ArrayBuffer[] = [];
    for (let offset = 0; offset < h.byte_length; ) {
      checkDeadline();
      const part = await invoke<ArrayBuffer>("hylla_graph_part", {
        token,
        offset,
      });
      checkDeadline();
      if (
        Object.prototype.toString.call(part) !== "[object ArrayBuffer]" ||
        !part.byteLength ||
        part.byteLength > 4 * 1024 * 1024 ||
        part.byteLength > h.byte_length - offset
      )
        invalid("part length");
      parts.push(part);
      offset += part.byteLength;
    }
    timing.body = graphMark("body");
    const view = columns(h, joinParts(parts, h.byte_length));
    checkDeadline();
    this.last = { token, header, view };
    return view;
  }
}
