import { describe, expect, it } from "vitest";
import {
  comparisonLinks,
  comparisonNodes,
  comparisonView,
  inspectChain,
} from "./inspectionComparisonData";
import { toGraphology } from "./toGraphology";

describe("illustrative inspection chain", () => {
  it("keeps goal, child work, relied-on function and called function in order", () => {
    expect([...inspectChain("goal", "dependencies", "all")]).toEqual([
      ["work", 1],
      ["inspect", 2],
      ["neighbors", 3],
    ]);
    expect([...inspectChain("goal", "dependencies", 1)]).toEqual([["work", 1]]);
    expect([...inspectChain("goal", "dependencies", 2)]).toEqual([
      ["work", 1],
      ["inspect", 2],
    ]);
  });
  it("reverses the semantic chain without treating references or waits as dependencies", () => {
    expect([...inspectChain("neighbors", "dependants", "all")]).toEqual([
      ["inspect", 1],
      ["work", 2],
      ["goal", 3],
    ]);
    expect([...inspectChain("work", "dependencies", "all")]).toEqual([
      ["inspect", 1],
      ["neighbors", 2],
    ]);
    expect([...inspectChain("goal", "children", "all")]).toEqual([["work", 1]]);
    expect([...inspectChain("work", "children", "all")]).toEqual([]);
    expect(
      comparisonLinks
        .filter((link) => link.from === "work")
        .map((link) => link.relationship),
    ).toEqual(["relies on", "reference", "blocked by"]);
  });
  it("retains every illustrative node and connection in the actual graph builder", () => {
    const graph = toGraphology(comparisonView);
    expect(graph.nodes()).toEqual(comparisonNodes.map((node) => node.id));
    expect(graph.size).toBe(5);
    expect(graph.getAttribute("droppedEdges")).toBe(0);
    expect(graph.outNeighbors("work").sort()).toEqual([
      "inspect",
      "reference",
      "wait",
    ]);
  });
});
