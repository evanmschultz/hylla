import { describe, it } from "vitest";
import { type LevelEdge, type LevelNode, levelLayout } from "./levelLayout";

const RUNS = 3;
const SIZES = [1_000, 5_000, 20_000, 50_000];
const DENSITIES = [1.5, 3];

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
  return { nodes, edges };
}

const median = (values: number[]) =>
  [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];

// Measurement only, no assertion on time: run with FLOW_BENCH=1 and read the
// lines with --reporter=verbose. FLOW_BENCH_ROWS="200x50000" runs the rows
// whose "levels x nodes" name it holds.
describe.skipIf(process.env.FLOW_BENCH !== "1")("level layout bench", () => {
  it("prints the median layout time and crossings per size", () => {
    for (const levels of [12, 200]) {
      for (const roots of ["levelZero", "beforeChild"] as const) {
        for (const density of DENSITIES) {
          for (const size of SIZES) {
            const rows = process.env.FLOW_BENCH_ROWS;
            if (
              rows !== undefined &&
              !rows.split(",").includes(`${levels}x${size}`)
            )
              continue;
            const { nodes, edges } = layeredGraph(size, density, levels);
            const times: number[] = [];
            const cpu: number[] = [];
            const options = { roots };
            let last = levelLayout(nodes, edges, options);
            for (let run = 0; run < RUNS; run += 1) {
              const start = performance.now();
              const startCpu = process.cpuUsage();
              last = levelLayout(nodes, edges, options);
              const used = process.cpuUsage(startCpu);
              times.push(performance.now() - start);
              cpu.push((used.user + used.system) / 1000);
            }
            let atStart = 0;
            for (const l of last.level) if (l === 0) atStart += 1;
            // Wall time is what a loaded machine gives; CPU time is the layout's own cost.
            console.log(
              `level layout ${levels} levels ${roots} ${size} nodes ${edges.length} edges ${last.waypoints} waypoints ${last.trunkSource.length} trunks ${last.sweeps} sweeps ${atStart} at level 0, ${Math.round(last.width)} x ${Math.round(last.height)}: median ${median(times).toFixed(1)} ms wall, ${median(cpu).toFixed(1)} ms cpu of ${RUNS}; crossings ${last.crossingsBefore} before, ${last.crossingsAfter} after`,
            );
          }
        }
      }
    }
  }, 900_000);
});
