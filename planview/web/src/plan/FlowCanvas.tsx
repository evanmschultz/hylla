/**
 * The FLOW layout drawn as SVG: boxes with readable names, the start of the
 * flow is up (left in landscape, top in portrait, DL-470). The read-first
 * pages have their own look, and the reading path whole picture → 4/4 →
 * sections is drawn as one thick line. Scroll pans, pinch or Ctrl+scroll zooms, drag pans; on a
 * touch screen one finger pans and two pinch. Nothing reacts to the pointer
 * passing over a box (DL-469 item 3); a click or tap is the only trigger.
 */

import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type Ref,
} from "react";
import type { CanvasHandle, Insets } from "@/features/graph/PlanCosmosCanvas";
import type { EdgeKind, PlanData, PlanNode } from "./api";
import { type Chain, onChainPath } from "./chain";
import { edgeKey, type FlowDir, type FlowLayout, NODE_H, NODE_W, type Point } from "./flowLayout";
import { nodeKind } from "./kinds";
import type { LabelMode } from "./options";

const MIN_K = 0.25;
/** The smallest zoom a framing picks by itself: 12.5px names stay at 11px or more. */
const READABLE_K = 0.9;
/** The smallest zoom a click's framing picks: names stay at 10px. */
const NEAR_K = 0.8;
const MAX_K = 2;
const PAD = 40;
/** Characters that fit a box at the 12.5px label size. */
const BOX_CHARS = 31;
const LABEL_PX = 12.5;
/** The smallest a name is drawn on screen, whatever the zoom. */
const MIN_SCREEN_PX = 11;
const DRAG_SLOP_PX = 6;

interface View {
  x: number;
  y: number;
  k: number;
}

function cut(text: string, n: number): string {
  return text.length <= n ? text : `${text.slice(0, n - 1)}…`;
}

/** A smooth S between two points across a gap between levels, along the flow. */
function bend(a: Point, b: Point, dir: FlowDir): string {
  if (dir === "tb") {
    const dy = Math.max(24, (b.y - a.y) / 2);
    return `C${a.x},${a.y + dy} ${b.x},${b.y - dy} ${b.x},${b.y}`;
  }
  const dx = Math.max(24, (b.x - a.x) / 2);
  return `C${a.x + dx},${a.y} ${b.x - dx},${b.y} ${b.x},${b.y}`;
}

/** Where an edge leaves a box: its downstream side (right in landscape, bottom in portrait). */
function exitOf(p: Point, dir: FlowDir): Point {
  return dir === "lr" ? { x: p.x + NODE_W, y: p.y + NODE_H / 2 } : { x: p.x + NODE_W / 2, y: p.y + NODE_H };
}

/** Where an edge enters a box: its upstream side (left in landscape, top in portrait). */
function entryOf(p: Point, dir: FlowDir): Point {
  return dir === "lr" ? { x: p.x, y: p.y + NODE_H / 2 } : { x: p.x + NODE_W / 2, y: p.y };
}

/** Through each waypoint's slot, then into the target; bends only in the gaps. */
function routedPath(a: Point, b: Point, way: readonly (readonly [Point, Point])[], dir: FlowDir): string {
  const start = exitOf(a, dir);
  const end = entryOf(b, dir);
  let d = `M${start.x},${start.y}`;
  let at = start;
  for (const [entry, exit] of way) {
    d += ` ${bend(at, entry, dir)} L${exit.x},${exit.y}`;
    at = exit;
  }
  return `${d} ${bend(at, end, dir)}`;
}

/** An edge not laid out (a preview, a wait): leaves the downstream side, or loops round the boxes when it points back up. */
function freePath(a: Point, b: Point, dir: FlowDir): string {
  const s = exitOf(a, dir);
  const e = entryOf(b, dir);
  if (dir === "lr" ? e.x > s.x : e.y > s.y) return `M${s.x},${s.y} ${bend(s, e, dir)}`;
  if (dir === "tb") {
    const side = Math.max(a.x, b.x) + NODE_W + 60;
    return `M${a.x + NODE_W},${a.y + NODE_H / 2} C${side},${a.y + NODE_H / 2} ${side},${b.y + NODE_H / 2} ${b.x + NODE_W},${b.y + NODE_H / 2}`;
  }
  const lift = Math.min(a.y, b.y) - 60;
  return `M${a.x + NODE_W / 2},${a.y} C${a.x + NODE_W / 2},${lift} ${b.x + NODE_W / 2},${lift} ${b.x + NODE_W / 2},${b.y}`;
}

export interface FlowCanvasProps {
  data: PlanData;
  layout: FlowLayout;
  palette: ReadonlyMap<string, string>;
  chain: Chain | null;
  selected: string | null;
  preview: { from: string; targets: ReadonlySet<string>; option: string } | null;
  /** Edge kinds the chain counts: only those are lit, and `changes` is drawn only then. */
  counted: ReadonlySet<EdgeKind>;
  /** "chain": names only on the focus and its chain (sections only when nothing is clicked). */
  labels: LabelMode;
  /** "Group by section": each node's section, and a section's short name, for the bands. */
  groups: { of: (id: string) => string | null; name: (section: string) => string } | null;
  /** `at` is where the pointer was, in page px, for the loading mark. */
  onNodeClick: (id: string, at: { x: number; y: number }) => void;
  onBackgroundClick: () => void;
  onCamera: () => void;
  ref?: Ref<CanvasHandle>;
}

export function FlowCanvas({
  data,
  layout,
  palette,
  chain,
  selected,
  preview,
  counted,
  labels,
  groups,
  onNodeClick,
  onBackgroundClick,
  onCamera,
  ref,
}: FlowCanvasProps): React.ReactElement {
  const hostRef = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>({ x: PAD, y: PAD, k: 1 });
  const viewRef = useRef(view);
  viewRef.current = view;
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean } | null>(null);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const pinch = useRef<{ dist: number; k: number; cx: number; cy: number; vx: number; vy: number } | null>(null);

  useEffect(() => {
    onCamera();
  }, [view, onCamera]);

  /**
   * Frames these nodes (all when null) in the uncovered part of the view.
   * `floor` keeps the names readable: below it the frame starts at the left
   * and the rest is a scroll away, rather than everything shrunk past reading.
   */
  const fitTo = useCallback(
    (ids: readonly string[] | null, floor = MIN_K, insets: Insets = {}) => {
      const host = hostRef.current;
      if (host === null) return;
      const b = host.getBoundingClientRect();
      const pts = (ids ?? [...layout.pos.keys()])
        .map((id) => layout.pos.get(id))
        .filter((p): p is Point => p !== undefined);
      if (pts.length === 0) return;
      const l = insets.left ?? 0;
      const t = insets.top ?? 0;
      const w = b.width - l - (insets.right ?? 0);
      const h = b.height - t - (insets.bottom ?? 0);
      const minX = Math.min(...pts.map((p) => p.x));
      const minY = Math.min(...pts.map((p) => p.y));
      const maxX = Math.max(...pts.map((p) => p.x + NODE_W));
      const maxY = Math.max(...pts.map((p) => p.y + NODE_H));
      const fitK = Math.min(1, (w - 2 * PAD) / (maxX - minX), (h - 2 * PAD) / (maxY - minY));
      const k = Math.max(floor, fitK);
      const spanW = (maxX - minX) * k;
      const spanH = (maxY - minY) * k;
      const fitsW = spanW <= w - 2 * PAD;
      const fitsH = spanH <= h - 2 * PAD;
      const centreX = l + (w - (maxX + minX) * k) / 2;
      const centreY = t + (h - (maxY + minY) * k) / 2;
      // Too big to fit: the start of the flow shows first, centred across on
      // the top-level nodes, and the rest is a scroll away.
      if (layout.dir === "tb") {
        const roots = pts.filter((p) => p.y === minY);
        const rootX = roots.reduce((s, p) => s + p.x + NODE_W / 2, 0) / roots.length;
        setView({ k, x: fitsW ? centreX : l + w / 2 - rootX * k, y: fitsH ? centreY : t + PAD - minY * k });
        return;
      }
      const roots = pts.filter((p) => p.x === minX);
      const rootY = roots.reduce((s, p) => s + p.y + NODE_H / 2, 0) / roots.length;
      setView({ k, x: fitsW ? centreX : l + PAD - minX * k, y: fitsH ? centreY : t + h / 2 - rootY * k });
    },
    [layout],
  );

  // A new layout (data, pin or filter change) starts framed and readable,
  // before the first paint so it never shows unframed.
  useLayoutEffect(() => {
    fitTo(null, READABLE_K);
  }, [fitTo]);

  useImperativeHandle(
    ref,
    () => ({
      screenPos(id) {
        const p = layout.pos.get(id);
        if (!p) return null;
        const v = viewRef.current;
        return {
          x: v.x + (p.x + NODE_W / 2) * v.k,
          y: v.y + (p.y + NODE_H / 2) * v.k,
          r: (NODE_W / 2) * v.k,
        };
      },
      screenRect(id) {
        const p = layout.pos.get(id);
        if (!p) return null;
        const v = viewRef.current;
        // The "changed by" tag sits 18px above a marked box.
        return { x: v.x + p.x * v.k, y: v.y + (p.y - 18) * v.k, w: NODE_W * v.k, h: (NODE_H + 18) * v.k };
      },
      reveal(id, insets = {}) {
        const p = layout.pos.get(id);
        const host = hostRef.current;
        if (!p || host === null) return;
        const b = host.getBoundingClientRect();
        const v = viewRef.current;
        const l = insets.left ?? 0;
        const t = insets.top ?? 0;
        const r = b.width - (insets.right ?? 0);
        const bt = b.height - (insets.bottom ?? 0);
        const sx = v.x + p.x * v.k;
        const sy = v.y + p.y * v.k;
        const inside =
          sx >= l + PAD / 2 &&
          sy >= t + PAD / 2 &&
          sx + NODE_W * v.k <= r - PAD / 2 &&
          sy + NODE_H * v.k <= bt - PAD / 2;
        if (inside) return;
        // Off screen: centre it in the uncovered part, so what lies on both
        // sides of it shows too.
        setView({
          ...v,
          x: (l + r) / 2 - (p.x + NODE_W / 2) * v.k,
          y: (t + bt) / 2 - (p.y + NODE_H / 2) * v.k,
        });
      },
      // Every named node must show, uncovered (an option preview): that
      // outranks the reading floor, and the legend names them in full.
      fit(ids, insets) {
        fitTo(ids, MIN_K, insets);
      },
      // A click: the node and its immediate neighbours, in the part the box
      // leaves free. Never zooms in, and never below NEAR_K; when they cannot
      // all fit, the node itself is centred.
      fitNear(ids, insets = {}) {
        const host = hostRef.current;
        const pts = ids.map((id) => layout.pos.get(id)).filter((p): p is Point => p !== undefined);
        if (host === null || pts.length === 0) return;
        const b = host.getBoundingClientRect();
        const v = viewRef.current;
        const l = insets.left ?? 0;
        const t = insets.top ?? 0;
        const w = b.width - l - (insets.right ?? 0);
        const h = b.height - t - (insets.bottom ?? 0);
        const minX = Math.min(...pts.map((p) => p.x));
        const minY = Math.min(...pts.map((p) => p.y));
        const maxX = Math.max(...pts.map((p) => p.x + NODE_W));
        const maxY = Math.max(...pts.map((p) => p.y + NODE_H));
        const inside = (k: number, x: number, y: number) =>
          x + minX * k >= l + PAD / 2 &&
          y + minY * k >= t + PAD / 2 &&
          x + maxX * k <= l + w - PAD / 2 &&
          y + maxY * k <= t + h - PAD / 2;
        if (inside(v.k, v.x, v.y)) return;
        const fitK = Math.min((w - 2 * PAD) / (maxX - minX), (h - 2 * PAD) / (maxY - minY));
        const k = Math.min(v.k, Math.max(NEAR_K, fitK));
        if (fitK >= NEAR_K || fitK >= v.k) {
          setView({ k, x: l + (w - (maxX + minX) * k) / 2, y: t + (h - (maxY + minY) * k) / 2 });
          return;
        }
        const f = pts[0];
        setView({ k, x: l + w / 2 - (f.x + NODE_W / 2) * k, y: t + h / 2 - (f.y + NODE_H / 2) * k });
      },
    }),
    [layout, fitTo],
  );

  // Wheel: a passive React listener cannot stop the page scrolling, so this
  // one is attached by hand.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const v = viewRef.current;
      if (e.ctrlKey || e.metaKey) {
        const b = host.getBoundingClientRect();
        const cx = e.clientX - b.left;
        const cy = e.clientY - b.top;
        const k = Math.min(MAX_K, Math.max(MIN_K, v.k * Math.exp(-e.deltaY * 0.01)));
        setView({ k, x: cx - ((cx - v.x) * k) / v.k, y: cy - ((cy - v.y) * k) / v.k });
      } else {
        setView({ ...v, x: v.x - e.deltaX, y: v.y - e.deltaY });
      }
    };
    host.addEventListener("wheel", onWheel, { passive: false });
    return () => host.removeEventListener("wheel", onWheel);
  }, []);

  const zoomBy = (factor: number) => {
    const host = hostRef.current;
    if (host === null) return;
    const b = host.getBoundingClientRect();
    const v = viewRef.current;
    const k = Math.min(MAX_K, Math.max(MIN_K, v.k * factor));
    const cx = b.width / 2;
    const cy = b.height / 2;
    setView({ k, x: cx - ((cx - v.x) * k) / v.k, y: cy - ((cy - v.y) * k) / v.k });
  };

  const lit = chain?.all ?? null;
  const edges = data.edges.filter(
    (e) =>
      (e.kind === "contains" || e.kind === "shapes") &&
      layout.pos.has(e.from) &&
      layout.pos.has(e.to),
  );
  const waits = data.edges.filter(
    (e) => e.kind === "blocked_by" && layout.pos.has(e.from) && layout.pos.has(e.to),
  );
  const changeEdges = counted.has("changes")
    ? [
        ...new Map(
          data.edges
            .filter((e) => e.kind === "changes" && layout.pos.has(e.from) && layout.pos.has(e.to))
            .map((e) => [edgeKey(e.from, e.to), e] as const),
        ).values(),
      ]
    : [];
  const litEdge = (kind: EdgeKind, from: string, to: string) =>
    chain !== null && counted.has(kind) && onChainPath(chain, from, to);
  const dir = layout.dir;

  // The reading path: the whole picture, then the 4/4 (the read-first page that
  // holds the sections), then each section.
  const kindOf = new Map(data.nodes.map((n) => [n.id, n.kind]));
  const spine = new Set(
    data.edges
      .filter((e) => e.kind === "contains" && kindOf.get(e.from) === "context" && kindOf.get(e.to) === "group")
      .map((e) => e.from),
  );
  const onPath = (from: string, to: string) =>
    (kindOf.get(from) === "context" && spine.has(to)) || (spine.has(from) && kindOf.get(to) === "group");
  // Written inside the box: stacked look-ups leave no room above them.
  const readTag = (n: PlanNode): string => (n.parent === null ? "1" : spine.has(n.id) ? "2" : "Look-up");

  // One band per run of a section's nodes in a level, behind the boxes.
  const bands: { key: string; x: number; y: number; w: number; h: number; name: string }[] = [];
  if (groups !== null) {
    layout.columns.forEach((col, ci) => {
      let run: { sec: string; ids: string[] } | null = null;
      const close = () => {
        if (run === null) return;
        const ps = run.ids.map((id) => layout.pos.get(id) as Point);
        const x = Math.min(...ps.map((p) => p.x));
        const y = Math.min(...ps.map((p) => p.y));
        const w = Math.max(...ps.map((p) => p.x)) + NODE_W - x;
        const h = Math.max(...ps.map((p) => p.y)) + NODE_H - y;
        bands.push({ key: `${ci}-${run.sec}-${x}-${y}`, x, y, w, h, name: groups.name(run.sec) });
        run = null;
      };
      for (const id of col) {
        const sec = groups.of(id);
        if (sec === null || (run !== null && run.sec !== sec)) close();
        if (sec === null) continue;
        if (run === null) run = { sec, ids: [] };
        run.ids.push(id);
      }
      close();
    });
  }
  const previewEdges =
    preview === null
      ? []
      : [...preview.targets]
          .filter((t) => layout.pos.has(t) && layout.pos.has(preview.from))
          .map((t) => ({ from: preview.from, to: t }));

  const nodeBox = (n: PlanNode) => {
    const p = layout.pos.get(n.id);
    if (!p) return null;
    const kind = nodeKind(n);
    const inChain = lit === null || lit.has(n.id);
    const isFocus = chain?.focus === n.id;
    const isSelected = selected === n.id;
    const isPreview = preview?.targets.has(n.id) ?? false;
    const context = n.kind === "context";
    const group = n.kind === "group" || context;
    const named = labels === "all" || (chain === null ? group : chain.all.has(n.id));
    // Zoomed out, a name keeps a readable size on screen and is cut shorter,
    // so a framed chain of fifty still reads "P1 · Where…" rather than specks.
    const fontSize = Math.min(NODE_H * 0.9, Math.max(LABEL_PX, MIN_SCREEN_PX / view.k));
    const chars = Math.max(4, Math.floor((BOX_CHARS * LABEL_PX) / fontSize));
    const marked = kind === "answered" || kind === "needs you";
    const stroke = isPreview
      ? "var(--preview)"
      : isFocus || (lit !== null && inChain)
        ? "var(--chain)"
        : "var(--border)";
    return (
      <g
        key={n.id}
        transform={`translate(${p.x},${p.y})`}
        opacity={inChain || isPreview ? 1 : 0.22}
        className="cursor-pointer"
        data-node-id={n.id}
        onClick={(e) => {
          e.stopPropagation();
          if (drag.current?.moved) return;
          onNodeClick(n.id, { x: e.clientX, y: e.clientY });
        }}
      >
        <title>{n.title}</title>
        {context && (
          // A read-first page, never a choice: a second outline round the box.
          <rect x={-4} y={-4} width={NODE_W + 8} height={NODE_H + 8} rx={12} fill="none" stroke="var(--foreground)" strokeWidth={1.5} />
        )}
        <rect
          width={NODE_W}
          height={NODE_H}
          rx={8}
          fill={context ? "var(--secondary)" : group ? "var(--muted)" : "var(--card)"}
          stroke={context && !isFocus && !(lit !== null && inChain) && !isPreview ? "var(--foreground)" : stroke}
          strokeWidth={isFocus ? 3.5 : isPreview ? 3 : context ? 2 : inChain && lit !== null ? 2 : 1}
          strokeDasharray={isPreview ? "6 4" : undefined}
        />
        {isSelected && !isFocus && (
          <rect
            x={-4}
            y={-4}
            width={NODE_W + 8}
            height={NODE_H + 8}
            rx={11}
            fill="none"
            stroke="var(--foreground)"
            strokeWidth={1.5}
          />
        )}
        <rect x={0} y={0} width={6} height={NODE_H} rx={3} fill={palette.get(kind) ?? "#BBBBBB"} />
        {named && (
          <text
            x={12}
            y={NODE_H / 2}
            dominantBaseline="central"
            fontSize={fontSize}
            fontWeight={group ? 650 : 500}
            fill="var(--foreground)"
          >
            {cut(context ? `${readTag(n)} · ${n.title}` : n.title, chars - (marked ? Math.ceil(3 * (LABEL_PX / fontSize)) + 1 : 0))}
          </text>
        )}
        {kind === "answered" && (
          <text x={NODE_W - 12} y={NODE_H / 2} dominantBaseline="central" textAnchor="middle" fontSize={13} fill="var(--foreground)">
            ✓
          </text>
        )}
        {kind === "needs you" && (
          <circle cx={NODE_W - 12} cy={NODE_H / 2} r={4.5} fill={palette.get(kind) ?? "#BBBBBB"} stroke="var(--foreground)" strokeWidth={1} />
        )}
        {isPreview && (
          <text x={0} y={-6} fontSize={11} fontWeight={600} fill="var(--preview)">
            changed by {preview?.option}
          </text>
        )}
      </g>
    );
  };

  // `drag` stays set after the pointer lifts: the click that follows a drag
  // reads `moved` and is dropped. The next pointerdown starts it afresh.
  const endPan = (e: React.PointerEvent) => {
    pointers.current.delete(e.pointerId);
    if (pointers.current.size < 2) pinch.current = null;
  };

  return (
    <>
    <div
      ref={hostRef}
      className="absolute inset-x-0 top-0 bottom-14 touch-none overflow-hidden bg-background select-none"
      data-testid="flow-canvas"
      onPointerDown={(e) => {
        if (e.pointerType === "mouse" && e.button !== 0) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        if (pointers.current.size === 2) {
          const host = hostRef.current;
          const [a, b] = [...pointers.current.values()];
          const r = host?.getBoundingClientRect();
          pinch.current = {
            dist: Math.hypot(a.x - b.x, a.y - b.y),
            k: view.k,
            cx: (a.x + b.x) / 2 - (r?.left ?? 0),
            cy: (a.y + b.y) / 2 - (r?.top ?? 0),
            vx: view.x,
            vy: view.y,
          };
          if (drag.current) drag.current.moved = true;
          return;
        }
        drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y, moved: false };
      }}
      onPointerMove={(e) => {
        if (!pointers.current.has(e.pointerId)) return;
        // A mouse released outside the canvas sends no pointerup here; a
        // move with no button down means the drag is over, never a pan.
        if (e.pointerType === "mouse" && e.buttons === 0) {
          pointers.current.delete(e.pointerId);
          return;
        }
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const pz = pinch.current;
        if (pz !== null && pointers.current.size >= 2) {
          const [a, b] = [...pointers.current.values()];
          const k = Math.min(MAX_K, Math.max(MIN_K, (pz.k * Math.hypot(a.x - b.x, a.y - b.y)) / Math.max(1, pz.dist)));
          setView({ k, x: pz.cx - ((pz.cx - pz.vx) * k) / pz.k, y: pz.cy - ((pz.cy - pz.vy) * k) / pz.k });
          return;
        }
        const d = drag.current;
        if (d === null) return;
        const dx = e.clientX - d.x;
        const dy = e.clientY - d.y;
        if (!d.moved && Math.hypot(dx, dy) < DRAG_SLOP_PX) return;
        d.moved = true;
        setView((v) => ({ ...v, x: d.vx + dx, y: d.vy + dy }));
      }}
      onPointerUp={endPan}
      onPointerCancel={endPan}
    >
      <svg
        className="absolute inset-0 h-full w-full"
        aria-hidden="true"
        onClick={() => {
          if (drag.current?.moved) return;
          onBackgroundClick();
        }}
      >
        <defs>
          {(["rest", "chain", "preview", "wait", "path"] as const).map((m) => (
            <marker
              key={m}
              id={`arrow-${m}`}
              viewBox="0 0 10 10"
              refX={9}
              refY={5}
              markerWidth={7}
              markerHeight={7}
              orient="auto-start-reverse"
            >
              <path
                d="M0,0 L10,5 L0,10 z"
                fill={
                  m === "rest"
                    ? "var(--muted-foreground)"
                    : m === "chain"
                      ? "var(--chain)"
                      : m === "preview"
                        ? "var(--preview)"
                        : m === "path"
                          ? "var(--foreground)"
                          : "var(--wait)"
                }
              />
            </marker>
          ))}
        </defs>
        <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
          {bands.map((band) => (
            <g key={band.key} data-band={band.name}>
              <rect
                x={band.x - 8}
                y={band.y - 6}
                width={band.w + 16}
                height={band.h + 12}
                rx={12}
                fill="var(--muted)"
                fillOpacity={0.55}
                stroke="var(--muted-foreground)"
                strokeOpacity={0.5}
                strokeDasharray="3 3"
              />
              <text
                x={dir === "lr" ? band.x - 12 : band.x - 8}
                y={dir === "lr" ? band.y : band.y - 10}
                textAnchor={dir === "lr" ? "end" : "start"}
                dominantBaseline={dir === "lr" ? "hanging" : "auto"}
                fontSize={Math.min(NODE_H * 0.9, Math.max(LABEL_PX, MIN_SCREEN_PX / view.k))}
                fontWeight={700}
                fill="var(--foreground)"
              >
                {band.name}
              </text>
            </g>
          ))}
          {edges.map((e, i) => {
            const a = layout.pos.get(e.from);
            const b = layout.pos.get(e.to);
            if (!a || !b) return null;
            const on = litEdge(e.kind, e.from, e.to);
            const dim = chain !== null && !on;
            const path = e.kind === "contains" && onPath(e.from, e.to);
            return (
              <path
                key={`${e.kind}-${e.from}-${e.to}-${i}`}
                data-edge={edgeKey(e.from, e.to)}
                data-lit={on ? "true" : "false"}
                data-reading-path={path ? "true" : undefined}
                d={routedPath(a, b, layout.routes.get(edgeKey(e.from, e.to)) ?? [], dir)}
                fill="none"
                stroke={on ? "var(--chain)" : path ? "var(--foreground)" : "var(--muted-foreground)"}
                strokeOpacity={dim ? 0.12 : on ? 1 : path ? 0.85 : 0.45}
                strokeWidth={on ? 2.2 : path ? 3 : 1.2}
                strokeDasharray={e.kind === "contains" && !path ? "5 4" : undefined}
                markerEnd={dim ? undefined : on ? "url(#arrow-chain)" : path ? "url(#arrow-path)" : "url(#arrow-rest)"}
              />
            );
          })}
          {waits.map((e) => {
            const a = layout.pos.get(e.from);
            const b = layout.pos.get(e.to);
            if (!a || !b) return null;
            const lit = litEdge("blocked_by", e.from, e.to);
            const near = chain === null || e.from === chain.focus || e.to === chain.focus || lit;
            return (
              <path
                key={`wait-${e.from}-${e.to}`}
                data-wait={edgeKey(e.from, e.to)}
                data-lit={lit ? "true" : "false"}
                d={freePath(a, b, dir)}
                fill="none"
                stroke="var(--wait)"
                strokeOpacity={near ? 1 : 0.3}
                strokeWidth={lit ? 3 : 2}
                strokeDasharray="2 5"
                strokeLinecap="round"
                markerEnd="url(#arrow-wait)"
              />
            );
          })}
          {changeEdges.map((e) => {
            const a = layout.pos.get(e.from);
            const b = layout.pos.get(e.to);
            if (!a || !b) return null;
            const on = litEdge("changes", e.from, e.to);
            return (
              <path
                key={`changes-${e.from}-${e.to}`}
                data-changes={edgeKey(e.from, e.to)}
                data-lit={on ? "true" : "false"}
                d={freePath(a, b, dir)}
                fill="none"
                stroke={on ? "var(--chain)" : "var(--muted-foreground)"}
                strokeOpacity={on ? 1 : chain === null ? 0.4 : 0.1}
                strokeWidth={on ? 2.2 : 1.2}
                strokeDasharray="9 3 2 3"
                markerEnd={on ? "url(#arrow-chain)" : undefined}
              />
            );
          })}
          {previewEdges.map((e) => {
            const a = layout.pos.get(e.from);
            const b = layout.pos.get(e.to);
            if (!a || !b) return null;
            return (
              <path
                key={`preview-${e.to}`}
                d={freePath(a, b, dir)}
                fill="none"
                stroke="var(--preview)"
                strokeWidth={2.4}
                strokeDasharray="7 5"
                markerEnd="url(#arrow-preview)"
              />
            );
          })}
          {data.nodes.map((n) => nodeBox(n))}
        </g>
      </svg>
    </div>
    {/* The zoom bar has a strip of its own under the drawing, so it can never cover a node. */}
    <div
      className="absolute inset-x-0 bottom-0 z-10 flex h-14 items-center justify-end border-t bg-background px-3"
      data-testid="zoom-bar"
    >
      <div className="flex gap-1">
        <button
          type="button"
          className="h-10 min-w-10 rounded-xl px-2 text-base hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          onClick={() => zoomBy(1.25)}
          aria-label="Zoom in"
        >
          +
        </button>
        <button
          type="button"
          className="h-10 min-w-10 rounded-xl px-2 text-base hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          onClick={() => zoomBy(0.8)}
          aria-label="Zoom out"
        >
          −
        </button>
        <button
          type="button"
          className="h-10 rounded-xl px-3 text-sm hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
          onClick={() => fitTo(null)}
        >
          Fit
        </button>
      </div>
    </div>
    </>
  );
}
