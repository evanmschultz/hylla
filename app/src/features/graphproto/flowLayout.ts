/**
 * Flow layout: foundations on the left, what relies on them to the right.
 * One layout, written here (DL-616 item 2).
 */

export interface FlowNodeIn {
  id: string;
  width: number;
  height: number;
}

/** `from` relies on `to`, so `to` is drawn to the left of `from`. */
export interface FlowEdgeIn {
  from: string;
  to: string;
}

export interface FlowInput {
  nodes: readonly FlowNodeIn[];
  edges: readonly FlowEdgeIn[];
}

/** A labelled block of the picture, such as the nodes no edge reaches. */
export interface FlowBlock {
  label: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface FlowResult {
  /** Node centres, in layout pixels. */
  positions: Map<string, { x: number; y: number }>;
  /** Column per node; 0 is the far left. */
  column: Map<string, number>;
  blocks: FlowBlock[];
}

const GAP_X = 72;
const GAP_Y = 10;
const GRID_GAP = 12;
const BLOCK_GAP = 72;
const SWEEPS = 8;

/** Nodes no edge touches go in a grid of their own below the flow. */
function splitIsolated(input: FlowInput): {
  linked: FlowNodeIn[];
  isolated: FlowNodeIn[];
} {
  const touched = new Set<string>();
  for (const e of input.edges) {
    touched.add(e.from);
    touched.add(e.to);
  }
  return {
    linked: input.nodes.filter((n) => touched.has(n.id)),
    isolated: input.nodes.filter((n) => !touched.has(n.id)),
  };
}

/** The name of the block of decisions no line reaches, in Flow and in Graph. */
export function isolatedLabel(count: number): string {
  return `Linked to no other decision (${count})`;
}

/** Places `isolated` in a grid as wide as the flow above it, and names the block. */
function placeIsolated(
  isolated: readonly FlowNodeIn[],
  result: FlowResult,
  flowWidth: number,
  top: number,
): void {
  if (isolated.length === 0) return;
  const w = Math.max(...isolated.map((n) => n.width));
  const h = Math.max(...isolated.map((n) => n.height));
  const perRow = Math.max(
    1,
    Math.floor((flowWidth + GRID_GAP) / (w + GRID_GAP)),
  );
  isolated.forEach((n, i) => {
    const col = i % perRow;
    const row = Math.floor(i / perRow);
    result.positions.set(n.id, {
      x: col * (w + GRID_GAP) + w / 2,
      y: top + row * (h + GRID_GAP) + h / 2,
    });
    result.column.set(n.id, -1);
  });
  const rows = Math.ceil(isolated.length / perRow);
  result.blocks.push({
    label: isolatedLabel(isolated.length),
    x: 0,
    y: top,
    width: Math.min(isolated.length, perRow) * (w + GRID_GAP) - GRID_GAP,
    height: rows * (h + GRID_GAP) - GRID_GAP,
  });
}

/** Longest-path columns: a node sits one column right of the furthest thing it relies on. */
function columns(
  nodes: readonly FlowNodeIn[],
  out: Map<string, string[]>,
): Map<string, number> {
  const column = new Map<string, number>();
  const visiting = new Set<string>();
  const place = (id: string): number => {
    const known = column.get(id);
    if (known !== undefined) return known;
    // A back edge on a cycle counts as nothing, so a loop cannot recurse forever.
    if (visiting.has(id)) return -1;
    visiting.add(id);
    let c = 0;
    for (const to of out.get(id) ?? []) c = Math.max(c, place(to) + 1);
    visiting.delete(id);
    column.set(id, c);
    return c;
  };
  for (const n of nodes) place(n.id);
  return column;
}

/** Packs desired centres into a column without overlap, keeping their order. */
function pack(
  ids: readonly string[],
  want: Map<string, number>,
  height: Map<string, number>,
): Map<string, number> {
  const placed = new Map<string, number>();
  let floor = Number.NEGATIVE_INFINITY;
  for (const id of ids) {
    const h = height.get(id) ?? 0;
    const y = Math.max(want.get(id) ?? 0, floor + h / 2);
    placed.set(id, y);
    floor = y + h / 2 + GAP_Y;
  }
  // Packing only pushes down; shift the column back so it sits where it wanted to.
  let drift = 0;
  for (const id of ids) drift += (placed.get(id) ?? 0) - (want.get(id) ?? 0);
  drift /= Math.max(ids.length, 1);
  for (const id of ids) placed.set(id, (placed.get(id) ?? 0) - drift);
  return placed;
}

function mean(values: number[]): number | null {
  return values.length === 0
    ? null
    : values.reduce((a, b) => a + b, 0) / values.length;
}

/**
 * Longest-path columns, barycentre ordering sweeps, then each node pulled
 * level with its neighbours.
 */
export function layoutFlow(input: FlowInput): FlowResult {
  const { linked, isolated } = splitIsolated(input);
  const out = new Map<string, string[]>();
  const into = new Map<string, string[]>();
  for (const e of input.edges) {
    out.set(e.from, [...(out.get(e.from) ?? []), e.to]);
    into.set(e.to, [...(into.get(e.to) ?? []), e.from]);
  }
  const column = columns(linked, out);
  const maxCol = Math.max(0, ...column.values());
  const layers: string[][] = Array.from({ length: maxCol + 1 }, () => []);
  for (const n of linked) layers[column.get(n.id) ?? 0].push(n.id);

  // Order: sweep right using what each node relies on, then left using what
  // relies on it, so crossing edges untangle from both sides.
  const rank = new Map<string, number>();
  const rankLayer = (layer: string[]) => {
    for (let i = 0; i < layer.length; i += 1) rank.set(layer[i], i);
  };
  for (const layer of layers) rankLayer(layer);
  for (let s = 0; s < SWEEPS; s += 1) {
    const rightward = s % 2 === 0;
    const range = rightward
      ? layers.map((_, i) => i).slice(1)
      : layers
          .map((_, i) => i)
          .reverse()
          .slice(1);
    for (const li of range) {
      const by = rightward ? out : into;
      const bary = new Map<string, number>();
      for (const id of layers[li]) {
        const m = mean((by.get(id) ?? []).map((n) => rank.get(n) ?? 0));
        bary.set(id, m ?? rank.get(id) ?? 0);
      }
      layers[li].sort((a, b) => (bary.get(a) ?? 0) - (bary.get(b) ?? 0));
      rankLayer(layers[li]);
    }
  }

  const height = new Map(linked.map((n) => [n.id, n.height]));
  const width = Math.max(1, ...linked.map((n) => n.width));
  const y = new Map<string, number>();
  for (const layer of layers) {
    let cursor = 0;
    for (const id of layer) {
      const h = height.get(id) ?? 0;
      y.set(id, cursor + h / 2);
      cursor += h + GAP_Y;
    }
  }
  // Straighten: each node wants the mean height of its neighbours.
  for (let s = 0; s < SWEEPS; s += 1) {
    const order = s % 2 === 0 ? layers : [...layers].reverse();
    for (const layer of order) {
      const want = new Map<string, number>();
      for (const id of layer) {
        const near = [...(out.get(id) ?? []), ...(into.get(id) ?? [])].map(
          (n) => y.get(n) ?? 0,
        );
        want.set(id, mean(near) ?? y.get(id) ?? 0);
      }
      for (const [id, v] of pack(layer, want, height)) y.set(id, v);
    }
  }
  let top = 0;
  for (const n of linked)
    top = Math.min(top, (y.get(n.id) ?? 0) - n.height / 2);
  const result: FlowResult = { positions: new Map(), column, blocks: [] };
  let bottom = 0;
  for (const n of linked) {
    const cy = (y.get(n.id) ?? 0) - top;
    result.positions.set(n.id, {
      x: (column.get(n.id) ?? 0) * (width + GAP_X) + width / 2,
      y: cy,
    });
    bottom = Math.max(bottom, cy + n.height / 2);
  }
  const flowWidth = (maxCol + 1) * (width + GAP_X) - GAP_X;
  placeIsolated(
    isolated,
    result,
    flowWidth,
    linked.length ? bottom + BLOCK_GAP : 0,
  );
  return result;
}
