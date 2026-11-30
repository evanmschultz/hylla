import { describe, expect, it } from "vitest";
import { graphRendererConfig } from "./rendererConfig";
import { SPACE_SIZE } from "./toCosmos";

describe("graphRendererConfig", () => {
  it("pins every static renderer setting", () => {
    expect(graphRendererConfig({ total: 10 })).toEqual({
      enableSimulation: true,
      enableSimulationDuringZoom: false,
      spaceSize: SPACE_SIZE,
      randomSeed: "hylla-graph",
      simulationCollision: 0.7,
      simulationCollisionPadding: 1,
      rescalePositions: false,
      transitionDuration: 0,
      fitViewOnInit: true,
      fitViewDelay: 0,
      fitViewDuration: 0,
      enableZoom: true,
      enableDrag: false,
      renderHoveredPointRing: false,
      hoveredPointCursor: "auto",
    });
  });

  it("gives the same settings for any graph size today", () => {
    expect(graphRendererConfig({ total: 0 })).toEqual(
      graphRendererConfig({ total: 100000 }),
    );
  });
});
