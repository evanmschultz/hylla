/**
 * Lines drawn over the knowledge graph, routed round its dots and names: a
 * grid over the screen, every dot and every kept name marks its cells taken,
 * and each line is the cheapest path between its two ends through the free
 * cells (A*, eight neighbours), then straightened wherever a straight run
 * stays free. Cells a line already uses cost less to the next one, so lines
 * from one node share a trunk and branch late (a bundle). A line with no free
 * path is not drawn and is counted. Names that may give way (`soft`) are not
 * obstacles: any the drawn lines pass over are returned, so the page hides
 * them while the lines show, and no line is ever drawn across a name.
 */

export interface Disc {
  readonly x: number;
  readonly y: number;
  readonly r: number;
}

export interface Box {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

/** One line: each end is a dot (its index in `dots`) or a bare point (a screen edge). */
export interface RouteEnd {
  readonly key: string;
  readonly from: number | Disc;
  readonly to: number | Disc;
}

export interface Routed {
  /** Each routed line as screen points, from its first end to its second. */
  readonly paths: ReadonlyMap<string, readonly { x: number; y: number }[]>;
  /** Lines with no free path at this zoom. */
  readonly failed: readonly string[];
  /** Indices into `soft` of the names a drawn line passes over: hide them. */
  readonly covered: ReadonlySet<number>;
}

/** Grid cell, in screen px: fine enough to pass between two dots a name apart. */
export const CELL = 4;
/** Room kept round a dot and a name, past the half cell a line may cut. */
const DOT_PAD = 1.5;
/** How far past a dot's body a line pays more, and how much. */
const ROOM = 6;
const ROOM_COST = 3;
const NAME_PAD = 2;
/** Cost of a cell another line already uses: lines share a trunk. */
const SHARED = 0.45;
/** The most cells one search may open before the line is given up. */
const MAX_OPEN = 80000;
const FREE = -1;
/** A cell a kept name takes: never open to a line. */
const WALL = -2;
/** A cell two dots' rooms share: open only to a line leaving one of them, right at its edge. */
const SHARED_ROOM = -3;

export function routeLines(
  width: number,
  height: number,
  dots: readonly Disc[],
  hard: readonly Box[],
  soft: readonly Box[],
  ends: readonly RouteEnd[],
): Routed {
  const cols = Math.max(1, Math.ceil(width / CELL));
  const rows = Math.max(1, Math.ceil(height / CELL));
  // Who takes each cell: FREE, one dot's index, or WALL.
  const owner = new Int32Array(cols * rows).fill(FREE);
  const each = (x0: number, y0: number, x1: number, y1: number, fn: (i: number, cx: number, cy: number) => void) => {
    const c0 = Math.max(0, Math.floor(x0 / CELL));
    const c1 = Math.min(cols - 1, Math.floor(x1 / CELL));
    const r0 = Math.max(0, Math.floor(y0 / CELL));
    const r1 = Math.min(rows - 1, Math.floor(y1 / CELL));
    for (let r = r0; r <= r1; r += 1) {
      for (let c = c0; c <= c1; c += 1) fn(r * cols + c, (c + 0.5) * CELL, (r + 0.5) * CELL);
    }
  };
  // A dot's body, plus the half cell a straight run may cut: never crossed. Its wider room
  // only costs more, so a line keeps its distance where it can and still slips between two dots.
  const body = (d: Disc) => d.r + DOT_PAD + CELL * 0.75;
  const roomCost = new Float32Array(cols * rows).fill(1);
  // The cells a dot itself covers, by whose: never opened to a line of another dot.
  const core = new Int32Array(cols * rows).fill(FREE);
  dots.forEach((d, k) => {
    const rb = body(d);
    const rr = rb + ROOM;
    const rc = d.r + CELL;
    each(d.x - rr, d.y - rr, d.x + rr, d.y + rr, (i, x, y) => {
      const dist2 = (x - d.x) ** 2 + (y - d.y) ** 2;
      if (dist2 <= rc * rc) core[i] = core[i] === FREE ? k : SHARED_ROOM;
      if (dist2 > rr * rr) return;
      if (dist2 > rb * rb) {
        roomCost[i] = ROOM_COST;
        return;
      }
      owner[i] = owner[i] === FREE ? k : owner[i] === WALL ? WALL : SHARED_ROOM;
    });
  });
  for (const b of hard) {
    const p = NAME_PAD + CELL / 2;
    each(b.x0 - p, b.y0 - p, b.x1 + p, b.y1 + p, (i) => {
      owner[i] = WALL;
    });
  }
  const used = new Uint8Array(cols * rows);
  const paths = new Map<string, { x: number; y: number }[]>();
  const failed: string[] = [];
  const cellOf = (x: number, y: number) => {
    const c = Math.min(cols - 1, Math.max(0, Math.floor(x / CELL)));
    const r = Math.min(rows - 1, Math.max(0, Math.floor(y / CELL)));
    return r * cols + c;
  };
  const point = (e: number | Disc): Disc => (typeof e === "number" ? dots[e] : e);
  for (const end of ends) {
    const a = point(end.from);
    const b = point(end.to);
    // A line's own dots are open to it; a bare end (a screen edge) frees a small spot of its own.
    const own = (e: number | Disc, i: number) => {
      if (owner[i] === WALL) return false;
      // Another dot's own cells stay shut, even right beside this one.
      if (core[i] !== FREE && core[i] !== e) return false;
      if (typeof e === "number" && owner[i] === e) return true;
      const x = ((i % cols) + 0.5) * CELL;
      const y = (Math.floor(i / cols) + 0.5) * CELL;
      const d = point(e);
      // Its own dot, and a cell's width round it, even where a neighbour's room overlaps.
      return (x - d.x) ** 2 + (y - d.y) ** 2 <= (d.r + CELL) ** 2 || (typeof e !== "number" && (x - d.x) ** 2 + (y - d.y) ** 2 <= (2 * CELL) ** 2);
    };
    const blocked = (i: number) => owner[i] !== FREE && !own(end.from, i) && !own(end.to, i);
    const found = search(cols, rows, cellOf(a.x, a.y), cellOf(b.x, b.y), blocked, used, roomCost);
    if (found === null) {
      failed.push(end.key);
      continue;
    }
    for (const i of found) used[i] = 1;
    const pts = straighten(found, cols, blocked).map((i) => ({ x: ((i % cols) + 0.5) * CELL, y: (Math.floor(i / cols) + 0.5) * CELL }));
    // The line stops at each dot's rim, on the side it comes from, so it never runs inside a dot.
    const rim = (d: Disc, toward: { x: number; y: number }) => {
      const len = Math.hypot(toward.x - d.x, toward.y - d.y);
      return len <= d.r || len === 0 ? { x: d.x, y: d.y } : { x: d.x + ((toward.x - d.x) * d.r) / len, y: d.y + ((toward.y - d.y) * d.r) / len };
    };
    const second = pts.length > 2 ? pts[1] : { x: b.x, y: b.y };
    const before = pts.length > 2 ? pts[pts.length - 2] : { x: a.x, y: a.y };
    pts[0] = rim(a, second);
    pts[pts.length - 1] = rim(b, before);
    paths.set(end.key, pts);
  }
  // Names a drawn line passes over give way to it.
  const covered = new Set<number>();
  const passes = (pts: readonly { x: number; y: number }[], box: Box) => {
    for (let k = 0; k + 1 < pts.length; k += 1) {
      const p = pts[k];
      const q = pts[k + 1];
      const n = Math.max(1, Math.ceil(Math.hypot(q.x - p.x, q.y - p.y) / 2));
      for (let s = 0; s <= n; s += 1) {
        const x = p.x + ((q.x - p.x) * s) / n;
        const y = p.y + ((q.y - p.y) * s) / n;
        if (x > box.x0 - NAME_PAD && x < box.x1 + NAME_PAD && y > box.y0 - NAME_PAD && y < box.y1 + NAME_PAD) return true;
      }
    }
    return false;
  };
  soft.forEach((box, k) => {
    for (const pts of paths.values()) {
      if (passes(pts, box)) {
        covered.add(k);
        return;
      }
    }
  });
  return { paths, failed, covered };
}

/** A* over the grid; null when no free path exists within the search budget. */
function search(
  cols: number,
  rows: number,
  start: number,
  goal: number,
  blocked: (i: number) => boolean,
  used: Uint8Array,
  roomCost: Float32Array,
): number[] | null {
  const n = cols * rows;
  const g = new Float32Array(n).fill(Number.POSITIVE_INFINITY);
  const came = new Int32Array(n).fill(-1);
  const closed = new Uint8Array(n);
  const gc = goal % cols;
  const gr = Math.floor(goal / cols);
  const h = (i: number) => {
    const dx = Math.abs((i % cols) - gc);
    const dy = Math.abs(Math.floor(i / cols) - gr);
    // Octile distance, scaled to the cheapest cell so a shared trunk is never ruled out.
    return SHARED * (Math.max(dx, dy) + (Math.SQRT2 - 1) * Math.min(dx, dy));
  };
  const heap = new Heap();
  g[start] = 0;
  heap.push(start, h(start));
  let opened = 0;
  while (heap.size > 0) {
    const i = heap.pop();
    if (i === goal) {
      const out: number[] = [];
      for (let c = goal; c !== -1; c = came[c]) out.push(c);
      return out.reverse();
    }
    if (closed[i]) continue;
    closed[i] = 1;
    opened += 1;
    if (opened > MAX_OPEN) return null;
    const c = i % cols;
    const r = Math.floor(i / cols);
    for (let dr = -1; dr <= 1; dr += 1) {
      for (let dc = -1; dc <= 1; dc += 1) {
        if (dr === 0 && dc === 0) continue;
        const nc = c + dc;
        const nr = r + dr;
        if (nc < 0 || nr < 0 || nc >= cols || nr >= rows) continue;
        const j = nr * cols + nc;
        if (closed[j] || blocked(j)) continue;
        // A diagonal step may not cut the corner of a taken cell.
        if (dc !== 0 && dr !== 0 && (blocked(r * cols + nc) || blocked(nr * cols + c))) continue;
        const step = (dc !== 0 && dr !== 0 ? Math.SQRT2 : 1) * (used[j] ? SHARED : 1) * roomCost[j];
        const cost = g[i] + step;
        if (cost < g[j]) {
          g[j] = cost;
          came[j] = i;
          heap.push(j, cost + h(j));
        }
      }
    }
  }
  return null;
}

/** Keeps a cell only where the line must turn: each kept run is a straight line through free cells. */
function straighten(cells: readonly number[], cols: number, blocked: (i: number) => boolean): number[] {
  if (cells.length <= 2) return [...cells];
  const clear = (a: number, b: number) => {
    const ax = (a % cols) + 0.5;
    const ay = Math.floor(a / cols) + 0.5;
    const bx = (b % cols) + 0.5;
    const by = Math.floor(b / cols) + 0.5;
    const steps = Math.ceil(Math.max(Math.abs(bx - ax), Math.abs(by - ay)) * 4);
    for (let s = 1; s < steps; s += 1) {
      const t = s / steps;
      const x = ax + (bx - ax) * t;
      const y = ay + (by - ay) * t;
      // The line's own width: the cells either side of the sample are checked too.
      for (const [ox, oy] of [[0, 0], [0.3, 0], [-0.3, 0], [0, 0.3], [0, -0.3]]) {
        if (blocked(Math.floor(y + oy) * cols + Math.floor(x + ox))) return false;
      }
    }
    return true;
  };
  const out = [cells[0]];
  let anchor = 0;
  while (anchor < cells.length - 1) {
    let far = anchor + 1;
    for (let k = cells.length - 1; k > anchor + 1; k -= 1) {
      if (clear(cells[anchor], cells[k])) {
        far = k;
        break;
      }
    }
    out.push(cells[far]);
    anchor = far;
  }
  return out;
}

/** A binary min-heap of grid cells by priority. */
class Heap {
  private readonly items: number[] = [];
  private readonly keys: number[] = [];

  get size(): number {
    return this.items.length;
  }

  push(item: number, key: number): void {
    this.items.push(item);
    this.keys.push(key);
    let i = this.items.length - 1;
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (this.keys[p] <= this.keys[i]) break;
      this.swap(i, p);
      i = p;
    }
  }

  pop(): number {
    const top = this.items[0];
    const lastItem = this.items.pop() as number;
    const lastKey = this.keys.pop() as number;
    if (this.items.length > 0) {
      this.items[0] = lastItem;
      this.keys[0] = lastKey;
      let i = 0;
      for (;;) {
        const l = 2 * i + 1;
        const r = l + 1;
        let m = i;
        if (l < this.items.length && this.keys[l] < this.keys[m]) m = l;
        if (r < this.items.length && this.keys[r] < this.keys[m]) m = r;
        if (m === i) break;
        this.swap(i, m);
        i = m;
      }
    }
    return top;
  }

  private swap(a: number, b: number): void {
    [this.items[a], this.items[b]] = [this.items[b], this.items[a]];
    [this.keys[a], this.keys[b]] = [this.keys[b], this.keys[a]];
  }
}
