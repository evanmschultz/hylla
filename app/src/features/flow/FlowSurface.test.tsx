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
import {
  afterAll,
  afterEach,
  beforeAll,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { benchGraph } from "./benchGraph";
import { FlowSurface, type FlowSurfaceProps } from "./FlowSurface";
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

  it("draws a wait edge dashed, in its own class", () => {
    const { bench, view } = setup();
    const waits = bench.edges.filter((e) => e.kind === "wait").length;
    expect(waits).toBeGreaterThan(0);
    expect(
      view.container.querySelectorAll("path.flow-line--wait"),
    ).toHaveLength(waits);
    expect(flowCss).toMatch(/\.flow-line--wait\s*\{[^}]*stroke-dasharray/);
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

  it("has no hover listener and no title tooltip anywhere", () => {
    const { view } = setup();
    for (const el of view.container.querySelectorAll("*")) {
      expect(el.hasAttribute("title")).toBe(false);
      expect(el.querySelector(":scope > title")).toBeNull();
    }
    expect(flowSurfaceSource).not.toMatch(
      /on(Mouse|Pointer)(Enter|Leave|Over|Out)|"mouse(over|enter|out|leave)"|"pointer(over|enter|out|leave)"/,
    );
    expect(flowCss).not.toMatch(/:hover/);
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

  it("pans by the arrow keys and zooms by plus and minus", () => {
    const { view } = setup();
    const surface = screen.getByRole("region", { name: "Board flow" });
    const world = () =>
      view.container.querySelector<HTMLElement>(".flow-world")?.style
        .transform ?? "";
    const before = world();
    fireEvent.keyDown(surface, { key: "ArrowLeft" });
    expect(world()).not.toBe(before);
    const panned = world();
    fireEvent.keyDown(surface, { key: "+" });
    expect(world()).not.toBe(panned);
    fireEvent.keyDown(surface, { key: "0" });
    expect(world()).toBe(before);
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
  it("clips its overflow, so a box that has the keys past the edge never scrolls it", () => {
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
      fireEvent.keyDown(surface, { key: "ArrowRight" });
    for (let i = 0; i < 60; i += 1)
      fireEvent.keyDown(surface, { key: "ArrowDown" });
    const kept = view.container.querySelector(`[data-flow-node="${node}"]`);
    expect(kept).not.toBeNull();
    expect(surface.scrollLeft).toBe(0);
    expect(surface.scrollTop).toBe(0);
    // Once the keys leave the surface, the box is no longer kept.
    fireEvent.blur(box, { relatedTarget: null });
    fireEvent.keyDown(surface, { key: "ArrowRight" });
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

  it("reads the canvas's colours once per theme and size, not on every frame", () => {
    setup({}, { count: 3000, levels: 30 });
    const surface = screen.getByRole("region", { name: "Board flow" });
    fireEvent.keyDown(surface, { key: "0" });
    runFrames();
    const read = vi.spyOn(window, "getComputedStyle");
    try {
      for (let i = 0; i < 5; i += 1) {
        fireEvent.keyDown(surface, { key: "ArrowLeft" });
        runFrames();
      }
      expect(read).not.toHaveBeenCalled();
    } finally {
      read.mockRestore();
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

  it("tells a screen reader which box is selected and which is pinned", () => {
    const { bench, view } = setup({ selected: "n0", pinned: "n4" });
    const box = (id: string) =>
      view.container.querySelector(
        `[data-flow-node="${bench.nodes.findIndex((n) => n.id === id)}"]`,
      );
    const title = (id: string) => bench.nodes.find((n) => n.id === id)?.title;
    expect(box("n0")?.getAttribute("aria-pressed")).toBe("false");
    expect(box("n0")?.getAttribute("aria-current")).toBe("true");
    expect(box("n0")?.getAttribute("aria-label")).toBe(
      `${title("n0")}, selected`,
    );
    expect(box("n4")?.getAttribute("aria-pressed")).toBe("true");
    expect(box("n4")?.hasAttribute("aria-current")).toBe(false);
    expect(box("n4")?.getAttribute("aria-label")).toBe(
      `${title("n4")}, pinned`,
    );
    expect(box("n1")?.getAttribute("aria-pressed")).toBe("false");
    expect(box("n1")?.getAttribute("aria-label")).toBe(title("n1"));
    cleanup();
    const both = setup({ selected: "n4", pinned: "n4" });
    const n4 = both.view.container.querySelector(
      `[data-flow-node="${bench.nodes.findIndex((n) => n.id === "n4")}"]`,
    );
    expect(n4?.getAttribute("aria-label")).toBe(
      `${title("n4")}, selected, pinned`,
    );
    expect(n4?.getAttribute("aria-pressed")).toBe("true");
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
    fireEvent.keyDown(surface, { key: "ArrowLeft" });
    expect(screen.getByRole("status")).toBe(status);
    expect(status.textContent).toBe("3 edges drawn straight; 1 not drawn");
  });

  it("says nothing when every edge is routed", () => {
    setup();
    expect(screen.getByRole("status").textContent).toBe("");
  });
});
