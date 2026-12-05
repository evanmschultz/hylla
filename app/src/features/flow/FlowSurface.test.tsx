// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { useState } from "react";
import {
  afterAll,
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { benchGraph } from "./benchGraph";
import { FlowSurface, type FlowSurfaceProps } from "./FlowSurface";
import { EDGE_DASH, keyStyles } from "./flowDraw";
import { blockLabelFor, fitCamera } from "./flowView";
import { EdgeRoute, levelLayout } from "./layout/levelLayout";

const here = path.dirname(fileURLToPath(import.meta.url));
/** The stylesheet without its comments, so only rules are matched. */
const flowCss = readFileSync(path.join(here, "flow.css"), "utf8").replace(
  /\/\*[\s\S]*?\*\//g,
  "",
);
const flowSurfaceSource = readFileSync(
  path.join(here, "FlowSurface.tsx"),
  "utf8",
);
const flowDrawSource = readFileSync(path.join(here, "flowDraw.ts"), "utf8");

/**
 * What a rule a pointer turns on may set: colour, and rings and strokes that
 * take no room, so nothing in or beside the box moves.
 */
const COLOUR_ONLY =
  /^(--[\w-]+|color|opacity|background(-color)?|border(-(top|right|bottom|left|block|inline)(-(start|end))?)?-color|outline(-(color|style|width|offset))?|box-shadow|fill(-opacity)?|stroke(-(opacity|width))?|text-decoration-color|caret-color|accent-color)$/;

/**
 * Each :hover rule in `css` that sits outside `@media (hover: hover)`, and
 * each :hover or [data-lit] rule (a resting pointer lights a chain) that sets
 * more than colour, as "<selector> outside" and "<selector> moves".
 */
function hoverRuleFaults(css: string): string[] {
  // The spans of every (hover: hover) block, found by its braces.
  const spans: [number, number][] = [];
  for (const m of css.matchAll(/@media\s*\(hover:\s*hover\)\s*\{/g)) {
    let depth = 1;
    let i = (m.index ?? 0) + m[0].length;
    for (; i < css.length && depth > 0; i += 1) {
      if (css[i] === "{") depth += 1;
      else if (css[i] === "}") depth -= 1;
    }
    spans.push([m.index ?? 0, i]);
  }
  const faults: string[] = [];
  for (const m of css.matchAll(/([^{}]*)\{([^{}]*)\}/g)) {
    const selector = m[1].trim();
    const hovers = selector.includes(":hover");
    if (!hovers && !selector.includes("[data-lit]")) continue;
    const at = m.index ?? 0;
    if (hovers && !spans.some(([from, to]) => at > from && at < to)) {
      faults.push(`${selector} outside`);
    }
    const props = m[2]
      .split(";")
      .map((d) => d.split(":")[0].trim())
      .filter((p) => p !== "");
    if (props.some((p) => !COLOUR_ONLY.test(p))) {
      faults.push(`${selector} moves`);
    }
  }
  return faults;
}

/** A view of 1200 by 800 px, so a small flow fits at zoom 1. */
class FixedResizeObserver {
  constructor(private readonly callback: ResizeObserverCallback) {}
  observe(target: Element) {
    this.callback(
      [
        {
          target,
          contentRect: { width: 1200, height: 800 },
        } as unknown as ResizeObserverEntry,
      ],
      this as unknown as ResizeObserver,
    );
  }
  unobserve() {}
  disconnect() {}
}

/** A view of the given size, for a surface narrower or wider than the default. */
const sizedObserver = (width: number, height: number) =>
  class {
    constructor(private readonly callback: ResizeObserverCallback) {}
    observe(target: Element) {
      this.callback(
        [
          {
            target,
            contentRect: { width, height },
          } as unknown as ResizeObserverEntry,
        ],
        this as unknown as ResizeObserver,
      );
    }
    unobserve() {}
    disconnect() {}
  };

/** Animation frames, run only when a test says so. */
const frames = new Map<number, FrameRequestCallback>();
let nextFrame = 1;
const runFrames = () =>
  act(() => {
    const due = [...frames.values()];
    frames.clear();
    for (const frame of due) frame(performance.now());
  });
const realGetContext = HTMLCanvasElement.prototype.getContext;

beforeAll(() => {
  vi.stubGlobal("ResizeObserver", FixedResizeObserver);
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => {
    const id = nextFrame;
    nextFrame += 1;
    frames.set(id, frame);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    frames.delete(id);
  });
  // jsdom draws nothing; the surface reads colours without a canvas.
  HTMLCanvasElement.prototype.getContext = (() => null) as never;
});

afterEach(() => {
  cleanup();
  frames.clear();
});

afterAll(() => {
  vi.unstubAllGlobals();
  HTMLCanvasElement.prototype.getContext = realGetContext;
});

function setup(
  overrides: Partial<FlowSurfaceProps> = {},
  size: { count: number; levels: number } = { count: 12, levels: 3 },
) {
  const bench = benchGraph(size.count, size.levels);
  const layout = levelLayout(bench.graph, { blockHeader: 24 });
  const calls = {
    onNodeClick: vi.fn(),
    onNodeDoubleClick: vi.fn(),
    onNodePin: vi.fn(),
    onNodeStep: vi.fn(),
    onUnpin: vi.fn(),
    onClearSelection: vi.fn(),
    onBackgroundClick: vi.fn(),
  };
  const view = render(
    <div style={{ width: 1200, height: 800 }}>
      <FlowSurface
        layout={layout}
        boxWidth={bench.width}
        boxHeight={bench.height}
        nodes={bench.nodes}
        edges={bench.edges}
        blockHeaders={Array.from(
          { length: layout.blockStart.length - 1 },
          (_, b) => `Chain ${b + 1}`,
        )}
        label="Board flow"
        {...calls}
        {...overrides}
      />
    </div>,
  );
  return { bench, layout, calls, view };
}

/** True when the segment p-q enters the box's interior, shrunk by eps (Liang-Barsky). */
function segmentEnters(
  p: [number, number],
  q: [number, number],
  b: { x0: number; y0: number; x1: number; y1: number },
  eps = 0.01,
): boolean {
  const [x0, y0, x1, y1] = [b.x0 + eps, b.y0 + eps, b.x1 - eps, b.y1 - eps];
  const dx = q[0] - p[0];
  const dy = q[1] - p[1];
  let lo = 0;
  let hi = 1;
  const clip = (den: number, num: number) => {
    if (den === 0) return num >= 0;
    const t = num / den;
    if (den < 0) {
      if (t > hi) return false;
      if (t > lo) lo = t;
    } else {
      if (t < lo) return false;
      if (t < hi) hi = t;
    }
    return true;
  };
  return (
    clip(-dx, p[0] - x0) &&
    clip(dx, x1 - p[0]) &&
    clip(-dy, p[1] - y0) &&
    clip(dy, y1 - p[1]) &&
    lo < hi
  );
}

/** The numbers of a path's commands, as [x, y] pairs. */
const pairs = (d: string) => {
  const n = d.match(/-?\d+(\.\d+)?/g)?.map(Number) ?? [];
  const out: [number, number][] = [];
  for (let i = 0; i < n.length; i += 2) out.push([n[i], n[i + 1]]);
  return out;
};

describe("FlowSurface", () => {
  it("draws every box as a button named by its title, and every edge as a path", () => {
    const { bench, layout, view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    expect(surface).toBeTruthy();
    const boxes = view.container.querySelectorAll("button.flow-box");
    expect(boxes).toHaveLength(bench.nodes.length);
    expect(
      screen.getAllByRole("button", { name: bench.nodes[0].title }).length,
    ).toBeGreaterThan(0);
    const drawn = layout.route.filter((r) => r !== EdgeRoute.dropped).length;
    expect(
      view.container.querySelectorAll("path.flow-line:not(.flow-trunk)"),
    ).toHaveLength(drawn);
  });

  it("draws every line, on the page and on the canvas, through the engine's one function", () => {
    // traceRun holds the bend, elbow and corner rule; the surface has none of its own.
    const sources = flowSurfaceSource + flowDrawSource;
    expect(sources.match(/traceRun\(/g)).toHaveLength(2);
    expect(sources).not.toMatch(/QUARTER|steepStep|bendControls/);
    const { layout, view } = setup();
    // A routed wait edge's path turns its corners with curves.
    const k = layout.route.indexOf(EdgeRoute.wait);
    expect(k).toBeGreaterThanOrEqual(0);
    const wait = view.container.querySelectorAll("path.flow-line--wait")[0];
    const d = wait?.getAttribute("d") ?? "";
    expect(d).toMatch(/^M/);
    expect(d).toMatch(/C/);
    const [first] = pairs(d);
    expect(first).toEqual([
      Math.round(layout.points[2 * layout.pointStart[k]] * 10) / 10,
      Math.round(layout.points[2 * layout.pointStart[k] + 1] * 10) / 10,
    ]);
  });

  it("says on a line how many links it stands for, named with its two boxes, and nothing on a line of one", () => {
    const bench = benchGraph(12, 3);
    const laid = levelLayout(bench.graph, { blockHeader: 24 });
    const k = laid.route.indexOf(EdgeRoute.routed);
    const one = laid.route.indexOf(EdgeRoute.routed, k + 1);
    expect(one).toBeGreaterThan(k);
    const edges = bench.edges.map((e, j) =>
      j === k ? { ...e, count: 3 } : j === one ? { ...e, count: 1 } : e,
    );
    const { view } = setup({
      edges,
      edgeEnds: { upper: bench.graph.upper, lower: bench.graph.lower },
    });
    const upper = bench.nodes[bench.graph.upper[k]].title;
    const lower = bench.nodes[bench.graph.lower[k]].title;
    const label = screen.getByRole("img", {
      name: `3 links between ${upper} and ${lower}`,
    });
    expect(label.textContent).toBe("3 links");
    expect(view.container.querySelectorAll(".flow-edge-count")).toHaveLength(1);
    // It sits on the line, within the box its points span.
    const xs: number[] = [];
    const ys: number[] = [];
    for (let p = laid.pointStart[k]; p < laid.pointStart[k + 1]; p += 1) {
      xs.push(laid.points[2 * p]);
      ys.push(laid.points[2 * p + 1]);
    }
    const left = Number.parseFloat(label.style.left);
    const top = Number.parseFloat(label.style.top);
    expect(left).toBeGreaterThanOrEqual(Math.min(...xs));
    expect(left).toBeLessThanOrEqual(Math.max(...xs));
    expect(top).toBeGreaterThanOrEqual(Math.min(...ys));
    expect(top).toBeLessThanOrEqual(Math.max(...ys));
  });

  it("draws a wait edge dashed, in its own class", () => {
    const { bench, view } = setup();
    const waits = bench.edges.filter((e) => e.kind === "wait").length;
    expect(waits).toBeGreaterThan(0);
    expect(
      view.container.querySelectorAll("path.flow-line--wait"),
    ).toHaveLength(waits);
    for (const path of view.container.querySelectorAll(
      "path.flow-line--wait:not(.flow-line--straight)",
    )) {
      expect(path.getAttribute("stroke-dasharray")).toBe(
        EDGE_DASH.wait.join(" "),
      );
    }
    // The dashes come from one table, the canvas's too: no rule restates them.
    expect(flowCss).not.toMatch(/\.flow-line[^{]*\{[^}]*stroke-dasharray/);
  });

  it("puts boxes in the tab order level by level", () => {
    const { layout, view } = setup();
    const order = [...view.container.querySelectorAll("button.flow-box")].map(
      (b) => Number(b.getAttribute("data-flow-node")),
    );
    for (let j = 1; j < order.length; j += 1) {
      expect(layout.level[order[j - 1]]).toBeLessThanOrEqual(
        layout.level[order[j]],
      );
    }
  });

  it("calls back on a click, a double click and a background click", () => {
    const { bench, calls } = setup();
    const box = screen.getAllByRole("button", {
      name: bench.nodes[3].title,
    })[0];
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    fireEvent.click(box);
    expect(calls.onNodeClick).toHaveBeenCalledWith(id);
    fireEvent.doubleClick(box);
    expect(calls.onNodeDoubleClick).toHaveBeenCalledWith(id);
    fireEvent.click(screen.getByRole("region", { name: "Board flow" }));
    expect(calls.onBackgroundClick).toHaveBeenCalledTimes(1);
    expect(calls.onNodeClick).toHaveBeenCalledTimes(1);
  });

  it("drops the click that ends a drag", () => {
    const { bench, calls } = setup();
    const box = screen.getAllByRole("button", {
      name: bench.nodes[0].title,
    })[0];
    fireEvent.pointerDown(box, {
      pointerId: 1,
      button: 0,
      clientX: 10,
      clientY: 10,
      pointerType: "mouse",
    });
    fireEvent.pointerMove(box, {
      pointerId: 1,
      clientX: 60,
      clientY: 40,
      pointerType: "mouse",
    });
    fireEvent.pointerUp(box, { pointerId: 1, pointerType: "mouse" });
    fireEvent.click(box, { detail: 1 });
    expect(calls.onNodeClick).not.toHaveBeenCalled();
  });

  it("drops no key press after a touch pan, which ends with no click", () => {
    const { bench, calls } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const touch = { pointerType: "touch", pointerId: 1 };
    fireEvent.pointerDown(surface, { ...touch, clientX: 10, clientY: 10 });
    fireEvent.pointerMove(surface, { ...touch, clientX: 80, clientY: 40 });
    fireEvent.pointerUp(surface, touch);
    const box = screen.getAllByRole("button", {
      name: bench.nodes[1].title,
    })[0];
    // Space on a button clicks it with no pointer: detail 0.
    fireEvent.click(box, { detail: 0 });
    expect(calls.onNodeClick).toHaveBeenCalledTimes(1);
  });

  it("selects on the first click of a double click and opens on the double click, nothing more", () => {
    const { bench, calls } = setup();
    const box = screen.getAllByRole("button", {
      name: bench.nodes[3].title,
    })[0];
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    fireEvent.click(box, { detail: 1 });
    fireEvent.click(box, { detail: 2 });
    fireEvent.doubleClick(box, { detail: 2 });
    expect(calls.onNodeClick).toHaveBeenCalledTimes(1);
    expect(calls.onNodeClick).toHaveBeenCalledWith(id);
    expect(calls.onNodeDoubleClick).toHaveBeenCalledTimes(1);
    expect(calls.onNodeDoubleClick).toHaveBeenCalledWith(id);
    expect(calls.onBackgroundClick).not.toHaveBeenCalled();
  });

  it("marks lit, dimmed, selected and pinned boxes from its props", () => {
    const { bench, view } = setup({
      lit: new Set(["n0", "n4"]),
      dimmed: true,
      selected: "n0",
      pinned: "n4",
    });
    const box = (id: string) =>
      view.container.querySelector(
        `[data-flow-node="${bench.nodes.findIndex((n) => n.id === id)}"]`,
      );
    expect(box("n0")?.hasAttribute("data-lit")).toBe(true);
    expect(box("n0")?.hasAttribute("data-selected")).toBe(true);
    expect(box("n4")?.hasAttribute("data-pinned")).toBe(true);
    expect(box("n1")?.hasAttribute("data-dim")).toBe(true);
    expect(box("n1")?.hasAttribute("data-lit")).toBe(false);
  });

  it("reads its own css and source", () => {
    expect(flowCss).toMatch(/\.flow-box\s*\{/);
    expect(flowSurfaceSource).toMatch(/export function FlowSurface/);
  });

  it("has no title tooltip anywhere", () => {
    const { view } = setup();
    for (const el of view.container.querySelectorAll("*")) {
      expect(el.hasAttribute("title")).toBe(false);
      expect(el.querySelector(":scope > title")).toBeNull();
    }
  });

  it("moves nothing on hover in its css: a :hover or lit rule only colours, a :hover rule under (hover: hover)", () => {
    const cases: [string, string, string[]][] = [
      ["none", ".a { color: red; }", []],
      [
        "colour under the query",
        "@media (hover: hover) { .a:hover { color: x; outline: 1px solid y; } }",
        [],
      ],
      ["outside the query", ".a:hover { color: x; }", [".a:hover outside"]],
      [
        "a size under the query",
        "@media (hover: hover) { .a:hover { width: 2rem; } }",
        [".a:hover moves"],
      ],
      [
        "motion",
        "@media (hover: hover) { .a:hover { transition: color 1s; } }",
        [".a:hover moves"],
      ],
      [
        "a place outside the query",
        ".a:hover { top: 1px; }",
        [".a:hover outside", ".a:hover moves"],
      ],
      [
        "a weight under the query",
        "@media (hover: hover) { .a:hover { font-weight: 600; } }",
        [".a:hover moves"],
      ],
      ["a lit colour", ".a[data-lit] { border-color: x; box-shadow: y; }", []],
      [
        "a lit border width",
        ".a[data-lit] { border: 2px solid x; }",
        [".a[data-lit] moves"],
      ],
    ];
    for (const [name, css, found] of cases) {
      expect(hoverRuleFaults(css), name).toEqual(found);
    }
    expect(hoverRuleFaults(flowCss)).toEqual([]);
  });

  it("jumps: no transition or animation, so reduced motion has nothing to stop", () => {
    const { view } = setup();
    for (const el of view.container.querySelectorAll<HTMLElement>("*")) {
      expect(el.style.transition).toBe("");
      expect(el.style.animation).toBe("");
    }
    expect(flowCss).not.toMatch(
      /(transition|animation)(-[a-z-]+)?\s*:|@keyframes/,
    );
    // An animation frame only gathers a pan's events into one draw.
    expect(flowSurfaceSource).not.toMatch(/transition|animate\(/);
  });

  it("takes every colour from the theme: no colour literal in its css or tsx", () => {
    const literal =
      /#[0-9a-fA-F]{3,8}\b|\b(rgba?|hsla?|oklch|oklab|lab|lch|hwb)\(/;
    expect(flowCss).not.toMatch(literal);
    expect(flowSurfaceSource).not.toMatch(literal);
    const named =
      /(fill|stroke|color|background)\s*:\s*(red|blue|green|yellow|black|white|gr[ae]y)\b/;
    expect(flowCss).not.toMatch(named);
  });

  it("pans by Shift and an arrow key, zooms by plus and minus, and says both keys", () => {
    const { view, calls } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "";
    const before = world();
    fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
    expect(world()).not.toBe(before);
    const panned = world();
    fireEvent.keyDown(surface, { key: "+" });
    expect(world()).not.toBe(panned);
    fireEvent.keyDown(surface, { key: "0" });
    expect(world()).toBe(before);
    expect(calls.onNodeStep).not.toHaveBeenCalled();
    const help =
      document.getElementById(surface.getAttribute("aria-describedby") ?? "")
        ?.textContent ?? "";
    expect(help).toMatch(/Shift with an arrow key pans/);
    expect(help).toMatch(/Left and right arrows step/);
  });

  it("leaves a key with Ctrl, Alt or Meta to the app", () => {
    const { view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "";
    const before = world();
    for (const mod of ["ctrlKey", "altKey", "metaKey"]) {
      for (const key of ["0", "-", "+", "ArrowLeft", "Home"]) {
        const taken = !fireEvent.keyDown(surface, { key, [mod]: true });
        expect(taken).toBe(false);
      }
    }
    expect(world()).toBe(before);
  });
  it("clips its overflow, so a box that has the keys past the edge never scrolls it", async () => {
    const rule = /\.flow-surface\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(rule).toMatch(/overflow:\s*clip/);
    expect(rule).not.toMatch(/overflow:\s*(hidden|auto|scroll)/);
    const { view } = setup({}, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    act(() => box.focus());
    const node = box.getAttribute("data-flow-node");
    // Far enough that the box is past the rendered window.
    for (let i = 0; i < 60; i += 1)
      fireEvent.keyDown(surface, { key: "ArrowRight", shiftKey: true });
    for (let i = 0; i < 60; i += 1)
      fireEvent.keyDown(surface, { key: "ArrowDown", shiftKey: true });
    const kept = view.container.querySelector(`[data-flow-node="${node}"]`);
    expect(kept).not.toBeNull();
    expect(surface.scrollLeft).toBe(0);
    expect(surface.scrollTop).toBe(0);
    // Once the keys leave the surface, to nothing, the box is no longer kept.
    await act(async () => box.blur());
    expect(document.activeElement).toBe(document.body);
    fireEvent.keyDown(surface, { key: "ArrowRight", shiftKey: true });
    expect(
      view.container.querySelector(`[data-flow-node="${node}"]`),
    ).toBeNull();
  });

  it("renders only what is near the view, and switches to the canvas when the flow is fitted", () => {
    const { bench, layout, view } = setup({}, { count: 3000, levels: 30 });
    const shown = () =>
      [...view.container.querySelectorAll("button.flow-box")].map((b) =>
        Number(b.getAttribute("data-flow-node")),
      );
    const near = shown();
    expect(near.length).toBeGreaterThan(0);
    expect(near.length).toBeLessThan(bench.nodes.length);
    const lastLevel = layout.levels - 1;
    expect(near.some((i) => layout.level[i] === lastLevel)).toBe(false);
    expect(view.container.querySelector("canvas.flow-overview")).toBeNull();
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "0" });
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    expect(view.container.querySelectorAll("button.flow-box")).toHaveLength(0);
  });

  it("keeps the keys on the surface when the canvas takes over, and gives them back to the box", () => {
    const { view } = setup({}, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const node = box.getAttribute("data-flow-node");
    act(() => box.focus());
    fireEvent.keyDown(box, { key: "0" });
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    expect(document.activeElement).toBe(surface);
    // The keys still work: Home goes back to the start, where the box is.
    fireEvent.keyDown(surface, { key: "Home" });
    expect(view.container.querySelector("canvas.flow-overview")).toBeNull();
    expect(document.activeElement?.getAttribute("data-flow-node")).toBe(node);
  });

  it("gives the keys to no box of a new layout that comes as the boxes return", () => {
    const { view, calls } = setup({}, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const node = Number(box.getAttribute("data-flow-node"));
    act(() => box.focus());
    fireEvent.keyDown(box, { key: "0" });
    expect(document.activeElement).toBe(surface);
    // Boxes big enough to read even at the old layout's fitted zoom: the
    // boxes come back in the same commit as the new layout.
    const count = node + 3;
    const nodes = Array.from({ length: count }, (_, i) => ({
      id: `big${i}`,
      title: `Big ${i}`,
    }));
    const layout = levelLayout(
      nodes.map((n) => ({ id: n.id, width: 4000, height: 1200 })),
      [],
    );
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          layout={layout}
          boxWidth={new Float64Array(count).fill(4000)}
          boxHeight={new Float64Array(count).fill(1200)}
          nodes={nodes}
          edges={[]}
          label="Board flow"
          {...calls}
        />
      </div>,
    );
    expect(view.container.querySelector("canvas.flow-overview")).toBeNull();
    // The old box's number names another box now: the surface keeps the keys.
    expect(document.activeElement).toBe(surface);
  });

  it("gives the keys back to the box when the canvas takes over, though the box is blurred as it leaves", async () => {
    // jsdom blurs nothing when an element leaves the page; WebKit may, with
    // no target. This fires that blur by hand as the box leaves, so it checks
    // the surface's answer to it. Whether WebKit fires it is not proven here.
    const { view } = setup({}, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const node = box.getAttribute("data-flow-node");
    act(() => box.focus());
    await act(async () => {
      fireEvent.blur(box, { relatedTarget: null });
      fireEvent.keyDown(box, { key: "0" });
    });
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    expect(document.activeElement).toBe(surface);
    fireEvent.keyDown(surface, { key: "Home" });
    expect(document.activeElement?.getAttribute("data-flow-node")).toBe(node);
  });

  it("reads the canvas's colours once per theme and size, not on every frame", () => {
    setup({}, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "0" });
    runFrames();
    const read = vi.spyOn(window, "getComputedStyle");
    try {
      for (let i = 0; i < 5; i += 1) {
        fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
        runFrames();
      }
      expect(read).not.toHaveBeenCalled();
    } finally {
      read.mockRestore();
    }
  });

  it("draws a changed primary colour and a changed root font size on the next frame", async () => {
    // The canvas's own context records each ring it strokes.
    const strokes: { color: unknown; width: number }[] = [];
    const ctx = {
      strokeStyle: "" as unknown,
      fillStyle: "" as unknown,
      globalAlpha: 1,
      lineWidth: 1,
      setTransform() {},
      clearRect() {},
      beginPath() {},
      rect() {},
      fill() {},
      setLineDash() {},
      moveTo() {},
      lineTo() {},
      bezierCurveTo() {},
      stroke() {
        strokes.push({ color: ctx.strokeStyle, width: ctx.lineWidth });
      },
    };
    HTMLCanvasElement.prototype.getContext = function (
      this: HTMLCanvasElement,
    ) {
      return this.classList.contains("flow-overview") ? ctx : null;
    } as never;
    const root = document.documentElement;
    root.style.setProperty("--background", "rgb(255, 255, 255)");
    root.style.setProperty("--primary", "rgb(20, 40, 200)");
    root.style.fontSize = "16px";
    try {
      setup({ selected: "n5", pinned: "n7" }, { count: 3000, levels: 30 });
      const surface = screen.getByRole("region", { name: "Board flow" });
      fireEvent.keyDown(surface, { key: "0" });
      runFrames();
      /** The pinned box's outer ring in the last frame: the last stroke. */
      const outer = () => strokes[strokes.length - 1];
      const before = outer();
      // The theme's primary, already 3:1 from the white canvas, unchanged.
      expect(before.color).toBe("#1428c8");
      await act(async () => {
        root.style.setProperty("--primary", "rgb(200, 30, 30)");
      });
      fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
      runFrames();
      expect(outer().color).toBe("#c81e1e");
      expect(outer().width).toBeCloseTo(before.width, 9);
      await act(async () => {
        root.style.fontSize = "32px";
      });
      fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
      runFrames();
      // A ring is an eighth of a rem: twice the rem, twice the ring.
      expect(outer().width).toBeCloseTo(2 * before.width, 9);
    } finally {
      root.style.removeProperty("--background");
      root.style.removeProperty("--primary");
      root.style.fontSize = "";
      HTMLCanvasElement.prototype.getContext = (() => null) as never;
    }
  });

  it("draws the canvas again when the screen's pixel ratio changes, and stops listening when it closes", () => {
    const listeners = new Map<string, Set<() => void>>();
    const queries: string[] = [];
    vi.stubGlobal("matchMedia", (query: string) => {
      queries.push(query);
      const set = listeners.get(query) ?? new Set();
      listeners.set(query, set);
      return {
        matches: false,
        media: query,
        addEventListener: (_: string, f: () => void) => set.add(f),
        removeEventListener: (_: string, f: () => void) => set.delete(f),
      };
    });
    const ratio = window.devicePixelRatio;
    try {
      const { view } = setup({}, { count: 3000, levels: 30 });
      const surface = screen.getByRole("region", { name: "Board flow" });
      fireEvent.keyDown(surface, { key: "0" });
      runFrames();
      expect(frames.size).toBe(0);
      const first = `(resolution: ${ratio || 1}dppx)`;
      expect(listeners.get(first)?.size).toBe(1);
      Object.defineProperty(window, "devicePixelRatio", {
        value: 2,
        configurable: true,
      });
      act(() => {
        for (const f of [...(listeners.get(first) ?? [])]) f();
      });
      expect(frames.size).toBe(1);
      expect(listeners.get(first)?.size).toBe(0);
      expect(listeners.get("(resolution: 2dppx)")?.size).toBe(1);
      view.unmount();
      expect(listeners.get("(resolution: 2dppx)")?.size).toBe(0);
    } finally {
      Object.defineProperty(window, "devicePixelRatio", {
        value: ratio,
        configurable: true,
      });
      vi.stubGlobal("matchMedia", undefined);
    }
  });

  it("moves the camera once a frame, however many wheel events come", () => {
    const { view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "";
    const before = world();
    for (let i = 0; i < 5; i += 1) {
      fireEvent.wheel(surface, { deltaX: 0, deltaY: 10, deltaMode: 0 });
    }
    expect(world()).toBe(before);
    expect(frames.size).toBe(1);
    runFrames();
    const y = (t: string) =>
      Number(/translate\([^,]+,\s*(-?[\d.]+)px\)/.exec(t)?.[1]);
    expect(y(world())).toBeCloseTo(y(before) - 50, 5);
  });

  it("pans a page for a wheel that counts in pages", () => {
    const { view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    Object.defineProperty(surface, "clientHeight", { value: 800 });
    const y = () =>
      Number(
        /translate\([^,]+,\s*(-?[\d.]+)px\)/.exec(
          view.container.querySelector<HTMLElement>(".flow-world")?.style
            .transform ?? "",
        )?.[1],
      );
    const before = y();
    fireEvent.wheel(surface, { deltaX: 0, deltaY: 1, deltaMode: 2 });
    runFrames();
    expect(y()).toBeCloseTo(before - 800, 5);
  });

  it("pans on from the pinch when one finger lifts and the other moves", () => {
    const { view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const cam = () => {
      const t =
        view.container.querySelector<HTMLElement>(".flow-world")?.style
          .transform ?? "";
      const m =
        /translate\((-?[\d.]+)px,\s*(-?[\d.]+)px\) scale\((-?[\d.]+)\)/.exec(t);
      return { x: Number(m?.[1]), y: Number(m?.[2]), k: Number(m?.[3]) };
    };
    const touch = { pointerType: "touch" };
    fireEvent.pointerDown(surface, {
      ...touch,
      pointerId: 1,
      clientX: 100,
      clientY: 100,
    });
    fireEvent.pointerDown(surface, {
      ...touch,
      pointerId: 2,
      clientX: 200,
      clientY: 100,
    });
    fireEvent.pointerMove(surface, {
      ...touch,
      pointerId: 2,
      clientX: 250,
      clientY: 100,
    });
    runFrames();
    const pinched = cam();
    fireEvent.pointerUp(surface, { ...touch, pointerId: 2 });
    fireEvent.pointerMove(surface, {
      ...touch,
      pointerId: 1,
      clientX: 110,
      clientY: 100,
    });
    runFrames();
    const after = cam();
    expect(after.k).toBeCloseTo(pinched.k, 5);
    expect(after.x).toBeCloseTo(pinched.x + 10, 5);
    expect(after.y).toBeCloseTo(pinched.y, 5);
  });

  it("opens a box on Enter, as a double click does", () => {
    const { bench, calls } = setup();
    const box = screen.getAllByRole("button", {
      name: bench.nodes[2].title,
    })[0];
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    fireEvent.keyDown(box, { key: "Enter" });
    expect(calls.onNodeDoubleClick).toHaveBeenCalledWith(id);
    expect(calls.onNodeClick).not.toHaveBeenCalled();
  });

  it("sends Enter to onNodeEnter when a view gives one, and a double click still to onNodeDoubleClick", () => {
    const onNodeEnter = vi.fn();
    const { bench, calls } = setup({ onNodeEnter });
    const box = screen.getAllByRole("button", {
      name: bench.nodes[2].title,
    })[0];
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    fireEvent.keyDown(box, { key: "Enter" });
    expect(onNodeEnter).toHaveBeenCalledWith(id);
    expect(calls.onNodeDoubleClick).not.toHaveBeenCalled();
    fireEvent.doubleClick(box);
    expect(calls.onNodeDoubleClick).toHaveBeenCalledWith(id);
    expect(onNodeEnter).toHaveBeenCalledTimes(1);
  });

  it("pins the box that has the keys on P, else the selected box, and leaves P with a chord", () => {
    const { bench, calls } = setup({ selected: "n2" });
    const box = screen.getAllByRole("button", {
      name: bench.nodes[3].title,
    })[0];
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    fireEvent.keyDown(box, { key: "p" });
    expect(calls.onNodePin).toHaveBeenLastCalledWith(id);
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "P" });
    expect(calls.onNodePin).toHaveBeenLastCalledWith("n2");
    expect(fireEvent.keyDown(surface, { key: "p", metaKey: true })).toBe(true);
    expect(calls.onNodePin).toHaveBeenCalledTimes(2);
    expect(calls.onNodeClick).not.toHaveBeenCalled();
  });

  it("pins nothing on P with no box that has the keys and none selected", () => {
    const { calls } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    expect(fireEvent.keyDown(surface, { key: "p" })).toBe(true);
    expect(calls.onNodePin).not.toHaveBeenCalled();
  });

  it("pins the parked box on P while the view is zoomed out, not the selected one", () => {
    const { bench, view, calls } = setup(
      { selected: "n2" },
      { count: 3000, levels: 30 },
    );
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    expect(id).not.toBe("n2");
    act(() => box.focus());
    fireEvent.keyDown(box, { key: "0" });
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    expect(document.activeElement).toBe(surface);
    fireEvent.keyDown(surface, { key: "p" });
    expect(calls.onNodePin).toHaveBeenCalledTimes(1);
    expect(calls.onNodePin).toHaveBeenLastCalledWith(id);
  });

  it("pins the box clicked on the canvas on P, not the box parked before the click", () => {
    const { bench, layout, view, calls } = setup(
      { selected: "n2" },
      { count: 3000, levels: 30 },
    );
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const a = Number(box.getAttribute("data-flow-node"));
    act(() => box.focus());
    fireEvent.keyDown(box, { key: "0" });
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    expect(document.activeElement).toBe(surface);
    // A box far from the parked one, clicked at its centre on the canvas.
    const b = bench.nodes.length - 1;
    expect(b).not.toBe(a);
    const cam = fitCamera(layout.width, layout.height, 1200, 800, 32);
    fireEvent.click(surface, {
      detail: 1,
      clientX: cam.x + (layout.x[b] + bench.width[b] / 2) * cam.k,
      clientY: cam.y + (layout.y[b] + bench.height[b] / 2) * cam.k,
    });
    expect(calls.onNodeClick).toHaveBeenLastCalledWith(bench.nodes[b].id);
    // The page selects what was clicked.
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          layout={layout}
          boxWidth={bench.width}
          boxHeight={bench.height}
          nodes={bench.nodes}
          edges={bench.edges}
          blockHeaders={[]}
          label="Board flow"
          {...calls}
          selected={bench.nodes[b].id}
        />
      </div>,
    );
    fireEvent.keyDown(surface, { key: "p" });
    expect(calls.onNodePin).toHaveBeenCalledTimes(1);
    expect(calls.onNodePin).toHaveBeenLastCalledWith(bench.nodes[b].id);
    fireEvent.keyDown(surface, { key: "Enter" });
    expect(calls.onNodeDoubleClick).toHaveBeenLastCalledWith(bench.nodes[b].id);
  });

  it("parks no box again after a click on the canvas chose another: zoom in and out keeps the clicked one", () => {
    const { bench, layout, view, calls } = setup(
      { selected: "n2" },
      { count: 3000, levels: 30 },
    );
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const a = Number(box.getAttribute("data-flow-node"));
    act(() => box.focus());
    fireEvent.keyDown(box, { key: "0" });
    const canvas = () => view.container.querySelector("canvas.flow-overview");
    expect(canvas()).not.toBeNull();
    const b = bench.nodes.length - 1;
    expect(b).not.toBe(a);
    const cam = fitCamera(layout.width, layout.height, 1200, 800, 32);
    fireEvent.click(surface, {
      detail: 1,
      clientX: cam.x + (layout.x[b] + bench.width[b] / 2) * cam.k,
      clientY: cam.y + (layout.y[b] + bench.height[b] / 2) * cam.k,
    });
    expect(calls.onNodeClick).toHaveBeenLastCalledWith(bench.nodes[b].id);
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          layout={layout}
          boxWidth={bench.width}
          boxHeight={bench.height}
          nodes={bench.nodes}
          edges={bench.edges}
          blockHeaders={[]}
          label="Board flow"
          {...calls}
          selected={bench.nodes[b].id}
        />
      </div>,
    );
    // Zoom in until the boxes come back, then out to the canvas again.
    for (let i = 0; i < 40 && canvas() !== null; i++) {
      fireEvent.keyDown(surface, { key: "+" });
    }
    expect(canvas()).toBeNull();
    fireEvent.keyDown(surface, { key: "0" });
    expect(canvas()).not.toBeNull();
    fireEvent.keyDown(surface, { key: "p" });
    expect(calls.onNodePin).toHaveBeenLastCalledWith(bench.nodes[b].id);
    fireEvent.keyDown(surface, { key: "Enter" });
    expect(calls.onNodeDoubleClick).toHaveBeenLastCalledWith(bench.nodes[b].id);
  });

  it("opens and pins the parked box on Enter and P while zoomed out, and ignores one parked in an older layout", () => {
    const { bench, layout, view, calls } = setup(
      { selected: "n2" },
      { count: 3000, levels: 30 },
    );
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = view.container.querySelector<HTMLElement>("button.flow-box");
    if (box === null) throw new Error("no box");
    const id = bench.nodes[Number(box.getAttribute("data-flow-node"))].id;
    expect(id).not.toBe("n2");
    act(() => box.focus());
    fireEvent.keyDown(box, { key: "0" });
    expect(document.activeElement).toBe(surface);
    fireEvent.keyDown(surface, { key: "Enter" });
    expect(calls.onNodeDoubleClick).toHaveBeenLastCalledWith(id);
    // A new layout comes while the canvas shows: its boxes are only marks at
    // its home, so the canvas stays, and the box parked names the old layout.
    const next = levelLayout(bench.graph, { blockHeader: 24 });
    const marks = Array.from(bench.height, () => 4);
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          layout={next}
          boxWidth={bench.width}
          boxHeight={marks}
          nodes={bench.nodes}
          edges={bench.edges}
          blockHeaders={[]}
          label="Board flow"
          {...calls}
          selected="n2"
        />
      </div>,
    );
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    expect(document.activeElement).toBe(surface);
    fireEvent.keyDown(surface, { key: "p" });
    expect(calls.onNodePin).toHaveBeenLastCalledWith("n2");
    fireEvent.keyDown(surface, { key: "Enter" });
    expect(calls.onNodeDoubleClick).toHaveBeenLastCalledWith("n2");
    expect(layout).not.toBe(next);
  });

  it("opens the selected box on Enter when no box has the keys, and nothing with none selected", () => {
    const { calls } = setup({ selected: "n2" });
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "Enter" });
    expect(calls.onNodeDoubleClick).toHaveBeenLastCalledWith("n2");
    cleanup();
    const none = setup();
    const bare = screen.getByRole("region", { name: "Board flow" });
    expect(fireEvent.keyDown(bare, { key: "Enter" })).toBe(true);
    expect(none.calls.onNodeDoubleClick).not.toHaveBeenCalled();
  });

  it("pins once for a held P: a repeated keydown does nothing", () => {
    const { bench, calls } = setup({ selected: "n2" });
    const box = screen.getAllByRole("button", {
      name: bench.nodes[3].title,
    })[0];
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(box, { key: "p" });
    expect(calls.onNodePin).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(box, { key: "p", repeat: true });
    fireEvent.keyDown(surface, { key: "P", repeat: true });
    expect(calls.onNodePin).toHaveBeenCalledTimes(1);
  });

  it("tells a screen reader which box is selected and which is pinned, with no toggle state", () => {
    const { bench, view } = setup({ selected: "n0", pinned: "n4" });
    const box = (id: string) =>
      view.container.querySelector(
        `[data-flow-node="${bench.nodes.findIndex((n) => n.id === id)}"]`,
      );
    const title = (id: string) => bench.nodes.find((n) => n.id === id)?.title;
    // A press selects; it toggles nothing, so no box has a pressed state.
    expect(view.container.querySelectorAll("[aria-pressed]")).toHaveLength(0);
    // Unselected: its title alone, nothing current.
    expect(box("n1")?.hasAttribute("aria-current")).toBe(false);
    expect(box("n1")?.getAttribute("aria-label")).toBe(title("n1"));
    // Selected: the current box, and said so.
    expect(box("n0")?.getAttribute("aria-current")).toBe("true");
    expect(box("n0")?.getAttribute("aria-label")).toBe(
      `${title("n0")}, selected`,
    );
    // Pinned: said in its name; not current unless it is also selected.
    expect(box("n4")?.hasAttribute("aria-current")).toBe(false);
    expect(box("n4")?.getAttribute("aria-label")).toBe(
      `${title("n4")}, pinned`,
    );
    cleanup();
    const both = setup({ selected: "n4", pinned: "n4" });
    const n4 = both.view.container.querySelector(
      `[data-flow-node="${bench.nodes.findIndex((n) => n.id === "n4")}"]`,
    );
    expect(n4?.getAttribute("aria-label")).toBe(
      `${title("n4")}, selected, pinned`,
    );
    expect(n4?.hasAttribute("aria-pressed")).toBe(false);
    expect(n4?.getAttribute("aria-current")).toBe("true");
  });

  it("says how many edges it drew straight or could not draw, once, in a status", () => {
    const bench = benchGraph(12, 3);
    const base = levelLayout(bench.graph, { blockHeader: 24 });
    const route = base.route.slice();
    const k = route.indexOf(EdgeRoute.routed);
    route[k] = EdgeRoute.unrouted;
    const layout = {
      ...base,
      route,
      unrouted: 2,
      waitsDirect: 1,
      droppedEdges: Int32Array.of(5),
    };
    const { view } = setup({ layout });
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("3 edges drawn straight; 1 not drawn");
    const straight = view.container.querySelectorAll(
      "path.flow-line--straight",
    );
    expect(straight).toHaveLength(1);
    // Drawn as it is counted: straight lines through its points, no curve.
    const r = (v: number) => Math.round(v * 10) / 10;
    const pts: string[] = [];
    for (let p = layout.pointStart[k]; p < layout.pointStart[k + 1]; p += 1) {
      pts.push(`${r(layout.points[2 * p])} ${r(layout.points[2 * p + 1])}`);
    }
    expect(straight[0].getAttribute("d")).toBe(`M${pts.join("L")}`);
    // A pan changes nothing in it, so it is not read out again.
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true });
    expect(screen.getByRole("status")).toBe(status);
    expect(status.textContent).toBe("3 edges drawn straight; 1 not drawn");
  });

  it("cuts a long header label where the layout keeps wait edges off it, so none crosses its words", () => {
    const bench = benchGraph(120, 3, { blocks: 4, waitEvery: 2 });
    const title = "Where a project lives, and which file on the disk holds it";
    expect(Array.from(title)).toHaveLength(58);
    const headers = Array.from({ length: 64 }, (_, b) => `${title} ${b}`);
    const blockLabel = blockLabelFor(headers, 16);
    const layout = levelLayout(bench.graph, { blockHeader: 28, blockLabel });
    expect(layout.blockLabel).toBe(blockLabel);
    const { view } = setup({
      layout,
      boxWidth: bench.width,
      boxHeight: bench.height,
      nodes: bench.nodes,
      edges: bench.edges,
      blockHeaders: headers,
    });
    // Zoomed out as far as header words are drawn, so every header is.
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "Home" });
    fireEvent.keyDown(surface, { key: "-" });
    const drawn = [
      ...view.container.querySelectorAll<HTMLElement>(".flow-block-header"),
    ];
    expect(drawn.length).toBe(
      view.container.querySelectorAll(".flow-block").length,
    );
    expect(drawn.length).toBeGreaterThan(1);
    const px = (v: string) => Number.parseFloat(v);
    for (const header of drawn) {
      // Its words, whole, for a screen reader; its box no longer than the reach.
      expect(header.textContent).toMatch(new RegExp(`^${title} \\d+$`));
      expect(px(header.style.width)).toBeLessThanOrEqual(blockLabel);
      const box = {
        x0: px(header.style.left),
        y0: px(header.style.top),
        x1: px(header.style.left) + px(header.style.width),
        y1: px(header.style.top) + px(header.style.height),
      };
      layout.route.forEach((route, k) => {
        if (route !== EdgeRoute.wait) return;
        for (
          let p = layout.pointStart[k];
          p + 1 < layout.pointStart[k + 1];
          p += 1
        ) {
          const a: [number, number] = [
            layout.points[2 * p],
            layout.points[2 * p + 1],
          ];
          const b: [number, number] = [
            layout.points[2 * p + 2],
            layout.points[2 * p + 3],
          ];
          expect(segmentEnters(a, b, box), `wait edge ${k}`).toBe(false);
        }
      });
    }
    // The words past the reach end in an ellipsis, on one line.
    const rule =
      /\.flow-block-header > span\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(rule).toMatch(/text-overflow:\s*ellipsis/);
    expect(rule).toMatch(/min-width:\s*0/);
  });

  it("ends an edge drawn straight on its boxes' borders, so its arrowhead shows", () => {
    const nodes = ["a", "b", "c"].map((id) => ({ id, title: id }));
    const layout = levelLayout(
      nodes.map((n) => ({ id: n.id, width: 100, height: 40 })),
      [
        { id: "ab", upper: "a", lower: "b", kind: "level" },
        { id: "bc", upper: "b", lower: "c", kind: "level" },
        { id: "ca", upper: "c", lower: "a", kind: "wait" },
      ],
      { levelGap: 0 },
    );
    expect(layout.route[2]).toBe(EdgeRoute.waitDirect);
    const { view } = setup({
      layout,
      boxWidth: [100, 100, 100],
      boxHeight: [40, 40, 40],
      nodes,
      edges: [
        { id: "ab", kind: "level" },
        { id: "bc", kind: "level" },
        { id: "ca", kind: "wait" },
      ],
    });
    const path = view.container.querySelector("path.flow-line--straight");
    const [start, end] = pairs(path?.getAttribute("d") ?? "");
    // On the border, within a tenth of the path's rounding: never the centre,
    // which the box drawn over it would hide.
    const onBorder = ([x, y]: [number, number], i: number) => {
      const x0 = layout.x[i];
      const y0 = layout.y[i];
      const near = (a: number, b: number) => Math.abs(a - b) <= 0.051;
      const inside = (v: number, lo: number, hi: number) =>
        v >= lo - 0.051 && v <= hi + 0.051;
      return (
        inside(x, x0, x0 + 100) &&
        inside(y, y0, y0 + 40) &&
        (near(x, x0) || near(x, x0 + 100) || near(y, y0) || near(y, y0 + 40))
      );
    };
    expect(onBorder(start, 2)).toBe(true);
    expect(onBorder(end, 0)).toBe(true);
    expect(path?.getAttribute("marker-end")).toMatch(/url\(#/);
  });

  it("says nothing when every edge is routed", () => {
    setup();
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("unpins on Esc and keeps the selection, clears the selection on the next, and leaves Esc alone with nothing to clear", () => {
    const pinned = setup({ selected: "n0", pinned: "n0" });
    const surface = () => screen.getByRole("region", { name: "Board flow" });
    expect(fireEvent.keyDown(surface(), { key: "Escape" })).toBe(false);
    expect(pinned.calls.onUnpin).toHaveBeenCalledTimes(1);
    expect(pinned.calls.onClearSelection).not.toHaveBeenCalled();
    cleanup();
    const chosen = setup({ selected: "n0" });
    const box = chosen.view.container.querySelector<HTMLElement>(
      '[data-flow-node="0"]',
    );
    expect(fireEvent.keyDown(box as HTMLElement, { key: "Escape" })).toBe(
      false,
    );
    expect(chosen.calls.onClearSelection).toHaveBeenCalledTimes(1);
    expect(chosen.calls.onUnpin).not.toHaveBeenCalled();
    cleanup();
    const bare = setup();
    expect(fireEvent.keyDown(surface(), { key: "Escape" })).toBe(true);
    expect(bare.calls.onUnpin).not.toHaveBeenCalled();
    expect(bare.calls.onClearSelection).not.toHaveBeenCalled();
    // A chord with Esc belongs to the app.
    cleanup();
    const chord = setup({ selected: "n0", pinned: "n0" });
    expect(fireEvent.keyDown(surface(), { key: "Escape", metaKey: true })).toBe(
      true,
    );
    expect(chord.calls.onUnpin).not.toHaveBeenCalled();
  });

  it("keys every line style the graph draws, always in view, with nothing to press", () => {
    const { bench, layout, view } = setup();
    const key = view.container.querySelector(".flow-key");
    expect(key).not.toBeNull();
    const styles = () =>
      [...view.container.querySelectorAll("[data-key-style]")].map((el) =>
        el.getAttribute("data-key-style"),
      );
    expect(styles()).toEqual(keyStyles(layout, bench.edges));
    expect(styles()).toContain("wait");
    expect(
      key?.querySelectorAll("button, a, input, [tabindex]") ?? [],
    ).toHaveLength(0);
    // Each sample is drawn in its edge's own class, so the key never drifts
    // from the lines.
    const sample = (style: string) =>
      view.container.querySelector(`[data-key-style="${style}"] .flow-line`);
    expect(sample("line")?.getAttribute("class")).toBe("flow-line");
    expect(sample("wait")?.getAttribute("class")).toBe(
      "flow-line flow-line--wait",
    );
    expect(
      view.container.querySelector('[data-key-style="wait"]')?.textContent,
    ).toMatch(/dotted/);
    // What lit means is keyed only while something is lit.
    expect(styles()).not.toContain("lit");
    cleanup();
    const lit = setup({
      lit: new Set(["n0", "n1"]),
      litEdges: new Set([bench.edges[0].id]),
      selected: "n0",
    });
    const litEntry = lit.view.container.querySelector('[data-key-style="lit"]');
    expect(litEntry?.textContent).toMatch(/selected/);
    expect(
      litEntry?.querySelector(".flow-line")?.hasAttribute("data-lit"),
    ).toBe(true);
  });

  it("keys an edge within one level in long dashes, apart from the wait edge's dots", () => {
    const bench = benchGraph(12, 3);
    const base = levelLayout(bench.graph, { blockHeader: 24 });
    const route = base.route.slice();
    route[route.indexOf(EdgeRoute.routed)] = EdgeRoute.flat;
    const { view } = setup({ layout: { ...base, route } });
    const flat = view.container.querySelector('[data-key-style="flat"]');
    expect(flat?.textContent).toMatch(/long dashes/);
    expect(flat?.querySelector(".flow-line--flat")).not.toBeNull();
    const dash = (style: string) =>
      view.container
        .querySelector(`[data-key-style="${style}"] .flow-line`)
        ?.getAttribute("stroke-dasharray");
    expect(dash("flat")).toBe(EDGE_DASH.flat.join(" "));
    expect(dash("flat")).not.toBe(EDGE_DASH.wait.join(" "));
    expect(
      view.container
        .querySelector("path.flow-line--flat")
        ?.getAttribute("stroke-dasharray"),
    ).toBe(dash("flat"));
  });

  it("keys an edge against the flow in its own words and dashes, as it is drawn", () => {
    const bench = benchGraph(12, 3);
    const base = levelLayout(bench.graph, { blockHeader: 24 });
    const route = base.route.slice();
    const k = route.indexOf(EdgeRoute.routed);
    route[k] = EdgeRoute.reversed;
    const { view } = setup({ layout: { ...base, route } });
    const entry = view.container.querySelector('[data-key-style="reversed"]');
    expect(entry?.textContent).toMatch(/Against the flow/);
    const sample = entry?.querySelector(".flow-line--reversed");
    expect(sample?.getAttribute("stroke-dasharray")).toBe(
      EDGE_DASH.reversed.join(" "),
    );
    const drawn = view.container.querySelector("path.flow-line--reversed");
    expect(drawn?.getAttribute("stroke-dasharray")).toBe(
      sample?.getAttribute("stroke-dasharray"),
    );
    // The plain line's entry names solid lines only.
    expect(
      view.container
        .querySelector('[data-key-style="line"] .flow-line')
        ?.hasAttribute("stroke-dasharray"),
    ).toBe(false);
  });

  it("chooses the key's corner again when the key grows, so it covers no box at the start", () => {
    const observed: { target: Element; callback: ResizeObserverCallback }[] =
      [];
    class Watched extends FixedResizeObserver {
      readonly cb: ResizeObserverCallback;
      constructor(callback: ResizeObserverCallback) {
        super(callback);
        this.cb = callback;
      }
      override observe(target: Element) {
        observed.push({ target, callback: this.cb });
        super.observe(target);
      }
    }
    vi.stubGlobal("ResizeObserver", Watched);
    try {
      const { view } = setup();
      const key = view.container.querySelector<HTMLElement>(".flow-key");
      const world = view.container.querySelector<HTMLElement>(".flow-world");
      if (key === null || world === null) throw new Error("no key or world");
      const m =
        /translate\(([-\d.e]+)px, ([-\d.e]+)px\) scale\(([-\d.e]+)\)/.exec(
          world.style.transform,
        );
      if (m === null) throw new Error(world.style.transform);
      const [cx, cy, k] = [Number(m[1]), Number(m[2]), Number(m[3])];
      const boxes = [
        ...view.container.querySelectorAll<HTMLElement>("button.flow-box"),
      ].map((b) => {
        const x0 = cx + k * Number.parseFloat(b.style.left);
        const y0 = cy + k * Number.parseFloat(b.style.top);
        return {
          x0,
          y0,
          x1: x0 + k * Number.parseFloat(b.style.width),
          y1: y0 + k * Number.parseFloat(b.style.height),
        };
      });
      const corners = ["bottom-left", "bottom-right", "top-right", "top-left"];
      // The corner the key of w by h belongs in: the first that covers no
      // box, else the one that covers the fewest.
      const expected = (w: number, h: number) => {
        let best = corners[0];
        let fewest = Number.POSITIVE_INFINITY;
        for (const corner of corners) {
          const x0 = corner.endsWith("left") ? 8 : 1200 - 8 - w;
          const y0 = corner.startsWith("top") ? 8 : 800 - 8 - h;
          const count = boxes.filter(
            (b) => b.x0 < x0 + w && b.x1 > x0 && b.y0 < y0 + h && b.y1 > y0,
          ).length;
          if (count === 0) return corner;
          if (count < fewest) {
            fewest = count;
            best = corner;
          }
        }
        return best;
      };
      const before = key.getAttribute("data-corner");
      let grown: [number, number] | null = null;
      for (let w = 200; w <= 1100 && grown === null; w += 100) {
        for (let h = 100; h <= 700 && grown === null; h += 50) {
          if (expected(w, h) !== before) grown = [w, h];
        }
      }
      if (grown === null) throw new Error("no key size moves the key");
      const [w, h] = grown;
      Object.defineProperty(key, "offsetWidth", {
        configurable: true,
        value: w,
      });
      Object.defineProperty(key, "offsetHeight", {
        configurable: true,
        value: h,
      });
      act(() => {
        for (const o of observed) {
          if (o.target !== key) continue;
          o.callback(
            [
              {
                target: key,
                contentRect: { width: w, height: h },
              } as unknown as ResizeObserverEntry,
            ],
            {} as ResizeObserver,
          );
        }
      });
      expect(key.getAttribute("data-corner")).toBe(expected(w, h));
    } finally {
      vi.stubGlobal("ResizeObserver", FixedResizeObserver);
    }
  });

  it("shows the selected box's whole title in the key, never on hover", () => {
    const long =
      "A title long enough that the box cuts it after two lines, so only here is it whole";
    const bench = benchGraph(12, 3);
    const nodes = bench.nodes.map((n) =>
      n.id === "n0" ? { ...n, title: long } : n,
    );
    const { view } = setup({ nodes, selected: "n0", pinned: "n4" });
    expect(view.container.querySelector(".flow-key-title")?.textContent).toBe(
      `Selected: ${long}`,
    );
    cleanup();
    // The selected box pinned: the key says so.
    const pinned = setup({ nodes, selected: "n0", pinned: "n0" });
    expect(
      pinned.view.container.querySelector(".flow-key-title")?.textContent,
    ).toBe(`Pinned: ${long}`);
    cleanup();
    const none = setup({ nodes });
    expect(none.view.container.querySelector(".flow-key-title")).toBeNull();
  });

  it("tells the box with the keys, the selected box and the pinned box apart by shape", () => {
    const rule = (selector: string) =>
      new RegExp(
        `${selector.replace(/[.[\]:-]/g, "\\$&")}\\s*\\{([^}]*)\\}`,
      ).exec(flowCss)?.[1] ?? "";
    // The keys: the app's focus-ring colour, dashed, outside every ring.
    const focus = rule(".flow-box:focus-visible");
    expect(focus).toMatch(
      /outline:\s*[\d.]+rem dashed var\(--flow-focus, var\(--ring\)\)/,
    );
    // Selected: one solid ring off the box. Pinned: that ring and a second
    // one outside it, a gap between, in the pin's colour, and a pin.
    const layers = (body: string) =>
      [...body.matchAll(/0 0 0 ([\d.]+)rem (var\(--[\w-]+)/g)].map((m) => ({
        reach: Number(m[1]),
        gap: m[2] === "var(--background",
        color: m[2],
      }));
    const rings = (body: string) => {
      const all = layers(body);
      return all.flatMap((l, j) =>
        l.gap ? [] : [{ ...l, width: l.reach - (all[j - 1]?.reach ?? 0) }],
      );
    };
    const selected = rule(".flow-box[data-selected]");
    const pinned = rule(".flow-box[data-pinned]");
    expect(selected).not.toMatch(/dashed/);
    const one = rings(selected);
    const two = rings(pinned);
    expect(one).toHaveLength(1);
    expect(one[0].width).toBeGreaterThan(0);
    expect(two).toHaveLength(2);
    // Each ring of the pinned box is as heavy as the selected ring, and a
    // gap of the canvas parts them, so the two read as two in any theme.
    for (const r of two) expect(r.width).toBeGreaterThanOrEqual(one[0].width);
    const all = layers(pinned);
    const outer = all.indexOf(all.filter((l) => !l.gap)[1]);
    expect(all[outer - 1]?.gap).toBe(true);
    expect(two[0].color).toBe("var(--flow-ring");
    expect(two[1].color).toBe("var(--flow-pin");
    const reaches = all.map((l) => l.reach);
    expect(reaches).toEqual([...reaches].sort((p, q) => p - q));
    const offset = Number(/outline-offset:\s*([\d.]+)rem/.exec(focus)?.[1]);
    expect(offset).toBeGreaterThan(Math.max(...reaches));
    const { bench, view } = setup({ selected: "n0", pinned: "n4" });
    const box = (id: string) =>
      view.container.querySelector(
        `[data-flow-node="${bench.nodes.findIndex((n) => n.id === id)}"]`,
      );
    expect(box("n4")?.querySelector(".flow-box-pin")).not.toBeNull();
    expect(box("n0")?.querySelector(".flow-box-pin")).toBeNull();
    expect(
      box("n4")?.querySelector(".flow-box-pin")?.getAttribute("aria-hidden"),
    ).toBe("true");
  });

  it("picks the box under the pointer on the canvas, not the first one within reach", () => {
    const bench = benchGraph(3000, 30);
    const base = levelLayout(bench.graph, { blockHeader: 24 });
    const right = base.direction === "RIGHT";
    const cam = fitCamera(base.width, base.height, 1200, 800, 32);
    const across = (i: number) => (right ? base.y[i] : base.x[i]);
    const size = (i: number) => (right ? bench.height[i] : bench.width[i]);
    // Two neighbours across the first level, moved to 1 screen px apart.
    const first = [...Array(base.x.length).keys()]
      .filter((i) => base.level[i] === 0)
      .sort((p, q) => across(p) - across(q));
    const [a, b, c] = first;
    const moved = (right ? base.y : base.x).slice();
    moved[b] = across(a) + size(a) + 1 / cam.k;
    // The move keeps b clear of the box after it.
    if (c !== undefined) {
      expect(moved[b] + size(b)).toBeLessThan(across(c));
    }
    const layout = right ? { ...base, y: moved } : { ...base, x: moved };
    const { calls, view } = setup({ layout }, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "0" });
    expect(view.container.querySelector("canvas.flow-overview")).not.toBeNull();
    // A point inside a box, half a screen px (or half the box) off the side
    // that faces the other: within 2 px of both.
    const inside = (i: number, side: 1 | -1) => {
      const along = right
        ? layout.x[i] + bench.width[i] / 2
        : layout.y[i] + bench.height[i] / 2;
      const inset = Math.min(size(i) / 2, 0.5 / cam.k);
      const at = side === 1 ? moved[i] + size(i) - inset : moved[i] + inset;
      const [lx, ly] = right ? [along, at] : [at, along];
      return { clientX: cam.x + lx * cam.k, clientY: cam.y + ly * cam.k };
    };
    fireEvent.click(surface, { detail: 1, ...inside(b, -1) });
    expect(calls.onNodeClick).toHaveBeenLastCalledWith(bench.nodes[b].id);
    fireEvent.click(surface, { detail: 1, ...inside(a, 1) });
    expect(calls.onNodeClick).toHaveBeenLastCalledWith(bench.nodes[a].id);
    fireEvent.doubleClick(surface, { detail: 2, ...inside(b, -1) });
    expect(calls.onNodeDoubleClick).toHaveBeenLastCalledWith(bench.nodes[b].id);
  });

  it("takes a press on the title strip as no press on the surface", () => {
    vi.stubGlobal("ResizeObserver", sizedObserver(390, 844));
    try {
      const { bench, layout, view, calls } = setup(
        { selected: "n0", pinned: "n0" },
        { count: 3000, levels: 30 },
      );
      const strip = view.container.querySelector(".flow-strip");
      if (strip === null) throw new Error("no strip");
      fireEvent.click(strip, { detail: 1 });
      expect(calls.onBackgroundClick).not.toHaveBeenCalled();
      const surface = screen.getByRole("region", { name: "Board flow" });
      fireEvent.keyDown(surface, { key: "0" });
      expect(
        view.container.querySelector("canvas.flow-overview"),
      ).not.toBeNull();
      const cam = fitCamera(layout.width, layout.height, 390, 844, 32);
      fireEvent.click(strip, {
        detail: 1,
        clientX: cam.x + (layout.x[0] + bench.width[0] / 2) * cam.k,
        clientY: cam.y + (layout.y[0] + bench.height[0] / 2) * cam.k,
      });
      expect(calls.onNodeClick).not.toHaveBeenCalled();
      expect(calls.onBackgroundClick).not.toHaveBeenCalled();
    } finally {
      vi.stubGlobal("ResizeObserver", FixedResizeObserver);
    }
  });

  it("draws each key sample long enough for two whole repeats of its dashes", () => {
    const bench = benchGraph(12, 3);
    const base = levelLayout(bench.graph, { blockHeader: 24 });
    const route = base.route.slice();
    route[route.indexOf(EdgeRoute.routed)] = EdgeRoute.flat;
    route[route.indexOf(EdgeRoute.routed)] = EdgeRoute.reversed;
    route[route.indexOf(EdgeRoute.routed)] = EdgeRoute.unrouted;
    const { view } = setup({ layout: { ...base, route } });
    const rows = [...view.container.querySelectorAll("[data-key-style]")];
    expect(rows.map((r) => r.getAttribute("data-key-style"))).toEqual(
      expect.arrayContaining(["wait", "flat", "reversed", "straight"]),
    );
    for (const row of rows) {
      const style = row.getAttribute(
        "data-key-style",
      ) as keyof typeof EDGE_DASH;
      const line = row.querySelector("line");
      const length =
        Number(line?.getAttribute("x2")) - Number(line?.getAttribute("x1"));
      const repeat = (EDGE_DASH[style] ?? []).reduce((s, d) => s + d, 0);
      expect(length, style).toBeGreaterThanOrEqual(2 * repeat);
      // The sample's box holds its line.
      const box = row
        .querySelector("svg")
        ?.getAttribute("viewBox")
        ?.split(" ")
        .map(Number);
      expect(box?.[2]).toBeGreaterThanOrEqual(Number(line?.getAttribute("x2")));
    }
  });

  it("folds the key to one labelled button on a narrow surface, and shows the title in a strip off the drawing", () => {
    vi.stubGlobal("ResizeObserver", sizedObserver(390, 844));
    try {
      const long =
        "A title long enough that the box cuts it after two lines, so only here is it whole";
      const bench = benchGraph(12, 3);
      const nodes = bench.nodes.map((n) =>
        n.id === "n0" ? { ...n, title: long } : n,
      );
      const { view, calls } = setup({ nodes, selected: "n0", pinned: "n0" });
      const key = view.container.querySelector(".flow-key");
      const toggle = screen.getByRole("button", { name: "Key" });
      expect(key?.contains(toggle)).toBe(true);
      expect(toggle.tabIndex).toBe(0);
      expect(toggle.getAttribute("aria-expanded")).toBe("false");
      const panel = document.getElementById(
        toggle.getAttribute("aria-controls") ?? "",
      );
      expect(panel).not.toBeNull();
      expect(panel?.hidden).toBe(true);
      expect(key?.querySelector(".flow-key-title")).toBeNull();
      // The whole title, on one line beside the drawing, never over a box.
      const strip = view.container.querySelector(".flow-strip");
      expect(strip?.textContent).toBe(`Pinned: ${long}`);
      const pane = view.container.querySelector(".flow-view");
      expect(pane?.contains(view.container.querySelector(".flow-world"))).toBe(
        true,
      );
      expect(pane?.contains(strip ?? null)).toBe(false);
      const stripRule = /\.flow-strip\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
      expect(stripRule).toMatch(/white-space:\s*nowrap/);
      expect(stripRule).toMatch(/text-overflow:\s*ellipsis/);
      // The button opens the key, and its press is no background click.
      fireEvent.click(toggle);
      expect(toggle.getAttribute("aria-expanded")).toBe("true");
      expect(panel?.hidden).toBe(false);
      expect(calls.onBackgroundClick).not.toHaveBeenCalled();
      // Enter on the button is the button's, never a box's open or pin.
      fireEvent.keyDown(toggle, { key: "Enter" });
      fireEvent.keyDown(toggle, { key: "p" });
      expect(calls.onNodeDoubleClick).not.toHaveBeenCalled();
      expect(calls.onNodePin).not.toHaveBeenCalled();
      // Esc folds the key first, then unpins.
      fireEvent.keyDown(toggle, { key: "Escape" });
      expect(toggle.getAttribute("aria-expanded")).toBe("false");
      expect(calls.onUnpin).not.toHaveBeenCalled();
      fireEvent.keyDown(toggle, { key: "Escape" });
      expect(calls.onUnpin).toHaveBeenCalledTimes(1);
    } finally {
      vi.stubGlobal("ResizeObserver", FixedResizeObserver);
    }
  });

  it("folds the key by the surface's own width in rem", () => {
    const folded = () => screen.queryByRole("button", { name: "Key" }) !== null;
    const root = document.documentElement;
    try {
      // Wide: the key as it was, with no button and no strip.
      const wide = setup({ selected: "n0" });
      expect(folded()).toBe(false);
      expect(wide.view.container.querySelector(".flow-strip")).toBeNull();
      cleanup();
      vi.stubGlobal("ResizeObserver", sizedObserver(600, 800));
      setup();
      expect(folded()).toBe(true);
      cleanup();
      // The same 1200 px at twice the text size is a narrow surface.
      vi.stubGlobal("ResizeObserver", FixedResizeObserver);
      root.style.fontSize = "32px";
      setup();
      expect(folded()).toBe(true);
    } finally {
      root.style.fontSize = "";
      vi.stubGlobal("ResizeObserver", FixedResizeObserver);
    }
  });
});

/** a and b start the flow; a leads to c and d, b to e, and c to f. */
function stepSetup(
  direction: "RIGHT" | "DOWN",
  overrides: Partial<FlowSurfaceProps> = {},
) {
  const ids = ["a", "b", "c", "d", "e", "f"];
  const ends = [
    ["a", "c"],
    ["a", "d"],
    ["b", "e"],
    ["c", "f"],
  ] as const;
  const at = (id: string) => ids.indexOf(id);
  // Each call is a new layout of the same flow, as a board change brings.
  const relayout = () =>
    levelLayout(
      ids.map((id) => ({ id, width: 200, height: 50 })),
      ends.map(([upper, lower], k) => ({
        id: `e${k}`,
        upper,
        lower,
        kind: "level" as const,
      })),
      { direction },
    );
  const layout = relayout();
  // Built once: a rerender with the same layout gives the surface the same
  // arrays, so only a new layout is a new layout.
  const boxWidth = new Float64Array(ids.length).fill(200);
  const boxHeight = new Float64Array(ids.length).fill(50);
  const edgeEnds = {
    upper: Int32Array.from(ends.map(([upper]) => at(upper))),
    lower: Int32Array.from(ends.map(([, lower]) => at(lower))),
  };
  const calls = {
    onNodeClick: vi.fn(),
    onNodeDoubleClick: vi.fn(),
    onNodePin: vi.fn(),
    onNodeStep: vi.fn(),
    onUnpin: vi.fn(),
    onClearSelection: vi.fn(),
    onBackgroundClick: vi.fn(),
  };
  const element = (more: Partial<FlowSurfaceProps> = {}) => (
    <div style={{ width: 1200, height: 800 }}>
      <FlowSurface
        layout={layout}
        boxWidth={boxWidth}
        boxHeight={boxHeight}
        nodes={ids.map((id) => ({ id, title: `Box ${id}` }))}
        edges={ends.map((_, k) => ({ id: `e${k}`, kind: "level" as const }))}
        edgeEnds={edgeEnds}
        label="Board flow"
        {...calls}
        {...overrides}
        {...more}
      />
    </div>
  );
  const view = render(element());
  const again = (more: Partial<FlowSurfaceProps>) =>
    view.rerender(element(more));
  const box = (id: string) => {
    const el = view.container.querySelector<HTMLElement>(
      `[data-flow-node="${at(id)}"]`,
    );
    if (el === null) throw new Error(`no box ${id}`);
    return el;
  };
  // The boxes of one level, in order across the flow.
  const across = direction === "RIGHT" ? layout.y : layout.x;
  const column = (level: number) =>
    ids
      .filter((id) => layout.level[at(id)] === level)
      .sort((p, q) => across[at(p)] - across[at(q)]);
  const surface = screen.getByRole("region", { name: "Board flow" });
  const press = (key: string) =>
    fireEvent.keyDown(document.activeElement ?? surface, { key });
  return { calls, view, box, column, surface, press, again, relayout };
}

describe("FlowSurface arrow keys", () => {
  it("steps along a left-to-right flow by left and right, and within a column by up and down", () => {
    const { calls, box, column, surface, press } = stepSetup("RIGHT", {
      selected: "b",
    });
    act(() => surface.focus());
    press("ArrowRight");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith("e");
    expect(document.activeElement).toBe(box("e"));
    press("ArrowLeft");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith("b");
    expect(document.activeElement).toBe(box("b"));
    const [first, second] = column(1);
    act(() => box(first).focus());
    press("ArrowDown");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(second);
    press("ArrowUp");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(first);
    // Before the column's first box, and after f at the flow's end: nothing.
    const count = calls.onNodeStep.mock.calls.length;
    const taken = !fireEvent.keyDown(box(first), { key: "ArrowUp" });
    act(() => box("f").focus());
    press("ArrowRight");
    expect(calls.onNodeStep).toHaveBeenCalledTimes(count);
    expect(taken).toBe(true);
    expect(calls.onNodeClick).not.toHaveBeenCalled();
    expect(calls.onNodePin).not.toHaveBeenCalled();
  });

  it("turns the keys with a top-to-bottom flow: up and down along it, left and right within a row", () => {
    const { calls, box, column, surface, press } = stepSetup("DOWN", {
      selected: "b",
    });
    act(() => surface.focus());
    press("ArrowDown");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith("e");
    press("ArrowUp");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith("b");
    const [first, second] = column(1);
    act(() => box(first).focus());
    press("ArrowRight");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(second);
    press("ArrowLeft");
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(first);
    const help =
      document.getElementById(surface.getAttribute("aria-describedby") ?? "")
        ?.textContent ?? "";
    expect(help).toMatch(/Up and down arrows step/);
  });

  it("selects the first box of the first column on an arrow when no box is selected", () => {
    const { calls, column, surface, press, box } = stepSetup("RIGHT");
    act(() => surface.focus());
    press("ArrowDown");
    const [first] = column(0);
    expect(calls.onNodeStep).toHaveBeenCalledTimes(1);
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(first);
    expect(document.activeElement).toBe(box(first));
  });

  it("opens a list of names when a step reaches several boxes: Up, Down and Enter pick, Escape closes", () => {
    const { calls, box, column, surface, press } = stepSetup("RIGHT", {
      selected: "a",
    });
    const reached = column(1).filter((id) => id === "c" || id === "d");
    act(() => surface.focus());
    press("ArrowRight");
    expect(calls.onNodeStep).not.toHaveBeenCalled();
    const list = screen.getByRole("listbox", { name: /down the flow/i });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(
      reached.map((id) => `Box ${id}`),
    );
    expect(list.contains(document.activeElement)).toBe(true);
    const active = () =>
      document.getElementById(list.getAttribute("aria-activedescendant") ?? "")
        ?.textContent;
    expect(active()).toBe(`Box ${reached[0]}`);
    press("ArrowDown");
    expect(active()).toBe(`Box ${reached[1]}`);
    press("ArrowUp");
    press("ArrowDown");
    press("Enter");
    expect(calls.onNodeStep).toHaveBeenCalledTimes(1);
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(reached[1]);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(box(reached[1]));
    expect(calls.onNodeDoubleClick).not.toHaveBeenCalled();

    // Escape closes it and gives the keys back to the box it opened from.
    act(() => box("a").focus());
    press("ArrowRight");
    expect(screen.getByRole("listbox")).toBeTruthy();
    press("Escape");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(box("a"));
    expect(calls.onUnpin).not.toHaveBeenCalled();
    expect(calls.onClearSelection).not.toHaveBeenCalled();
    expect(calls.onNodeStep).toHaveBeenCalledTimes(1);

    // A press on a name picks it, and is no click on the surface.
    press("ArrowRight");
    fireEvent.click(screen.getByRole("option", { name: `Box ${reached[0]}` }));
    expect(calls.onNodeStep).toHaveBeenLastCalledWith(reached[0]);
    expect(calls.onNodeClick).not.toHaveBeenCalled();
    expect(calls.onBackgroundClick).not.toHaveBeenCalled();
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("scrolls the open list by the wheel only where it can scroll, and leaves the view where it is", () => {
    const { view, surface, press } = stepSetup("RIGHT", { selected: "a" });
    act(() => surface.focus());
    press("ArrowRight");
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "";
    const before = world();
    const list = screen.getByRole("listbox");
    const [option] = screen.getAllByRole("option");
    const label = view.container.querySelector<HTMLElement>(".flow-step-label");
    if (label === null) throw new Error("no label");
    const wheel = (el: HTMLElement, deltaY: number) =>
      fireEvent.wheel(el, { deltaY, deltaMode: 0 });
    // Prevented over the label, and over a list that fits its room.
    expect(wheel(label, 40)).toBe(false);
    expect(wheel(option, 40)).toBe(false);
    expect(wheel(option, -40)).toBe(false);
    // A list longer than its room scrolls as any scroller does, but not past
    // either end.
    const scroll = { top: 0 };
    Object.defineProperty(list, "scrollHeight", { value: 400 });
    Object.defineProperty(list, "clientHeight", { value: 100 });
    Object.defineProperty(list, "scrollTop", { get: () => scroll.top });
    expect(wheel(option, 40)).toBe(true);
    expect(wheel(option, -40)).toBe(false);
    scroll.top = 120;
    expect(wheel(option, 40)).toBe(true);
    expect(wheel(option, -40)).toBe(true);
    scroll.top = 300;
    expect(wheel(option, 40)).toBe(false);
    expect(wheel(option, -40)).toBe(true);
    expect(wheel(label, -40)).toBe(false);
    runFrames();
    expect(world()).toBe(before);
    // At its end the wheel stops in the list: it never scrolls what is under it.
    const rule = /\.flow-step-list\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(rule).toMatch(/overscroll-behavior:\s*contain/);
  });

  it("places the list by its measured size, inside the view", () => {
    // Names that wrap make the list far taller than one line a name.
    const tall = { w: 320, h: 700 };
    const proto = HTMLElement.prototype;
    const own = (name: "offsetWidth" | "offsetHeight") =>
      Object.getOwnPropertyDescriptor(proto, name);
    const width = own("offsetWidth");
    const height = own("offsetHeight");
    const sized = (el: HTMLElement, v: number) =>
      el.classList.contains("flow-step") ? v : 0;
    Object.defineProperty(proto, "offsetWidth", {
      configurable: true,
      get(this: HTMLElement) {
        return sized(this, tall.w);
      },
    });
    Object.defineProperty(proto, "offsetHeight", {
      configurable: true,
      get(this: HTMLElement) {
        return sized(this, tall.h);
      },
    });
    try {
      const { view, surface, press } = stepSetup("RIGHT", { selected: "a" });
      act(() => surface.focus());
      press("ArrowRight");
      const list = view.container.querySelector<HTMLElement>(".flow-step");
      const left = Number.parseFloat(list?.style.left ?? "");
      const top = Number.parseFloat(list?.style.top ?? "");
      expect(left).toBeGreaterThanOrEqual(0);
      expect(top).toBeGreaterThanOrEqual(0);
      expect(left + tall.w).toBeLessThanOrEqual(1200);
      expect(top + tall.h).toBeLessThanOrEqual(800);
    } finally {
      if (width) Object.defineProperty(proto, "offsetWidth", width);
      if (height) Object.defineProperty(proto, "offsetHeight", height);
    }
  });

  it("closes the list on a new layout and gives the keys back to its box, else to the surface", () => {
    const { box, surface, press, again, relayout } = stepSetup("RIGHT", {
      selected: "a",
    });
    act(() => surface.focus());
    press("ArrowRight");
    const list = screen.getByRole("listbox");
    // A rerender with the same layout keeps it open, with the keys.
    again({});
    expect(screen.getByRole("listbox")).toBe(list);
    expect(list.contains(document.activeElement)).toBe(true);
    again({ layout: relayout() });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(box("a"));

    // A new layout without the box: the surface takes the keys.
    press("ArrowRight");
    expect(screen.getByRole("listbox")).toBeTruthy();
    again({
      layout: relayout(),
      nodes: ["a", "b", "c", "d", "e", "f"].map((id) => ({
        id: `new-${id}`,
        title: `New ${id}`,
      })),
    });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(surface);
  });

  it("gives the keys back to the box the list opened from when a new layout shows it zoomed out or off screen", () => {
    // s leads to m, and m to x and y. Far apart, the flow opens at its start,
    // where m is off screen; with low boxes it opens zoomed out.
    const ids = ["s", "m", "x", "y"];
    const ends = [
      ["s", "m"],
      ["m", "x"],
      ["m", "y"],
    ] as const;
    const at = (id: string) => ids.indexOf(id);
    const relayout = () =>
      levelLayout(
        ids.map((id) => ({ id, width: 200, height: 50 })),
        ends.map(([upper, lower], k) => ({
          id: `e${k}`,
          upper,
          lower,
          kind: "level" as const,
        })),
        { direction: "RIGHT", levelGap: 3000 },
      );
    const edgeEnds = {
      upper: Int32Array.from(ends.map(([upper]) => at(upper))),
      lower: Int32Array.from(ends.map(([, lower]) => at(lower))),
    };
    const cases = [
      { name: "off screen", height: 50, zoomedOut: false },
      { name: "zoomed out", height: 20, zoomedOut: true },
    ];
    for (const { name, height, zoomedOut } of cases) {
      const onNodeStep = vi.fn();
      const boxWidth = new Float64Array(ids.length).fill(200);
      const boxHeight = new Float64Array(ids.length).fill(height);
      const element = (layout: ReturnType<typeof relayout>) => (
        <div style={{ width: 1200, height: 800 }}>
          <FlowSurface
            layout={layout}
            boxWidth={boxWidth}
            boxHeight={boxHeight}
            nodes={ids.map((id) => ({ id, title: `Box ${id}` }))}
            edges={ends.map((_, k) => ({
              id: `e${k}`,
              kind: "level" as const,
            }))}
            edgeEnds={edgeEnds}
            label="Board flow"
            selected="s"
            onNodeClick={vi.fn()}
            onNodeDoubleClick={vi.fn()}
            onNodePin={vi.fn()}
            onNodeStep={onNodeStep}
            onUnpin={vi.fn()}
            onClearSelection={vi.fn()}
            onBackgroundClick={vi.fn()}
          />
        </div>
      );
      const view = render(element(relayout()));
      const canvas = () => view.container.querySelector("canvas.flow-overview");
      expect(canvas() !== null, name).toBe(zoomedOut);
      const surface = screen.getByRole("region", { name: "Board flow" });
      const press = (key: string) =>
        fireEvent.keyDown(document.activeElement ?? surface, { key });
      act(() => surface.focus());
      // A step to m gives it the keys. Home takes the view back to the start,
      // and the next step opens the list from m, off screen.
      press("ArrowRight");
      expect(onNodeStep, name).toHaveBeenLastCalledWith("m");
      press("Home");
      press("ArrowRight");
      expect(screen.getByRole("listbox"), name).toBeTruthy();
      view.rerender(element(relayout()));
      expect(screen.queryByRole("listbox"), name).toBeNull();
      expect(canvas() !== null, name).toBe(zoomedOut);
      // Zoomed out, the surface holds the keys with m parked; off screen, m
      // is drawn and takes them.
      const m = view.container.querySelector('[data-flow-node="1"]');
      expect(m === null, name).toBe(zoomedOut);
      expect(document.activeElement, name).toBe(zoomedOut ? surface : m);
      // The next arrow steps from m, not from the selected s.
      press("ArrowRight");
      expect(onNodeStep, name).toHaveBeenCalledTimes(1);
      expect(screen.getByRole("listbox"), name).toBeTruthy();
      cleanup();
    }
  });

  it("gives the keys to the box a later step reaches, after a new layout closed the list off screen", () => {
    // s leads to m, and m to x and y. Far apart, the flow opens at its start,
    // where m is off screen. The next layout drops m to y, so a step from m
    // goes straight to x.
    const ids = ["s", "m", "x", "y"];
    const at = (id: string) => ids.indexOf(id);
    const relayout = (ends: readonly (readonly [string, string])[]) => ({
      layout: levelLayout(
        ids.map((id) => ({ id, width: 200, height: 50 })),
        ends.map(([upper, lower], k) => ({
          id: `e${k}`,
          upper,
          lower,
          kind: "level" as const,
        })),
        { direction: "RIGHT", levelGap: 3000 },
      ),
      ends,
    });
    const onNodeStep = vi.fn();
    const onNodePin = vi.fn();
    const boxWidth = new Float64Array(ids.length).fill(200);
    const boxHeight = new Float64Array(ids.length).fill(50);
    const element = ({ layout, ends }: ReturnType<typeof relayout>) => (
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          layout={layout}
          boxWidth={boxWidth}
          boxHeight={boxHeight}
          nodes={ids.map((id) => ({ id, title: `Box ${id}` }))}
          edges={ends.map((_, k) => ({ id: `e${k}`, kind: "level" as const }))}
          edgeEnds={{
            upper: Int32Array.from(ends.map(([upper]) => at(upper))),
            lower: Int32Array.from(ends.map(([, lower]) => at(lower))),
          }}
          label="Board flow"
          selected="s"
          onNodeClick={vi.fn()}
          onNodeDoubleClick={vi.fn()}
          onNodePin={onNodePin}
          onNodeStep={onNodeStep}
          onUnpin={vi.fn()}
          onClearSelection={vi.fn()}
          onBackgroundClick={vi.fn()}
        />
      </div>
    );
    const view = render(
      element(
        relayout([
          ["s", "m"],
          ["m", "x"],
          ["m", "y"],
        ]),
      ),
    );
    const canvas = () => view.container.querySelector("canvas.flow-overview");
    expect(canvas()).toBeNull();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const press = (key: string) =>
      fireEvent.keyDown(document.activeElement ?? surface, { key });
    act(() => surface.focus());
    press("ArrowRight");
    expect(onNodeStep).toHaveBeenLastCalledWith("m");
    press("Home");
    press("ArrowRight");
    expect(screen.getByRole("listbox")).toBeTruthy();
    view.rerender(
      element(
        relayout([
          ["s", "m"],
          ["m", "x"],
        ]),
      ),
    );
    expect(screen.queryByRole("listbox")).toBeNull();
    // One step from m reaches x, which takes the keys.
    press("ArrowRight");
    expect(onNodeStep).toHaveBeenLastCalledWith("x");
    expect(document.activeElement?.getAttribute("data-flow-node")).toBe("2");
    // Zoomed out until the canvas shows, the surface holds the keys for x.
    for (let i = 0; i < 40 && canvas() === null; i++) press("-");
    expect(canvas()).not.toBeNull();
    expect(document.activeElement).toBe(surface);
    press("P");
    expect(onNodePin).toHaveBeenLastCalledWith("x");
  });

  it("stays open on a press on its label or round its names", () => {
    const { calls, view, surface, press } = stepSetup("RIGHT", {
      selected: "a",
    });
    act(() => surface.focus());
    press("ArrowRight");
    const list = screen.getByRole("listbox");
    const root = view.container.querySelector<HTMLElement>(".flow-step");
    const label = view.container.querySelector<HTMLElement>(".flow-step-label");
    if (root === null || label === null) throw new Error("no list");
    // A press there keeps the keys in the list.
    expect(fireEvent.mouseDown(label)).toBe(false);
    expect(fireEvent.mouseDown(root)).toBe(false);
    // Keys that move within the list's own frame keep it open.
    fireEvent.blur(list, { relatedTarget: label });
    expect(screen.getByRole("listbox")).toBe(list);
    fireEvent.click(label);
    expect(screen.getByRole("listbox")).toBe(list);
    expect(calls.onNodeStep).not.toHaveBeenCalled();
    expect(calls.onBackgroundClick).not.toHaveBeenCalled();
  });

  it("takes Left and Right inside the open list, so nothing else moves", () => {
    const { calls, surface, press } = stepSetup("RIGHT", { selected: "a" });
    act(() => surface.focus());
    press("ArrowRight");
    const list = screen.getByRole("listbox");
    const active = list.getAttribute("aria-activedescendant");
    expect(fireEvent.keyDown(list, { key: "ArrowLeft" })).toBe(false);
    expect(fireEvent.keyDown(list, { key: "ArrowRight" })).toBe(false);
    expect(screen.getByRole("listbox")).toBe(list);
    expect(list.getAttribute("aria-activedescendant")).toBe(active);
    expect(calls.onNodeStep).not.toHaveBeenCalled();
  });

  it("leaves Left and Right with Cmd, Ctrl or Alt to the app while the list is open", () => {
    const { calls, view, surface, press } = stepSetup("RIGHT", {
      selected: "a",
    });
    act(() => surface.focus());
    press("ArrowRight");
    const list = screen.getByRole("listbox");
    const active = list.getAttribute("aria-activedescendant");
    const before =
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "";
    const chords = [{ metaKey: true }, { ctrlKey: true }, { altKey: true }];
    for (const chord of chords) {
      for (const key of ["ArrowLeft", "ArrowRight"]) {
        const name = `${Object.keys(chord)[0]} ${key}`;
        expect(fireEvent.keyDown(list, { key, ...chord }), name).toBe(true);
      }
    }
    runFrames();
    expect(screen.getByRole("listbox")).toBe(list);
    expect(list.getAttribute("aria-activedescendant")).toBe(active);
    expect(
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "",
    ).toBe(before);
    expect(calls.onNodeStep).not.toHaveBeenCalled();
  });

  it("leaves every other key with Cmd, Ctrl or Alt to the app while the list is open", () => {
    const { calls, surface, press } = stepSetup("RIGHT", { selected: "a" });
    act(() => surface.focus());
    press("ArrowRight");
    const list = screen.getByRole("listbox");
    // Away from the first name, so Up and Home would move it.
    press("ArrowDown");
    const active = list.getAttribute("aria-activedescendant");
    const chords = [{ metaKey: true }, { ctrlKey: true }, { altKey: true }];
    const keys = [
      "ArrowUp",
      "ArrowDown",
      "Home",
      "End",
      "Enter",
      " ",
      "Escape",
    ];
    for (const chord of chords) {
      for (const key of keys) {
        const name = `${Object.keys(chord)[0]} ${JSON.stringify(key)}`;
        expect(fireEvent.keyDown(list, { key, ...chord }), name).toBe(true);
        expect(screen.queryByRole("listbox"), name).toBe(list);
        expect(list.getAttribute("aria-activedescendant"), name).toBe(active);
      }
    }
    expect(calls.onNodeStep).not.toHaveBeenCalled();
  });

  it("brings the name that has the keys into view only when that name changes", () => {
    const proto = HTMLElement.prototype as { scrollIntoView?: unknown };
    const own = Object.getOwnPropertyDescriptor(proto, "scrollIntoView");
    const scrolled = vi.fn();
    Object.defineProperty(proto, "scrollIntoView", {
      configurable: true,
      writable: true,
      value: scrolled,
    });
    try {
      const { surface, press, again } = stepSetup("RIGHT", { selected: "a" });
      act(() => surface.focus());
      press("ArrowRight");
      const [option] = screen.getAllByRole("option");
      const opened = scrolled.mock.calls.length;
      expect(opened).toBeGreaterThan(0);
      fireEvent.wheel(option, { deltaY: 40, deltaMode: 0 });
      again({});
      expect(screen.getByRole("listbox")).toBeTruthy();
      expect(scrolled).toHaveBeenCalledTimes(opened);
      press("ArrowDown");
      expect(scrolled).toHaveBeenCalledTimes(opened + 1);
    } finally {
      if (own) Object.defineProperty(proto, "scrollIntoView", own);
      else delete proto.scrollIntoView;
    }
  });

  it("gives each name in the list a 44 px target, theme colours and nothing on hover", () => {
    const source = readFileSync(path.join(here, "FlowStepList.tsx"), "utf8");
    const rule = /\.flow-step-option\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(rule).toMatch(/min-height:\s*2\.75rem/);
    expect(source).not.toMatch(
      /on(Mouse|Pointer)(Enter|Leave|Over|Out)|title=/,
    );
    expect(source).not.toMatch(
      /#[0-9a-fA-F]{3,8}\b|\b(rgba?|hsla?|oklch|oklab|lab|lch|hwb)\(/,
    );
  });
});

describe("FlowSurface's hover box", () => {
  beforeEach(() => {
    // Only the rest's timer: animation frames run when runFrames says so.
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  /** A surface whose first box has a detail line, and its first box. */
  function hovered(overrides: Partial<FlowSurfaceProps> = {}) {
    const hover = { onNodeHover: vi.fn(), onHoverEnd: vi.fn() };
    const made = setup({ ...hover, ...overrides });
    const node = made.bench.nodes.find((n) => n.detail !== undefined);
    if (node === undefined) throw new Error("no box with a detail line");
    const at = made.bench.nodes.indexOf(node);
    const box = made.view.container.querySelector<HTMLElement>(
      `[data-flow-node="${at}"]`,
    );
    if (box === null) throw new Error("box not drawn");
    const surface = screen.getByRole("region", { name: "Board flow" });
    return { ...made, hover, node, box, surface };
  }
  const tip = () => document.querySelector<HTMLElement>('[role="tooltip"]');
  const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));
  const restOn = (el: Element, pointerType = "mouse") =>
    fireEvent.pointerOver(el, { pointerType });

  it("shows the box's whole title and detail after a mouse rests 100 ms, not at 99", () => {
    const { box, node, hover } = hovered();
    restOn(box);
    wait(99);
    expect(tip()).toBeNull();
    expect(hover.onNodeHover).not.toHaveBeenCalled();
    wait(1);
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
      node.title,
    );
    expect(tip()?.querySelector(".flow-hover-detail")?.textContent).toBe(
      node.detail,
    );
    expect(hover.onNodeHover).toHaveBeenLastCalledWith(node.id);
  });

  it("puts the box in the view, outside the moving world, with no title and no motion", () => {
    const { box } = hovered();
    restOn(box);
    wait(100);
    const el = tip();
    if (el === null) throw new Error("no hover box");
    expect(el.closest(".flow-view")).not.toBeNull();
    expect(el.closest(".flow-world")).toBeNull();
    expect(el.parentElement?.classList.contains("flow-view")).toBe(true);
    for (const part of [el, ...el.querySelectorAll("*")]) {
      expect(part.hasAttribute("title")).toBe(false);
      expect((part as HTMLElement).style.transition ?? "").toBe("");
      expect((part as HTMLElement).style.animation ?? "").toBe("");
    }
    expect(el.getAttribute("aria-live")).toBeNull();
    const rule = /\.flow-hover\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(rule).toMatch(/pointer-events:\s*none/);
    // Its own width, capped, wherever it is placed: never squeezed by the
    // view's edge into a column, so its measured size holds at every place.
    expect(rule).toMatch(/(^|[;\s])width:\s*max-content/);
  });

  it("moves, picks and draws nothing new while it rests and shows", () => {
    const { box, calls, view } = hovered();
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style.transform;
    const places = () =>
      [...view.container.querySelectorAll<HTMLElement>("[data-flow-node]")].map(
        (el) => el.getAttribute("style"),
      );
    const before = { world: world(), places: places() };
    restOn(box);
    fireEvent.pointerMove(box, { pointerType: "mouse" });
    wait(150);
    runFrames();
    expect(tip()).not.toBeNull();
    expect(world()).toBe(before.world);
    expect(places()).toEqual(before.places);
    for (const call of Object.values(calls))
      expect(call).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(document.body);
  });

  it("opens for a mouse or a pen, never for a finger", () => {
    const cases: [string, boolean][] = [
      ["mouse", true],
      ["pen", true],
      ["touch", false],
    ];
    for (const [pointerType, opens] of cases) {
      const { box, hover } = hovered();
      restOn(box, pointerType);
      fireEvent.pointerMove(box, { pointerType });
      wait(500);
      expect(tip() !== null, pointerType).toBe(opens);
      expect(hover.onNodeHover.mock.calls.length > 0, pointerType).toBe(opens);
      cleanup();
    }
  });

  it("goes on leave, a press, the wheel, a pan, a zoom and Esc", () => {
    const ends: [string, (made: ReturnType<typeof hovered>) => void][] = [
      ["leave the surface", ({ surface }) => fireEvent.pointerLeave(surface)],
      [
        "onto the background",
        ({ view }) =>
          restOn(view.container.querySelector(".flow-view") as Element),
      ],
      [
        "a press, its chain held lit until its click",
        ({ box }) => {
          fireEvent.pointerDown(box, { pointerType: "mouse" });
          fireEvent.pointerUp(box, { pointerType: "mouse" });
          fireEvent.click(box, { detail: 1 });
        },
      ],
      ["the wheel", ({ surface }) => fireEvent.wheel(surface, { deltaY: 40 })],
      [
        "a pan by key",
        ({ surface }) =>
          fireEvent.keyDown(surface, { key: "ArrowLeft", shiftKey: true }),
      ],
      [
        "a zoom by key",
        ({ surface }) => fireEvent.keyDown(surface, { key: "+" }),
      ],
      ["Esc", ({ surface }) => fireEvent.keyDown(surface, { key: "Escape" })],
    ];
    for (const [name, end] of ends) {
      const made = hovered();
      restOn(made.box);
      wait(100);
      expect(tip(), name).not.toBeNull();
      end(made);
      expect(tip(), name).toBeNull();
      expect(made.hover.onHoverEnd, name).toHaveBeenCalledTimes(1);
      cleanup();
    }
  });

  it("keeps a chain lit by the hover through a press on its box: no dark frame before the click selects", () => {
    // As the panes do: nothing picked, so the hovered box's chain is lit.
    const bench = benchGraph(12, 3);
    const layout = levelLayout(bench.graph, { blockHeader: 24 });
    const node = bench.nodes.find((n) => n.detail !== undefined);
    if (node === undefined) throw new Error("no box with a detail line");
    const onNodeClick = vi.fn();
    function Pane() {
      const [hoveredId, setHoveredId] = useState<string | null>(null);
      return (
        <div style={{ width: 1200, height: 800 }}>
          <FlowSurface
            layout={layout}
            boxWidth={bench.width}
            boxHeight={bench.height}
            nodes={bench.nodes}
            edges={bench.edges}
            label="Board flow"
            lit={hoveredId === null ? null : new Set([hoveredId])}
            dimmed={hoveredId !== null}
            onNodeClick={onNodeClick}
            onNodeDoubleClick={vi.fn()}
            onNodePin={vi.fn()}
            onNodeStep={vi.fn()}
            onUnpin={vi.fn()}
            onClearSelection={vi.fn()}
            onBackgroundClick={vi.fn()}
            onNodeHover={setHoveredId}
            onHoverEnd={() => setHoveredId(null)}
          />
        </div>
      );
    }
    const view = render(<Pane />);
    const box = view.container.querySelector<HTMLElement>(
      `[data-flow-node="${bench.nodes.indexOf(node)}"]`,
    );
    if (box === null) throw new Error("box not drawn");
    const litSet = () =>
      [...view.container.querySelectorAll("[data-flow-node][data-lit]")].map(
        (el) => el.getAttribute("data-flow-node"),
      );
    // The key keeps its rows while the hover's chain is held by a press.
    const keyLit = () =>
      view.container.querySelector('[data-key-style="lit"]') !== null;
    restOn(box);
    wait(100);
    const lit = litSet();
    expect(lit).toEqual([box.getAttribute("data-flow-node")]);
    expect(keyLit()).toBe(false);
    // A press on the title that ends on the box's edge is one press on the
    // box: its click picks it.
    const part = box.querySelector(".flow-box-title");
    if (part === null) throw new Error("box has no title");
    fireEvent.pointerDown(part, { pointerType: "mouse", button: 0 });
    // The box of words goes with the press; the chain stays lit.
    expect(tip()).toBeNull();
    expect(litSet()).toEqual(lit);
    expect(keyLit()).toBe(false);
    fireEvent.pointerUp(box, { pointerType: "mouse", button: 0 });
    expect(litSet()).toEqual(lit);
    expect(keyLit()).toBe(false);
    fireEvent.click(box, { detail: 1 });
    expect(onNodeClick).toHaveBeenCalledWith(node.id);
    // A press that pans lets the hover's chain go once it ends.
    restOn(box);
    wait(100);
    fireEvent.pointerDown(box, {
      pointerType: "mouse",
      button: 0,
      clientX: 10,
      clientY: 10,
    });
    fireEvent.pointerMove(box, {
      pointerType: "mouse",
      clientX: 200,
      clientY: 10,
    });
    expect(litSet()).toEqual(lit);
    expect(keyLit()).toBe(false);
    fireEvent.pointerUp(box, {
      pointerType: "mouse",
      button: 0,
      clientX: 200,
      clientY: 10,
    });
    expect(litSet()).toEqual([]);
    expect(keyLit()).toBe(false);
  });

  it("tells the hover's end when the surface goes during a press", () => {
    const made = hovered();
    restOn(made.box);
    wait(100);
    fireEvent.pointerDown(made.box, { pointerType: "mouse", button: 0 });
    expect(made.hover.onHoverEnd).not.toHaveBeenCalled();
    made.view.unmount();
    expect(made.hover.onHoverEnd).toHaveBeenCalledTimes(1);
  });

  it("tells the hover's end when a context menu takes the press's click", () => {
    const cases: [string, Record<string, unknown>][] = [
      ["a pen's press and hold", { pointerType: "pen", button: 0 }],
      [
        "a mouse's ctrl-click",
        { pointerType: "mouse", button: 0, ctrlKey: true },
      ],
    ];
    for (const [name, init] of cases) {
      const made = hovered();
      restOn(made.box, init.pointerType as string);
      wait(100);
      fireEvent.pointerDown(made.box, init);
      expect(made.hover.onHoverEnd, name).not.toHaveBeenCalled();
      fireEvent.contextMenu(made.box, init);
      fireEvent.pointerUp(made.box, init);
      // No click comes after a context menu.
      expect(made.hover.onHoverEnd, name).toHaveBeenCalledTimes(1);
      cleanup();
    }
  });

  it("lets a press go that leaves the surface before it pans, and hovers again", () => {
    const { box, surface, hover } = hovered();
    restOn(box);
    wait(100);
    const press = { pointerType: "mouse", button: 0, pointerId: 1 };
    fireEvent.pointerDown(box, press);
    // Under the pan's slop nothing holds the pointer, so its release lands
    // outside the surface, where the surface never hears it.
    fireEvent.pointerLeave(surface, press);
    expect(hover.onHoverEnd).toHaveBeenCalledTimes(1);
    restOn(box);
    wait(100);
    expect(tip()).not.toBeNull();
    expect(hover.onNodeHover).toHaveBeenCalledTimes(2);
  });

  it("keeps a held press that leaves and comes back panning, with no rest", () => {
    const { box, surface, hover, view } = hovered();
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style.transform;
    const press = { pointerType: "mouse", button: 0, pointerId: 1, buttons: 1 };
    fireEvent.pointerDown(box, { ...press, clientX: 10, clientY: 10 });
    // The button is still down: the press goes on outside and comes back.
    fireEvent.pointerLeave(surface, press);
    restOn(box);
    wait(100);
    expect(tip()).toBeNull();
    expect(hover.onNodeHover).not.toHaveBeenCalled();
    const before = world();
    fireEvent.pointerMove(box, { ...press, clientX: 200, clientY: 10 });
    runFrames();
    expect(world()).not.toBe(before);
  });

  it("keeps a captured pan going when it crosses the surface's edge", () => {
    const { box, surface, view } = hovered();
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style.transform;
    surface.hasPointerCapture = () => true;
    const press = { pointerType: "mouse", button: 0, pointerId: 1, buttons: 1 };
    fireEvent.pointerDown(box, { ...press, clientX: 10, clientY: 10 });
    fireEvent.pointerMove(box, { ...press, clientX: 200, clientY: 10 });
    runFrames();
    const mid = world();
    // The capture alone holds the press, whatever buttons the leave reports.
    fireEvent.pointerLeave(surface, { ...press, buttons: 0 });
    fireEvent.pointerMove(surface, { ...press, clientX: 400, clientY: 10 });
    runFrames();
    expect(world()).not.toBe(mid);
  });

  it("shows nothing when the pointer leaves before the rest is done", () => {
    const { box, surface, hover } = hovered();
    restOn(box);
    wait(60);
    fireEvent.pointerLeave(surface);
    wait(200);
    expect(tip()).toBeNull();
    expect(hover.onNodeHover).not.toHaveBeenCalled();
    expect(hover.onHoverEnd).not.toHaveBeenCalled();
  });

  it("starts the rest again on another box", () => {
    const { bench, box, view } = hovered();
    const other = view.container.querySelector<HTMLElement>(
      `[data-flow-node]:not([data-flow-node="${box.getAttribute("data-flow-node")}"])`,
    );
    if (other === null) throw new Error("one box only");
    restOn(box);
    wait(60);
    restOn(other);
    wait(60);
    expect(tip()).toBeNull();
    wait(40);
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
      bench.nodes[Number(other.getAttribute("data-flow-node"))].title,
    );
  });

  it("closes on Esc first and does nothing else on that press", () => {
    const { box, surface, calls } = hovered({ selected: "n1", pinned: "n1" });
    restOn(box);
    wait(100);
    fireEvent.keyDown(surface, { key: "Escape" });
    expect(tip()).toBeNull();
    expect(calls.onUnpin).not.toHaveBeenCalled();
    expect(calls.onClearSelection).not.toHaveBeenCalled();
    fireEvent.keyDown(surface, { key: "Escape" });
    expect(calls.onUnpin).toHaveBeenCalledTimes(1);
  });

  it("closes on Esc wherever the keys are, and does nothing else on that press", () => {
    const { box, calls, hover } = hovered({ selected: "n1", pinned: "n1" });
    restOn(box);
    wait(100);
    expect(document.activeElement).toBe(document.body);
    expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(false);
    expect(tip()).toBeNull();
    expect(hover.onHoverEnd).toHaveBeenCalledTimes(1);
    expect(calls.onUnpin).not.toHaveBeenCalled();
    expect(calls.onClearSelection).not.toHaveBeenCalled();
    // With no box shown, Esc is left to whoever has the keys.
    expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(true);
  });

  it("leaves an Esc to a field outside it, to a composition and to a hidden surface", () => {
    const { box, view, hover } = hovered();
    const field = document.createElement("input");
    document.body.append(field);
    try {
      restOn(box);
      wait(100);
      expect(tip()).not.toBeNull();
      const cases: [string, () => boolean][] = [
        [
          "a field outside the surface has the keys",
          () => {
            field.focus();
            return fireEvent.keyDown(field, { key: "Escape" });
          },
        ],
        [
          "the Esc ends a composition",
          () => {
            field.blur();
            return fireEvent.keyDown(document.body, {
              key: "Escape",
              keyCode: 229,
            });
          },
        ],
        [
          "the surface is hidden behind another tab",
          () => {
            view.container.hidden = true;
            try {
              return fireEvent.keyDown(document.body, { key: "Escape" });
            } finally {
              view.container.hidden = false;
            }
          },
        ],
      ];
      for (const [name, press] of cases) {
        expect(press(), name).toBe(true);
        expect(tip(), name).not.toBeNull();
      }
      expect(hover.onHoverEnd).not.toHaveBeenCalled();
    } finally {
      field.remove();
    }
  });

  it("goes when a new drawing comes", () => {
    const { box, layout, bench, view, calls, hover } = hovered();
    restOn(box);
    wait(100);
    const next = levelLayout(bench.graph, { blockHeader: 24 });
    expect(next).not.toBe(layout);
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          layout={next}
          boxWidth={bench.width}
          boxHeight={bench.height}
          nodes={bench.nodes}
          edges={bench.edges}
          label="Board flow"
          {...calls}
          {...hover}
        />
      </div>,
    );
    expect(tip()).toBeNull();
    expect(hover.onHoverEnd).toHaveBeenCalledTimes(1);
  });

  it("leaves no timer behind when the surface goes", () => {
    const { box, view, hover } = hovered();
    restOn(box);
    view.unmount();
    wait(500);
    expect(hover.onNodeHover).not.toHaveBeenCalled();
  });

  it("shows the same box for a box that has the keys, after the same rest, and goes on blur", () => {
    const { box, node, hover, surface } = hovered();
    // Tab gives the keys: the browser rings the box as the keys' own.
    fireEvent.keyDown(surface, { key: "Tab" });
    act(() => box.focus());
    expect(box.matches(":focus-visible")).toBe(true);
    wait(99);
    expect(tip()).toBeNull();
    wait(1);
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
      node.title,
    );
    expect(hover.onNodeHover).toHaveBeenLastCalledWith(node.id);
    act(() => box.blur());
    expect(tip()).toBeNull();
    // The box's name already holds its title: nothing reads it twice.
    expect(box.getAttribute("aria-describedby")).toBeNull();
  });

  it("moves with the keys: a step hides the box at once and shows the next after its rest", () => {
    const { box, surface, calls } = hovered();
    fireEvent.keyDown(surface, { key: "Tab" });
    act(() => box.focus());
    wait(100);
    const was = tip()?.querySelector(".flow-hover-title")?.textContent;
    expect(was).toBeTruthy();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(calls.onNodeStep).toHaveBeenCalledTimes(1);
    expect(tip()).toBeNull();
    wait(100);
    expect(document.activeElement).not.toBe(box);
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).not.toBe(
      was,
    );
  });

  it("keeps the keys' box while a pointer leaves or crosses the background", () => {
    const moves: [string, (made: ReturnType<typeof hovered>) => void][] = [
      ["leave the surface", ({ surface }) => fireEvent.pointerLeave(surface)],
      [
        "onto the background",
        ({ view }) =>
          restOn(view.container.querySelector(".flow-view") as Element),
      ],
    ];
    for (const [name, step] of moves) {
      const made = hovered();
      fireEvent.keyDown(made.surface, { key: "Tab" });
      act(() => made.box.focus());
      wait(100);
      expect(tip(), name).not.toBeNull();
      step(made);
      wait(200);
      expect(tip(), name).not.toBeNull();
      cleanup();
    }
  });

  it("shows the keys' box after a right click whose release never came", () => {
    const { box, surface } = hovered();
    fireEvent.pointerDown(surface, { pointerType: "mouse", button: 2 });
    // Tab is pressed outside the surface, so the surface sees no key first.
    fireEvent.keyDown(document.body, { key: "Tab" });
    act(() => box.focus());
    wait(100);
    expect(tip()).not.toBeNull();
  });

  it("shows nothing for a box a press gave the keys to", () => {
    const { box } = hovered();
    fireEvent.pointerDown(box, { pointerType: "mouse" });
    act(() => box.focus());
    fireEvent.pointerUp(box, { pointerType: "mouse" });
    wait(200);
    expect(tip()).toBeNull();
  });

  it("finds the box under a resting mouse on the zoomed-out canvas, once per frame", () => {
    const onNodeHover = vi.fn();
    const made = setup({ onNodeHover }, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "0" });
    const canvas = made.view.container.querySelector("canvas.flow-overview");
    if (canvas === null) throw new Error("no canvas");
    const b = made.bench.nodes.length - 1;
    const cam = fitCamera(made.layout.width, made.layout.height, 1200, 800, 32);
    const at = {
      clientX: cam.x + (made.layout.x[b] + made.bench.width[b] / 2) * cam.k,
      clientY: cam.y + (made.layout.y[b] + made.bench.height[b] / 2) * cam.k,
      pointerType: "mouse",
    };
    fireEvent.pointerMove(canvas, at);
    fireEvent.pointerMove(canvas, at);
    wait(100);
    // Nothing is looked up until the frame comes.
    expect(tip()).toBeNull();
    runFrames();
    wait(60);
    fireEvent.pointerMove(canvas, at);
    runFrames();
    wait(40);
    expect(tip()?.querySelector(".flow-hover-title")?.textContent).toBe(
      made.bench.nodes[b].title,
    );
    expect(onNodeHover).toHaveBeenLastCalledWith(made.bench.nodes[b].id);
    // Off every box: it goes.
    fireEvent.pointerMove(canvas, {
      clientX: 1,
      clientY: 1,
      pointerType: "mouse",
    });
    runFrames();
    expect(tip()).toBeNull();
  });
});

describe("FlowSurface reveal", () => {
  /** The camera, read off the drawing. */
  const camOf = (container: HTMLElement) => {
    const t =
      container.querySelector<HTMLElement>(".flow-world")?.style.transform ??
      "";
    const m =
      /translate\(([-\d.e]+)px, ([-\d.e]+)px\) scale\(([-\d.e]+)\)/.exec(t);
    if (m === null) throw new Error(t);
    return { x: Number(m[1]), y: Number(m[2]), k: Number(m[3]) };
  };

  it("moves the camera the least that shows a box whole by edge, and centres it without, at the same zoom", () => {
    for (const edge of [true, false]) {
      const { bench, layout, view } = setup();
      const surface = screen.getByRole("region", { name: "Board flow" });
      const box = 0;
      const id = bench.nodes[box].id;
      // Pan until the box is cut off at the left edge.
      for (
        let i = 0;
        i < 40 &&
        camOf(view.container).x + layout.x[box] * camOf(view.container).k >= 0;
        i += 1
      )
        fireEvent.keyDown(surface, { key: "ArrowRight", shiftKey: true });
      const before = camOf(view.container);
      const x0 = before.x + layout.x[box] * before.k;
      expect(x0).toBeLessThan(0);
      const onRevealed = vi.fn();
      const props = {
        layout,
        boxWidth: bench.width,
        boxHeight: bench.height,
        nodes: bench.nodes,
        edges: bench.edges,
        blockHeaders: Array.from(
          { length: layout.blockStart.length - 1 },
          (_, b) => `Chain ${b + 1}`,
        ),
        label: "Board flow",
        onNodeClick: vi.fn(),
        onNodeDoubleClick: vi.fn(),
        onNodePin: vi.fn(),
        onNodeStep: vi.fn(),
        onUnpin: vi.fn(),
        onClearSelection: vi.fn(),
        onBackgroundClick: vi.fn(),
        onRevealed,
      };
      view.rerender(
        <div style={{ width: 1200, height: 800 }}>
          <FlowSurface {...props} reveal={{ id, seq: 1, focus: false, edge }} />
        </div>,
      );
      const after = camOf(view.container);
      expect(onRevealed).toHaveBeenCalledWith(1);
      expect(after.k).toBe(before.k);
      if (edge) {
        // Its left edge 32 px in; the other axis, in view, stays.
        expect(after.x + layout.x[box] * after.k).toBeCloseTo(32, 5);
        expect(after.y).toBe(before.y);
      } else {
        const cx = after.x + (layout.x[box] + bench.width[box] / 2) * after.k;
        const cy = after.y + (layout.y[box] + bench.height[box] / 2) * after.k;
        expect(cx).toBeCloseTo(600, 5);
        expect(cy).toBeCloseTo(400, 5);
      }
      expect(document.activeElement).not.toBe(
        view.container.querySelector(`[data-flow-node="${box}"]`),
      );
      // A box wholly in view: an edge ask moves nothing.
      if (edge) {
        view.rerender(
          <div style={{ width: 1200, height: 800 }}>
            <FlowSurface
              {...props}
              reveal={{ id, seq: 2, focus: false, edge: true }}
            />
          </div>,
        );
        expect(camOf(view.container)).toEqual(after);
        expect(onRevealed).toHaveBeenLastCalledWith(2);
        // A box the layout lacks is let go by an edge ask, and moves nothing.
        view.rerender(
          <div style={{ width: 1200, height: 800 }}>
            <FlowSurface
              {...props}
              reveal={{ id: "no-such-box", seq: 3, focus: false, edge: true }}
            />
          </div>,
        );
        expect(camOf(view.container)).toEqual(after);
        expect(onRevealed).toHaveBeenLastCalledWith(3);
      }
      cleanup();
    }
  });

  it("shows whole by edge a box that fits the view only without the margin", () => {
    const { bench, layout, view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const box = 0;
    const { k } = camOf(view.container);
    // Taller than the view less both margins, shorter than the view.
    const boxHeight = Float64Array.from(bench.height);
    boxHeight[box] = 780 / k;
    const props = {
      layout,
      boxWidth: bench.width,
      boxHeight,
      nodes: bench.nodes,
      edges: bench.edges,
      label: "Board flow",
      onNodeClick: vi.fn(),
      onNodeDoubleClick: vi.fn(),
      onNodePin: vi.fn(),
      onNodeStep: vi.fn(),
      onUnpin: vi.fn(),
      onClearSelection: vi.fn(),
      onBackgroundClick: vi.fn(),
    };
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface {...props} />
      </div>,
    );
    const top = () =>
      camOf(view.container).y + layout.y[box] * camOf(view.container).k;
    for (let i = 0; i < 40 && top() >= 0; i += 1)
      fireEvent.keyDown(surface, { key: "ArrowDown", shiftKey: true });
    expect(top()).toBeLessThan(0);
    view.rerender(
      <div style={{ width: 1200, height: 800 }}>
        <FlowSurface
          {...props}
          reveal={{ id: bench.nodes[box].id, seq: 1, focus: false, edge: true }}
        />
      </div>,
    );
    const after = camOf(view.container);
    const y0 = after.y + layout.y[box] * after.k;
    expect(after.k).toBe(k);
    expect(y0).toBeGreaterThanOrEqual(0);
    expect(y0 + boxHeight[box] * after.k).toBeLessThanOrEqual(800);
  });
  it("keeps a box an edge reveal showed in view when the narrow band's strip then takes its height, unless the camera moved since", () => {
    const STRIP = 40;
    for (const panned of [false, true]) {
      vi.stubGlobal("ResizeObserver", sizedObserver(390, 844));
      try {
        const { bench, layout, view } = setup();
        const surface = screen.getByRole("region", { name: "Board flow" });
        const pane = view.container.querySelector<HTMLElement>(".flow-view");
        if (pane === null) throw new Error("no view");
        // The strip is laid out under the drawing and takes its height from it.
        const stripShown = () =>
          view.container.querySelector(".flow-strip-row") !== null;
        Object.defineProperty(pane, "clientWidth", { get: () => 390 });
        Object.defineProperty(pane, "clientHeight", {
          get: () => 844 - (stripShown() ? STRIP : 0),
        });
        const box = 0;
        const id = bench.nodes[box].id;
        const bottom = () => {
          const c = camOf(view.container);
          return c.y + (layout.y[box] + bench.height[box]) * c.k;
        };
        for (let i = 0; i < 60 && bottom() <= 844; i += 1)
          fireEvent.keyDown(surface, { key: "ArrowUp", shiftKey: true });
        expect(bottom()).toBeGreaterThan(844);
        const props = {
          layout,
          boxWidth: bench.width,
          boxHeight: bench.height,
          nodes: bench.nodes,
          edges: bench.edges,
          label: "Board flow",
          onNodeClick: vi.fn(),
          onNodeDoubleClick: vi.fn(),
          onNodePin: vi.fn(),
          onNodeStep: vi.fn(),
          onUnpin: vi.fn(),
          onClearSelection: vi.fn(),
          onBackgroundClick: vi.fn(),
        };
        // The room's edge reveal comes a commit before the selection does.
        view.rerender(
          <div style={{ width: 390, height: 844 }}>
            <FlowSurface
              {...props}
              reveal={{ id, seq: 1, focus: false, edge: true }}
            />
          </div>,
        );
        expect(stripShown(), "no strip yet").toBe(false);
        expect(bottom()).toBeCloseTo(844 - 32, 5);
        if (panned)
          fireEvent.keyDown(surface, { key: "ArrowDown", shiftKey: true });
        const before = camOf(view.container);
        view.rerender(
          <div style={{ width: 390, height: 844 }}>
            <FlowSurface
              {...props}
              selected={id}
              reveal={{ id, seq: 1, focus: false, edge: true }}
            />
          </div>,
        );
        expect(stripShown(), "the strip").toBe(true);
        if (panned) {
          // The person's pan wins: the camera stays where it was left.
          expect(camOf(view.container), "panned").toEqual(before);
        } else {
          expect(camOf(view.container).k).toBe(before.k);
          expect(bottom()).toBeLessThanOrEqual(844 - STRIP);
        }
      } finally {
        cleanup();
        vi.stubGlobal("ResizeObserver", FixedResizeObserver);
      }
    }
  });
});
