/**
 * A seeded flow graph for the bench page and the surface's tests: boxes spread
 * over levels, level edges mostly to the next level and some skipping one, and
 * a few wait edges. The same size and seed give the same graph every time.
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

export function benchGraph(
  count: number,
  levels: number,
  seed = 1,
): BenchGraph {
  const n = Math.max(1, Math.floor(count));
  const l = Math.max(1, Math.min(n, Math.floor(levels)));
  const next = random(seed * 7919 + n * 31 + l);
  const levelOf = (i: number) => Math.floor((i * l) / n);
  const firstOf = (level: number) => Math.ceil((level * n) / l);
  const width = new Float64Array(n).fill(BENCH_BOX_WIDTH);
  const height = new Float64Array(n).fill(BENCH_BOX_HEIGHT);
  const upper: number[] = [];
  const lower: number[] = [];
  const kind: number[] = [];
  const pick = (level: number) => {
    const from = firstOf(level);
    const to = level + 1 >= l ? n : firstOf(level + 1);
    return to > from ? from + Math.floor(next() * (to - from)) : -1;
  };
  for (let i = 0; i < n; i += 1) {
    const out = next() < 0.4 ? 2 : 1;
    for (let k = 0; k < out; k += 1) {
      const target = levelOf(i) + (next() < 0.1 ? 2 : 1);
      if (target >= l) continue;
      const j = pick(target);
      if (j < 0) continue;
      upper.push(i);
      lower.push(j);
      kind.push(EdgeKind.level);
    }
    if (i % 97 === 5) {
      const j = pick(Math.min(l - 1, levelOf(i) + 1));
      if (j >= 0 && j !== i) {
        upper.push(i);
        lower.push(j);
        kind.push(EdgeKind.wait);
      }
    }
  }
  const nodes: FlowNodeContent[] = [];
  for (let i = 0; i < n; i += 1) {
    nodes.push({
      id: `n${i}`,
      title: WORDS[i % WORDS.length],
      mark: `${String.fromCharCode(65 + (i % 26))}${i % 100}`,
      tone: TONES[Math.floor(i / 7) % TONES.length],
      ...(i % 3 === 0 ? { detail: `Level ${levelOf(i)} · box ${i}` } : {}),
    });
  }
  const edges: FlowEdgeContent[] = kind.map((k, e) => ({
    id: `e${e}`,
    kind: k === EdgeKind.wait ? "wait" : "level",
  }));
  const graph: PackedLevelGraph = {
    width: width.slice(),
    height: height.slice(),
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
