// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { benchGraph } from "./benchGraph";
import { FlowSurface, type FlowSurfaceProps, steepStep } from "./FlowSurface";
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

beforeAll(() => {
  vi.stubGlobal("ResizeObserver", FixedResizeObserver);
  // jsdom draws nothing; the surface reads colours without a canvas.
  HTMLCanvasElement.prototype.getContext = (() => null) as never;
});

afterEach(() => {
  cleanup();
});

function setup(overrides: Partial<FlowSurfaceProps> = {}) {
  const bench = benchGraph(12, 3);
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

describe("steepStep", () => {
  it("turns near its start, crosses in the middle of the gap and ends level with its end", () => {
    const d = steepStep(100, 0, 164, 500, true);
    const p = pairs(d);
    // Every point stays between the two ends.
    for (const [x, y] of p) {
      expect(x).toBeGreaterThanOrEqual(100);
      expect(x).toBeLessThanOrEqual(164);
      expect(y).toBeGreaterThanOrEqual(0);
      expect(y).toBeLessThanOrEqual(500);
    }
    // The straight run across sits in the middle of the gap.
    const line = d.slice(d.indexOf("L") + 1).split("C")[0];
    expect(pairs(line)[0]).toEqual([132, 468]);
    // It ends at the end, its last control level with it, so an arrow there points along.
    expect(p[p.length - 1]).toEqual([164, 500]);
    expect(p[p.length - 2][1]).toBe(500);
  });

  it("swaps the axes for a flow that runs down, and goes either way across", () => {
    const p = pairs(steepStep(500, 100, 0, 164, false));
    expect(p[p.length - 1]).toEqual([0, 164]);
    expect(p[2]).toEqual([468, 132]);
  });
});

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
    fireEvent.click(box);
    expect(calls.onNodeClick).not.toHaveBeenCalled();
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
    expect(flowSurfaceSource).not.toMatch(
      /transition|animate\(|requestAnimationFrame/,
    );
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
});
