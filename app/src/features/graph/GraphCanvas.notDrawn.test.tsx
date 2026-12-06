// @vitest-environment jsdom

/**
 * The map's status box counts the edges left out with the packages: the
 * total not drawn and the lines by reason add up.
 */

import type { GraphExclusions } from "@/lib/hylla";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { EdgesByReason, KindsNotDrawn, notDrawnEdgeCount } from "./GraphCanvas";

afterEach(cleanup);

const exclusions = (
  filtered: number,
  unresolved: number,
  leftOut: number,
): GraphExclusions => ({
  nodes: 0,
  nodes_by_kind: {},
  edges_dangling_filtered: filtered,
  edges_dangling_unresolved: unresolved,
  edges_left_out: leftOut,
});

describe("the edges not drawn", () => {
  it("count the edges left out with the packages", () => {
    const cases: [string, number, GraphExclusions | null, number][] = [
      ["no view yet", 0, null, 0],
      ["dropped only", 3, exclusions(2, 1, 0), 3],
      ["left out only", 0, exclusions(0, 0, 4), 4],
      ["both", 3, exclusions(2, 1, 4), 7],
    ];
    for (const [name, dropped, excluded, total] of cases)
      expect(notDrawnEdgeCount(dropped, excluded), name).toBe(total);
  });

  it("say each reason on its own line, and the lines add up to the total", () => {
    const excluded = exclusions(2, 1, 4);
    render(<EdgesByReason excluded={excluded} />);
    const line = (id: string) =>
      screen.getByTestId(`graph-not-drawn-edges-${id}`).textContent;
    expect(line("filtered")).toBe("an end was filtered out2");
    expect(line("unresolved")).toBe("an end was never read1");
    expect(line("left-out")).toBe("to background packages4");
    const sum = ["filtered", "unresolved", "left-out"]
      .map((id) => Number(line(id)?.match(/\d+$/)?.[0]))
      .reduce((a, b) => a + b, 0);
    // The canvas dropped the two dangling buckets: 2 + 1.
    expect(sum).toBe(notDrawnEdgeCount(3, excluded));
  });

  it("read a missing left-out count as none", () => {
    const { edges_left_out: _gone, ...older } = exclusions(2, 1, 0);
    const excluded = older as unknown as GraphExclusions;
    render(<EdgesByReason excluded={excluded} />);
    expect(
      screen.getByTestId("graph-not-drawn-edges-left-out").textContent,
    ).toBe("to background packages0");
    expect(notDrawnEdgeCount(3, excluded)).toBe(3);
  });

  it("name the background kinds not drawn, each with its count", () => {
    render(
      <KindsNotDrawn
        byKind={[
          ["deps.package", 3],
          ["deps.lockfile", 1],
        ]}
      />,
    );
    const box = screen.getByTestId("graph-not-drawn-kinds");
    expect(box.querySelector("p")?.textContent).toBe("Background kinds:");
    expect([...box.querySelectorAll("li")].map((li) => li.textContent)).toEqual(
      ["package3", "lockfile1"],
    );
  });
});
