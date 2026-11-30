import { describe, it } from "vitest";
import { type LevelEdge, type LevelNode, levelLayout } from "./levelLayout";

const RUNS = 3;
const SIZES = [1_000, 5_000, 20_000, 50_000];
const DENSITIES = [1.5, 3];
const HUB_CHILDREN = 20_000;

/** A small seeded generator, so every run lays out the same graph. */
function random(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296;
    return state / 4294967296;
  };
}

/** Nodes spread over the levels, edges mostly to the next level, some skipping one. */
function layeredGraph(count: number, edgesPerNode: number, levels: number) {
  const next = random(count * 31 + levels);
  const levelOf = (i: number) => Math.floor((i * levels) / count);
  const byLevel: number[][] = Array.from({ length: levels }, () => []);
  for (let i = 0; i < count; i += 1) byLevel[levelOf(i)].push(i);
  const nodes: LevelNode[] = [];
  for (let i = 0; i < count; i += 1) {
    nodes.push({ id: `n${i}`, width: 120 + (i % 5) * 20, height: 40 });
  }
  const edges: LevelEdge[] = [];
  const whole = Math.floor(edgesPerNode);
  const part = edgesPerNode - whole;
  for (let i = 0; i < count; i += 1) {
    const out = whole + (next() < part ? 1 : 0);
    for (let k = 0; k < out; k += 1) {
      const skip = next() < 0.15 ? 2 : 1;
      const target = byLevel[levelOf(i) + skip];
      if (!target || target.length === 0) continue;
      const j = target[Math.floor(next() * target.length)];
      edges.push({
        id: `e${edges.length}`,
        upper: `n${i}`,
        lower: `n${j}`,
        kind: "level",
      });
    }
  }
  return { nodes, edges, levelOf };
}

/**
 * One hub with many children, its edges in shuffled order, and one grandchild
 * per child at random, so the crossing count sorts a wide fan-out every time.
 */
function hubGraph(children: number) {
  const next = random(children);
  const nodes: LevelNode[] = [{ id: "hub", width: 160, height: 40 }];
  const edges: LevelEdge[] = [];
  const order = Array.from({ length: children }, (_, i) => i);
  for (let i = children - 1; i > 0; i -= 1) {
    const j = Math.floor(next() * (i + 1));
    [order[i], order[j]] = [order[j], order[i]];
  }
  for (let i = 0; i < children; i += 1) {
    nodes.push({ id: `c${i}`, width: 120, height: 40 });
    nodes.push({ id: `g${i}`, width: 120, height: 40 });
  }
  for (const i of order) {
    edges.push({ id: `h${i}`, upper: "hub", lower: `c${i}`, kind: "level" });
  }
  for (let i = 0; i < children; i += 1) {
    const g = Math.floor(next() * children);
    edges.push({ id: `x${i}`, upper: `c${i}`, lower: `g${g}`, kind: "level" });
  }
  return { nodes, edges };
}

/** The layered graph with every tenth node at a given level: its own, or one off. */
function givenGraph(count: number, edgesPerNode: number, levels: number) {
  const { nodes, edges, levelOf } = layeredGraph(count, edgesPerNode, levels);
  const given = nodes.map((node, i) =>
    i % 10 === 0
      ? { ...node, level: Math.max(0, levelOf(i) + ((i / 10) % 3) - 1) }
      : node,
  );
  return { nodes: given, edges };
}

const median = (values: number[]) =>
  [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];

function measure(
  name: string,
  nodes: readonly LevelNode[],
  edges: readonly LevelEdge[],
  options: Parameters<typeof levelLayout>[2],
) {
  const times: number[] = [];
  const cpu: number[] = [];
  const clone: number[] = [];
  let last = levelLayout(nodes, edges, options);
  for (let run = 0; run < RUNS; run += 1) {
    const start = performance.now();
    const startCpu = process.cpuUsage();
    last = levelLayout(nodes, edges, options);
    const used = process.cpuUsage(startCpu);
    times.push(performance.now() - start);
    cpu.push((used.user + used.system) / 1000);
    const cloneStart = performance.now();
    structuredClone({ nodes, edges, options });
    clone.push(performance.now() - cloneStart);
  }
  let atStart = 0;
  for (const l of last.level) if (l === 0) atStart += 1;
  // CPU time is the whole process's, garbage collection threads included; the
  // clone is the copy the page makes of the input when it posts it to the worker.
  console.log(
    `level layout ${name} ${nodes.length} nodes ${edges.length} edges ${last.waypoints} waypoints ${last.trunkSource.length} trunks ${last.levels} levels ${last.sweeps} sweeps ${atStart} at level 0, ${Math.round(last.width)} x ${Math.round(last.height)}: median ${median(times).toFixed(1)} ms wall, ${median(cpu).toFixed(1)} ms process cpu, ${median(clone).toFixed(1)} ms input clone, of ${RUNS}; crossings ${last.crossingsBefore} before, ${last.crossingsAfter} after`,
  );
}

// Measurement only, no assertion on time: run with FLOW_BENCH=1 and read the
// lines with --reporter=verbose. FLOW_BENCH_ROWS="200x50000,12x50000x1.5,hub"
// runs the rows it names: "levels x nodes", optionally "x density", "hub" for
// one node with ${HUB_CHILDREN} children, "given" for given levels.
describe.skipIf(process.env.FLOW_BENCH !== "1")("level layout bench", () => {
  it("prints the median layout time and crossings per size", () => {
    const rows = process.env.FLOW_BENCH_ROWS?.split(",");
    const wanted = (...names: string[]) =>
      rows === undefined || names.some((name) => rows.includes(name));
    for (const levels of [12, 200]) {
      for (const roots of ["levelZero", "beforeChild"] as const) {
        for (const density of DENSITIES) {
          for (const size of SIZES) {
            const row = `${levels}x${size}`;
            if (!wanted(row, `${row}x${density}`)) continue;
            const { nodes, edges } = layeredGraph(size, density, levels);
            measure(
              `${levels} levels ${roots} density ${density}`,
              nodes,
              edges,
              {
                roots,
              },
            );
          }
        }
      }
    }
    if (wanted("hub")) {
      const { nodes, edges } = hubGraph(HUB_CHILDREN);
      measure("hub", nodes, edges, {});
    }
    if (wanted("given")) {
      const { nodes, edges } = givenGraph(50_000, 1.5, 12);
      measure("given levels, 12 levels density 1.5", nodes, edges, {});
    }
  }, 900_000);
});
