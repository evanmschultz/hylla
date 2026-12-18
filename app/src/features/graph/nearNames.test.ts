// @vitest-environment jsdom

/**
 * A pick on a hub measures only the names the label pick draws for it, in
 * one batch: one forced layout, however many neighbours the hub has.
 */

import type { Graph as Cosmos } from "@cosmos.gl/graph";
import Graph from "graphology";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NEAR_NAME_CAP, nearNames } from "./GraphCanvas";
import type { CosmosInput } from "./toCosmos";
import type { JsonGraph } from "./toGraphology";

afterEach(() => {
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

/** A hub at the centre of space with `count` named neighbours on a ring
 * around it, every one drawn and in view at the pick zoom. */
function hub(count: number): {
  graph: JsonGraph;
  input: CosmosInput;
  cosmos: Cosmos;
} {
  const graph: JsonGraph = new Graph();
  const total = count + 1;
  const indexToId: string[] = [];
  const idToIndex = new Map<string, number>();
  const positions = new Float32Array(total * 2);
  const pointLabels: string[] = [];
  const pointDegrees = new Int32Array(total);
  for (let i = 0; i < total; i += 1) {
    const id = i === 0 ? "hub" : `n${i}`;
    graph.addNode(id, {
      label: id,
      kind: "code.function_item",
      hasChildren: false,
      enriched: false,
    });
    indexToId.push(id);
    idToIndex.set(id, i);
    pointLabels.push(id);
    const angle = (i / total) * Math.PI * 2;
    positions[i * 2] = i === 0 ? 0 : Math.cos(angle) * 40;
    positions[i * 2 + 1] = i === 0 ? 0 : Math.sin(angle) * 40;
    pointDegrees[i] = i === 0 ? count : 1 + (i % 7);
  }
  for (let i = 1; i < total; i += 1)
    graph.addEdge("hub", `n${i}`, {
      edgeFamily: "depends_on",
      relationKind: "calls",
    });
  const input = {
    total,
    indexToId,
    idToIndex,
    pointSizes: new Float32Array(total).fill(4),
    pointLabels,
    pointDegrees,
  } as unknown as CosmosInput;
  const cosmos = {
    getPointPositions: () => positions,
    spaceToScreenRadius: (r: number) => r,
    getPointRadiusByIndex: () => 4,
  } as unknown as Cosmos;
  return { graph, input, cosmos };
}

/** The canvas host, with the names' layer beside it as the canvas has it. */
function host(): HTMLElement {
  const root = document.createElement("div");
  const canvas = document.createElement("div");
  const layer = document.createElement("div");
  layer.dataset.testid = "graph-labels";
  root.append(canvas, layer);
  document.body.append(root);
  return canvas;
}

describe("the names a pick keeps in sight", () => {
  it("measures at most the capped number of names, in one layout, on a hub of 5,000 neighbours", () => {
    const { graph, input, cosmos } = hub(5000);
    const canvas = host();
    // Every write to the page and every size read, in order: a read after a
    // write is a forced layout.
    const steps: ("write" | "read")[] = [];
    const append = Node.prototype.appendChild;
    vi.spyOn(Node.prototype, "appendChild").mockImplementation(function (
      this: Node,
      child,
    ) {
      steps.push("write");
      return append.call(this, child) as never;
    });
    const remove = Element.prototype.remove;
    vi.spyOn(Element.prototype, "remove").mockImplementation(function (
      this: Element,
    ) {
      steps.push("write");
      remove.call(this);
    });
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
      () => {
        steps.push("read");
        return new DOMRect(0, 0, 40, 14);
      },
    );
    const names = nearNames(cosmos, canvas, input, graph, 0, {
      scale: 3,
      kx: 1,
      ky: 1,
      target: { x: 400, y: 300 },
      width: 800,
      height: 600,
    });
    const reads = steps.filter((step) => step === "read").length;
    const layouts = steps.filter(
      (step, i) => step === "read" && steps[i - 1] === "write",
    ).length;
    const said = `${reads} reads, ${layouts} layouts`;
    expect(reads, said).toBeGreaterThan(0);
    expect(reads, said).toBeLessThanOrEqual(NEAR_NAME_CAP);
    expect(layouts, said).toBeLessThanOrEqual(1);
    expect(names.length).toBeLessThanOrEqual(NEAR_NAME_CAP);
    // The picked node's own name is always among them.
    expect(names.some((name) => name.dx === 0 && name.dy === 0)).toBe(true);
    // No probe is left in the names' layer.
    expect(canvas.parentElement?.querySelectorAll("span").length).toBe(0);
  });

  it("leaves out a neighbour that lies out of view at the pick zoom", () => {
    const { graph, input, cosmos } = hub(3);
    const positions = cosmos.getPointPositions() as unknown as Float32Array;
    // One neighbour lies far off: at zoom 3 it is thousands of pixels away.
    positions[2] = 5000;
    positions[3] = 0;
    const names = nearNames(cosmos, host(), input, graph, 0, {
      scale: 3,
      kx: 1,
      ky: 1,
      target: { x: 400, y: 300 },
      width: 800,
      height: 600,
    });
    expect(names.some((name) => name.dx === 5000)).toBe(false);
    expect(names.length).toBe(3);
  });
});
