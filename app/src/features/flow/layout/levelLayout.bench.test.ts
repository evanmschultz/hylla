import { describe, it } from "vitest";
import { benchGraph } from "../benchGraph";
import { benchAdjacency, chainOf } from "../FlowBench";
import {
  drawOverview,
  type OverviewContext,
  selfLoops,
  straightEnds,
} from "../flowDraw";
import {
  buildFlowIndex,
  edgeRun,
  type FlowLayout,
  flowIndexParts,
  queryVisible,
} from "../flowIndex";
import { fitCamera } from "../flowView";
import {
  type LevelEdge,
  type LevelLayoutOptions,
  type LevelNode,
  levelLayout,
  packLevelGraph,
} from "./levelLayout";
import { graphBuffers } from "./levelLayoutClient";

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

/** A bench graph as the objects levelLayout takes, its given levels kept. */
function benchObjects(bench: ReturnType<typeof benchGraph>): {
  nodes: LevelNode[];
  edges: LevelEdge[];
} {
  const { graph } = bench;
  const nodes: LevelNode[] = bench.nodes.map((node, i) => ({
    id: node.id,
    width: graph.width[i],
    height: graph.height[i],
    ...(graph.level === undefined ? {} : { level: graph.level[i] }),
  }));
  const edges: LevelEdge[] = bench.edges.map((edge, k) => ({
    id: edge.id,
    upper: nodes[graph.upper[k]].id,
    lower: nodes[graph.lower[k]].id,
    kind: edge.kind,
  }));
  return { nodes, edges };
}

const median = (values: number[]) =>
  [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];

/**
 * The page's cost to send the graph to the worker, in ms: the graph posted as
 * objects (a structured clone of every object), and the packed form (packing
 * plus a post that transfers its arrays). Both through a real
 * MessageChannel, whose postMessage serialises on the sender's thread.
 */
function postCost(
  nodes: readonly LevelNode[],
  edges: readonly LevelEdge[],
  options: LevelLayoutOptions,
) {
  const channel = new MessageChannel();
  try {
    const objectStart = performance.now();
    channel.port1.postMessage({ id: 1, nodes, edges, options });
    const objects = performance.now() - objectStart;
    const packStart = performance.now();
    const graph = packLevelGraph(nodes, edges);
    const pack = performance.now() - packStart;
    const sendStart = performance.now();
    channel.port1.postMessage({ id: 2, graph, options }, graphBuffers(graph));
    const send = performance.now() - sendStart;
    return { objects, pack, send };
  } finally {
    channel.port1.close();
    channel.port2.close();
  }
}

function measure(
  name: string,
  nodes: readonly LevelNode[],
  edges: readonly LevelEdge[],
  options: LevelLayoutOptions,
) {
  const times: number[] = [];
  const cpu: number[] = [];
  const objects: number[] = [];
  const pack: number[] = [];
  const send: number[] = [];
  // The worker's work: the layout of the packed graph.
  const graph = packLevelGraph(nodes, edges);
  let last = levelLayout(graph, options);
  for (let run = 0; run < RUNS; run += 1) {
    const start = performance.now();
    const startCpu = process.cpuUsage();
    last = levelLayout(graph, options);
    const used = process.cpuUsage(startCpu);
    times.push(performance.now() - start);
    cpu.push((used.user + used.system) / 1000);
    const post = postCost(nodes, edges, options);
    objects.push(post.objects);
    pack.push(post.pack);
    send.push(post.send);
  }
  let atStart = 0;
  for (const l of last.level) if (l === 0) atStart += 1;
  // The points held, and what they would be if each edge on a trunk held
  // the trunk's part of its line again.
  let trunkParts = 0;
  for (let k = 0; k < last.shared.length; k += 1) {
    if (last.shared[k] > 1) trunkParts += 2 * (last.shared[k] - 1);
  }
  // CPU time is the whole process's, garbage collection threads included.
  console.log(
    `level layout ${name} ${nodes.length} nodes ${edges.length} edges ${last.waypoints} waypoints ${last.trunkSource.length} trunks ${last.levels} levels ${last.sweepsRun} of ${last.sweeps} sweeps ${atStart} at level 0, ${Math.round(last.width)} x ${Math.round(last.height)}: median ${median(times).toFixed(1)} ms wall, ${median(cpu).toFixed(1)} ms process cpu, of ${RUNS}; page post: objects ${median(objects).toFixed(1)} ms, packed ${median(pack).toFixed(1)} ms pack + ${median(send).toFixed(2)} ms transfer; crossings ${last.crossingsBefore} before, ${last.crossingsAfter} after; points ${last.points.length} values, ${last.points.length + trunkParts} with trunk parts repeated; ${last.unrouted} unrouted, ${last.waitsDirect} waits direct`,
  );
}

/** A canvas context that draws nothing: the page's own cost of a frame. */
const NO_CANVAS: OverviewContext = {
  setTransform() {},
  clearRect() {},
  beginPath() {},
  rect() {},
  stroke() {},
  fill() {},
  setLineDash() {},
  moveTo() {},
  lineTo() {},
  bezierCurveTo() {},
  strokeStyle: "",
  fillStyle: "",
  globalAlpha: 1,
  lineWidth: 1,
};

/** The median of runs of f, in ms. */
function timed(runs: number, f: (run: number) => void): number {
  const times: number[] = [];
  for (let run = 0; run < runs; run += 1) {
    const start = performance.now();
    f(run);
    times.push(performance.now() - start);
  }
  return median(times);
}

/** The bytes of an index's typed arrays. */
function indexBytes(
  layout: FlowLayout,
  width: ArrayLike<number>,
  height: ArrayLike<number>,
) {
  let bytes = 0;
  for (const value of Object.values(
    flowIndexParts(buildFlowIndex(layout, width, height)),
  )) {
    if (ArrayBuffer.isView(value)) bytes += value.byteLength;
  }
  return bytes;
}

/**
 * The surface's costs on the 50,000-box bench: a query at zoom 1, a frame of
 * the far-out canvas, a chain from its index, and the spatial index's memory
 * with runs that stretch the whole drawing along the flow.
 */
function measureSurface(rows: (...names: string[]) => boolean) {
  const bench = benchGraph(50_000, 100, { waitEvery: 20 });
  const layout = levelLayout(bench.graph, { sweeps: 1, straighten: 1 });
  if (rows("surface")) {
    const index = buildFlowIndex(layout, bench.width, bench.height);
    const mx = layout.x[25_000];
    const my = layout.y[25_000];
    const view = { x0: mx - 800, y0: my - 500, x1: mx + 800, y1: my + 500 };
    const query = timed(20, () => queryVisible(index, view));
    const cam = fitCamera(layout.width, layout.height, 1600, 1000, 32);
    const input = {
      index,
      nodes: bench.nodes,
      edges: bench.edges,
      lit: null,
      litEdges: [],
      dimmed: false,
      selected: "n10",
      pinned: "n20",
      loops: selfLoops(index),
      straight: straightEnds(index),
      width: 1600,
      height: 1000,
      dpr: 2,
      remPx: 16,
      colors: {
        line: "",
        lit: "",
        wait: "",
        box: "",
        card: "",
        selected: "",
        pinned: "",
        tone: {},
      },
    };
    const frame = timed(15, (r) =>
      drawOverview(NO_CANVAS, { ...input, cam: { ...cam, x: cam.x + r } }),
    );
    const large = benchGraph(200_000, 100);
    const links = benchAdjacency(large);
    const chain = timed(5, () => chainOf(large, links.down, links.up, 100_000));
    console.log(
      `flow surface 50,000 boxes: query at zoom 1 median ${query.toFixed(2)} ms; far-out frame (page side, no raster) median ${frame.toFixed(1)} ms; chain of a box in 200,000 median ${chain.toFixed(1)} ms`,
    );
  }
  if (rows("index")) {
    const sizes = [0, 100, 5_000].map((long) => {
      const points = layout.points.slice();
      let stretched = 0;
      for (let k = 0; stretched < long && k < bench.edges.length; k += 1) {
        const run = edgeRun(layout, k);
        if (run === null) continue;
        points[2 * run[0]] = 0;
        points[2 * (run[1] - 1)] = layout.width;
        stretched += 1;
      }
      const bytes = indexBytes(
        { ...layout, points },
        bench.width,
        bench.height,
      );
      return `${long} long runs ${(bytes / 2 ** 20).toFixed(1)} MiB`;
    });
    console.log(`flow index 50,000 boxes: ${sizes.join("; ")}`);
  }
}

// Measurement only, no assertion on time: run with FLOW_BENCH=1 and read the
// lines with --reporter=verbose. FLOW_BENCH_ROWS="200x50000,12x50000x1.5,hub"
// runs the rows it names: "levels x nodes", optionally "x density", "hub" for
// one node with ${HUB_CHILDREN} children, "given" for given levels,
// "12x200000" for 200,000 nodes at 12 levels, density 1.5, "headers" for
// 50,000 boxes in 200 chains with block headers, their labels 480 units
// long, and 2,000 wait edges routed round them, "surface" for the
// flow surface's query, frame and chain times, "index" for the spatial
// index's memory with long runs.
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
    if (wanted("12x200000", "12x200000x1.5")) {
      const { nodes, edges } = layeredGraph(200_000, 1.5, 12);
      measure("12 levels levelZero density 1.5", nodes, edges, {});
    }
    if (wanted("headers")) {
      const bench = benchGraph(50_000, 100, { blocks: 200, waitEvery: 25 });
      const waits = bench.edges.filter((e) => e.kind === "wait").length;
      const { nodes, edges } = benchObjects(bench);
      measure(
        `headers, 200 chains, ${waits} wait edges, labels 480`,
        nodes,
        edges,
        { blockHeader: 28, blockLabel: 480 },
      );
    }
    if (wanted("given")) {
      const { nodes, edges } = givenGraph(50_000, 1.5, 12);
      measure("given levels, 12 levels density 1.5", nodes, edges, {});
    }
    if (wanted("surface", "index")) measureSurface(wanted);
  }, 900_000);
});
