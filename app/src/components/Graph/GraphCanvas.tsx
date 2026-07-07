import type { JSX } from "solid-js";
import { createEffect, createMemo, createSignal, onMount } from "solid-js";
import type { GraphView } from "../../api/types";
import type { LaidOutNode } from "../../lib/layout";
import { LOD_NODE_LABEL_MIN_SCALE, computeLayout } from "../../lib/layout";
import "./GraphCanvas.css";

export interface GraphCanvasProps {
  view: GraphView;
  folded: ReadonlySet<string>;
  selectedId: string | null;
  onSelect: (id: string | null) => void;
}

interface Camera {
  scale: number;
  offsetX: number;
  offsetY: number;
}

const NODE_RADIUS = 5;
const HIT_RADIUS = 10;

/** Deterministic, evenly-spaced hue per community index — not a design
 * token (canvas paints pixels, not DOM elements), but stable across
 * renders so a given concept group always reads as the same color. */
function communityColor(index: number, total: number): string {
  const hue = (index * 360) / Math.max(total, 1);
  return `hsl(${hue}, 62%, 55%)`;
}

/**
 * Canvas-rendered force/cluster layout of `view`, scoped to nodes visible
 * under `folded`. Zoom (wheel) + pan (drag) + click-to-select are the only
 * canvas-native interactions; folding itself is driven by `NodeTree`'s DOM
 * controls (canvas has no accessible per-pixel hit target, so the
 * fold/unfold AFFORDANCE lives in the DOM, while this canvas is the visual
 * result of that state).
 */
export function GraphCanvas(props: GraphCanvasProps): JSX.Element {
  let canvasRef: HTMLCanvasElement | undefined;
  let containerRef: HTMLDivElement | undefined;
  const [size, setSize] = createSignal({ width: 960, height: 640 });
  const [camera, setCamera] = createSignal<Camera>({
    scale: 1,
    offsetX: 0,
    offsetY: 0,
  });
  const [theme, setTheme] = createSignal({
    edge: "#bcbec2",
    text: "#16171a",
    muted: "#86888d",
    accent: "#2f6fed",
    // Canvas 2D's `font` property takes a concrete font-family list, not a
    // `var(...)` reference — resolved once from the token here rather than
    // embedded as a literal `var()` string in every `ctx.font` assignment.
    font: "sans-serif",
  });

  onMount(() => {
    if (containerRef) {
      const rect = containerRef.getBoundingClientRect();
      setSize({ width: rect.width || 960, height: rect.height || 640 });
    }
    if (canvasRef) {
      const style = getComputedStyle(canvasRef);
      setTheme({
        edge: style.getPropertyValue("--border-default").trim() || "#bcbec2",
        text: style.getPropertyValue("--text-primary").trim() || "#16171a",
        muted: style.getPropertyValue("--text-muted").trim() || "#86888d",
        accent: style.getPropertyValue("--bg-accent").trim() || "#2f6fed",
        font: style.getPropertyValue("--font-sans").trim() || "sans-serif",
      });
    }
  });

  const layout = createMemo(() => computeLayout(props.view, props.folded, size()));

  const renderedNodeCount = createMemo(() => layout().nodes.length);

  function worldToScreen(x: number, y: number, cam: Camera): [number, number] {
    return [x * cam.scale + cam.offsetX, y * cam.scale + cam.offsetY];
  }

  function screenToWorld(x: number, y: number, cam: Camera): [number, number] {
    return [(x - cam.offsetX) / cam.scale, (y - cam.offsetY) / cam.scale];
  }

  function draw(): void {
    const canvas = canvasRef;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const { width, height } = size();
    const cam = camera();
    const { nodes, links } = layout();
    const colors = theme();
    const communityTotal = props.view.communities.length;
    const nodeById = new Map(nodes.map((n) => [n.id, n]));

    ctx.clearRect(0, 0, width, height);

    // Community cluster halos, behind everything else.
    if (communityTotal > 0) {
      const byCommunity = new Map<number, LaidOutNode[]>();
      for (const n of nodes) {
        if (n.communityIndex === null) continue;
        const group = byCommunity.get(n.communityIndex) ?? [];
        group.push(n);
        byCommunity.set(n.communityIndex, group);
      }
      for (const [index, members] of byCommunity) {
        const cx = members.reduce((s, m) => s + m.x, 0) / members.length;
        const cy = members.reduce((s, m) => s + m.y, 0) / members.length;
        const radius =
          Math.max(...members.map((m) => Math.hypot(m.x - cx, m.y - cy)), 20) + 16;
        const [sx, sy] = worldToScreen(cx, cy, cam);
        ctx.beginPath();
        ctx.arc(sx, sy, radius * cam.scale, 0, Math.PI * 2);
        ctx.fillStyle = communityColor(index, communityTotal);
        ctx.globalAlpha = 0.12;
        ctx.fill();
        ctx.globalAlpha = 1;

        if (cam.scale < LOD_NODE_LABEL_MIN_SCALE) {
          const community = props.view.communities[index];
          ctx.fillStyle = colors.text;
          ctx.font = `600 13px ${colors.font}`;
          ctx.textAlign = "center";
          ctx.fillText(community?.slug ?? "", sx, sy);
        }
      }
    }

    // Non-containment edges.
    ctx.strokeStyle = colors.edge;
    ctx.lineWidth = 1;
    for (const link of links) {
      const from = nodeById.get(link.source);
      const to = nodeById.get(link.target);
      if (!from || !to) continue;
      const [x1, y1] = worldToScreen(from.x, from.y, cam);
      const [x2, y2] = worldToScreen(to.x, to.y, cam);
      ctx.beginPath();
      ctx.moveTo(x1, y1);
      ctx.lineTo(x2, y2);
      ctx.stroke();
    }

    // Nodes.
    const showLabels = cam.scale >= LOD_NODE_LABEL_MIN_SCALE;
    for (const node of nodes) {
      const [sx, sy] = worldToScreen(node.x, node.y, cam);
      const radius = (node.hasChildren ? NODE_RADIUS * 1.4 : NODE_RADIUS) * cam.scale;
      ctx.beginPath();
      ctx.arc(sx, sy, Math.max(radius, 1.5), 0, Math.PI * 2);
      ctx.fillStyle =
        node.communityIndex !== null
          ? communityColor(node.communityIndex, communityTotal)
          : colors.muted;
      ctx.fill();
      if (node.id === props.selectedId) {
        ctx.lineWidth = 2;
        ctx.strokeStyle = colors.accent;
        ctx.stroke();
      }
      if (showLabels) {
        ctx.fillStyle = colors.text;
        ctx.font = `12px ${colors.font}`;
        ctx.textAlign = "left";
        ctx.fillText(node.name, sx + radius + 3, sy + 4);
      }
    }
  }

  createEffect(draw);

  function handleWheel(e: WheelEvent): void {
    e.preventDefault();
    setCamera((cam) => {
      const factor = Math.exp(-e.deltaY * 0.001);
      const scale = Math.min(Math.max(cam.scale * factor, 0.1), 6);
      return { ...cam, scale };
    });
  }

  let dragging = false;
  let didDrag = false;
  let pointerDownX = 0;
  let pointerDownY = 0;
  let lastX = 0;
  let lastY = 0;

  function handlePointerDown(e: PointerEvent): void {
    dragging = true;
    didDrag = false;
    pointerDownX = e.clientX;
    pointerDownY = e.clientY;
    lastX = e.clientX;
    lastY = e.clientY;
  }

  function handlePointerMove(e: PointerEvent): void {
    if (!dragging) return;
    const dx = e.clientX - lastX;
    const dy = e.clientY - lastY;
    lastX = e.clientX;
    lastY = e.clientY;
    if (Math.hypot(e.clientX - pointerDownX, e.clientY - pointerDownY) > 3) {
      didDrag = true;
    }
    setCamera((cam) => ({ ...cam, offsetX: cam.offsetX + dx, offsetY: cam.offsetY + dy }));
  }

  function handlePointerUp(e: PointerEvent): void {
    dragging = false;
    if (didDrag) return;
    const canvas = canvasRef;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const [wx, wy] = screenToWorld(e.clientX - rect.left, e.clientY - rect.top, camera());
    let closest: { id: string; dist: number } | null = null;
    for (const node of layout().nodes) {
      const dist = Math.hypot(node.x - wx, node.y - wy);
      if (dist <= HIT_RADIUS / camera().scale && (!closest || dist < closest.dist)) {
        closest = { id: node.id, dist };
      }
    }
    props.onSelect(closest?.id ?? null);
  }

  return (
    <div
      ref={containerRef}
      class="hy-graph-canvas"
      data-testid="graph-canvas"
      data-rendered-node-count={renderedNodeCount()}
    >
      <canvas
        ref={canvasRef}
        width={size().width}
        height={size().height}
        onWheel={handleWheel}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
      />
    </div>
  );
}
