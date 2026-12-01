/**
 * A seeded flow graph for the bench page and the surface's tests: boxes spread
 * over levels, level edges mostly to the next level and some skipping one, and
 * a few wait edges. The same size and options give the same graph every time.
 */

import type { FlowEdgeContent, FlowNodeContent, FlowTone } from "./FlowSurface";
import { EdgeKind, type PackedLevelGraph } from "./layout/levelLayout";

const BENCH_BOX_WIDTH = 220;
const BENCH_BOX_HEIGHT = 56;

const TONES: readonly FlowTone[] = [
  "blue",
  "magenta",
  "yellow",
  "green",
  "cyan",
  "red",
];
const LONG_WORDS = [
  "Where a project lives, and which file on the disk holds its board",
  "Card kinds and fields: what a card must carry before it can be ready",
  "How a link to code crosses from the board file into another store",
  "What a level is, who sets it, and what moves when it changes",
  "Seeing the target before Send, on a device as well as on the desk",
];
const WORDS = [
  "Where a project lives",
  "Card kinds and fields",
  "One board file per project",
  "How a link crosses stores",
  "Names",
  "What a level is and who sets it",
  "Comments on any node",
  "Resources",
  "Applet settings, hosting and sharing",
  "Seeing the target before Send",
];

function random(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296;
    return state / 4294967296;
  };
}

export interface BenchGraph {
  /** The graph to lay out; its arrays move to the worker. */
  readonly graph: PackedLevelGraph;
  /** Copies the page keeps: box sizes and edge ends, by index. */
  readonly width: Float64Array;
  readonly height: Float64Array;
  readonly upper: Int32Array;
  readonly lower: Int32Array;
  readonly nodes: readonly FlowNodeContent[];
  readonly edges: readonly FlowEdgeContent[];
}

export interface BenchOptions {
  readonly seed?: number;
  /** Separate chains, each its own block; 1 by default. */
  readonly blocks?: number;
  /** One box in this many sends a wait edge; 97 by default. */
  readonly waitEvery?: number;
  /** Titles too long for one line. */
  readonly longTitles?: boolean;
}

export function benchGraph(
  count: number,
  levels: number,
  options: BenchOptions = {},
): BenchGraph {
  const { seed = 1, waitEvery = 97, longTitles = false } = options;
  const n = Math.max(1, Math.floor(count));
  const l = Math.max(1, Math.min(n, Math.floor(levels)));
  const blocks = Math.max(1, Math.min(n, Math.floor(options.blocks ?? 1)));
  const next = random(seed * 7919 + n * 31 + l);
  const width = new Float64Array(n).fill(BENCH_BOX_WIDTH);
  const height = new Float64Array(n).fill(BENCH_BOX_HEIGHT);
  const upper: number[] = [];
  const lower: number[] = [];
  const kind: number[] = [];
  const levelOf = new Int32Array(n);
  // Each block is its own run of boxes, spread over the levels.
  for (let b = 0; b < blocks; b += 1) {
    const base = Math.floor((b * n) / blocks);
    const size = Math.floor(((b + 1) * n) / blocks) - base;
    const bl = Math.max(1, Math.min(size, l));
    const levelIn = (i: number) => Math.floor((i * bl) / size);
    const firstOf = (level: number) => Math.ceil((level * size) / bl);
    const pick = (level: number) => {
      const from = firstOf(level);
      const to = level + 1 >= bl ? size : firstOf(level + 1);
      return to > from ? base + from + Math.floor(next() * (to - from)) : -1;
    };
    for (let i = 0; i < size; i += 1) levelOf[base + i] = levelIn(i);
    for (let i = 0; i < size; i += 1) {
      const out = next() < 0.4 ? 2 : 1;
      for (let k = 0; k < out; k += 1) {
        const target = levelIn(i) + (next() < 0.1 ? 2 : 1);
        if (target >= bl) continue;
        const j = pick(target);
        if (j < 0) continue;
        upper.push(base + i);
        lower.push(j);
        kind.push(EdgeKind.level);
      }
      if ((base + i) % waitEvery === 5 % waitEvery) {
        const j = pick(Math.min(bl - 1, levelIn(i) + 1));
        if (j >= 0 && j !== base + i) {
          upper.push(base + i);
          lower.push(j);
          kind.push(EdgeKind.wait);
        }
      }
    }
  }
  const words = longTitles ? LONG_WORDS : WORDS;
  const nodes: FlowNodeContent[] = [];
  for (let i = 0; i < n; i += 1) {
    nodes.push({
      id: `n${i}`,
      title: words[i % words.length],
      mark: `${String.fromCharCode(65 + (i % 26))}${i % 100}`,
      tone: TONES[Math.floor(i / 7) % TONES.length],
      ...(i % 3 === 0 ? { detail: `Level ${levelOf[i]} · box ${i}` } : {}),
    });
  }
  const edges: FlowEdgeContent[] = kind.map((k, e) => ({
    id: `e${e}`,
    kind: k === EdgeKind.wait ? "wait" : "level",
  }));
  // The bench's levels are given, as a board's are, so a box no edge reaches
  // stays at its own level instead of at level 0.
  const graph: PackedLevelGraph = {
    width: width.slice(),
    height: height.slice(),
    level: levelOf.slice(),
    upper: Int32Array.from(upper),
    lower: Int32Array.from(lower),
    kind: Uint8Array.from(kind),
  };
  return {
    graph,
    width,
    height,
    upper: Int32Array.from(upper),
    lower: Int32Array.from(lower),
    nodes,
    edges,
  };
}
