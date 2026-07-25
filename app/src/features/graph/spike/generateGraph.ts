import Graph from "graphology";

/**
 * Synthetic KG generator for the GraphView de-risk spike.
 *
 * WHY: real corpus ingest is not wired in this lane yet; we need deterministic,
 * scale-tunable fixtures (N=10k/25k/50k) to measure sigma/FA2 render budgets
 * without a backend. Seeded PRNG => byte-identical graph across chromium/webkit
 * runs so FPS numbers compare apples-to-apples.
 *
 * Shape approximates a code KG: ~20 communities (modules), ~2N edges,
 * power-law-ish degree via preferential attachment, homophilous edges
 * (intra-community bias) so FA2 produces visible clusters.
 */

/** 20 perceptually-distinct hues (dark-theme safe) keyed by community index. */
export const COMMUNITY_COLORS: readonly string[] = [
  "#e6194b",
  "#3cb44b",
  "#ffe119",
  "#4363d8",
  "#f58231",
  "#911eb4",
  "#42d4f4",
  "#f032e6",
  "#bfef45",
  "#fabed4",
  "#469990",
  "#dcbeff",
  "#9a6324",
  "#fffac8",
  "#800000",
  "#aaffc3",
  "#808000",
  "#ffd8b1",
  "#000075",
  "#a9a9a9",
];

/** mulberry32 — tiny fast seeded PRNG; deterministic uint32 seed -> [0,1). */
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Generator params; `communities`/`edgeFactor` fixed per spike spec. */
export interface SpikeGraphParams {
  /** node count (spike scales: 10000 / 25000 / 50000). */
  n: number;
  /** PRNG seed — fixed default keeps runs reproducible. */
  seed?: number;
  /** community count (module analog). */
  communities?: number;
  /** edges ≈ edgeFactor * n. */
  edgeFactor?: number;
}

/**
 * Build a graphology `Graph` with `n` nodes and ~`edgeFactor*n` edges.
 *
 * Degree follows preferential attachment (rich-get-richer => power-law-ish);
 * ~85% of edges stay intra-community for cluster separation. Initial x/y are
 * random in a unit box — FA2 does the real layout at runtime.
 */
export function generateSpikeGraph({
  n,
  seed = 0x1a2b3c4d,
  communities = 20,
  edgeFactor = 2,
}: SpikeGraphParams): Graph {
  const rng = mulberry32(seed);
  const graph = new Graph({ type: "directed", multi: false });

  const nodeCommunity = new Int32Array(n);
  for (let i = 0; i < n; i++) {
    // Skew community sizes (square bias) so a few modules dominate — power-law
    // at the community level too, matching real repos (a few huge packages).
    const c = Math.floor(rng() * rng() * communities);
    nodeCommunity[i] = c;
    graph.addNode(String(i), {
      x: rng(),
      y: rng(),
      size: 1,
      community: c,
      color: COMMUNITY_COLORS[c % COMMUNITY_COLORS.length],
      label: `n${i}`,
    });
  }

  // Preferential-attachment target pool: node ids repeated by current degree.
  // Seeded with one entry each so every node is reachable.
  const pool: number[] = [];
  for (let i = 0; i < n; i++) pool.push(i);

  const targetEdges = Math.floor(edgeFactor * n);
  let made = 0;
  let guard = 0;
  const guardMax = targetEdges * 8;
  while (made < targetEdges && guard < guardMax) {
    guard++;
    const src = (rng() * n) | 0;
    let dst: number;
    if (rng() < 0.85) {
      // Homophily: pick a same-community node (rejection-sample a few tries).
      dst = (rng() * n) | 0;
      for (let t = 0; t < 4 && nodeCommunity[dst] !== nodeCommunity[src]; t++) {
        dst = (rng() * n) | 0;
      }
    } else {
      // Preferential attachment across communities: high-degree nodes win.
      dst = pool[(rng() * pool.length) | 0];
    }
    if (src === dst) continue;
    const s = String(src);
    const d = String(dst);
    if (graph.hasEdge(s, d)) continue;
    graph.addEdge(s, d);
    pool.push(dst); // reinforce degree distribution
    made++;
  }

  return graph;
}
