import { describe, expect, it } from "vitest";
import {
  graphRendererConfig,
  linkFade,
  linksDuringGesture,
  sizeDependentForces,
} from "./rendererConfig";
import { SPACE_SIZE } from "./toCosmos";

const STATIC = {
  enableSimulation: false,
  enableSimulationDuringZoom: false,
  spaceSize: SPACE_SIZE,
  randomSeed: "hylla-graph",
  simulationRepulsion: 1.3,
  simulationLinkSpring: 0.9,
  simulationLinkDistance: 10,
  simulationFriction: 0.86,
  simulationCollision: 1,
  simulationCollisionPadding: 0.5,
  curvedLinks: true,
  linkVisibilityDistanceRange: [80, 900],
  linkVisibilityMinTransparency: 0.35,
  rescalePositions: false,
  transitionDuration: 0,
  fitViewOnInit: false,
  enableZoom: true,
  enableDrag: false,
  renderHoveredPointRing: false,
  hoveredPointCursor: "auto",
};

describe("graphRendererConfig", () => {
  it("gives a small graph the strong pull and the quick settle", () => {
    expect(graphRendererConfig({ total: 50 })).toEqual({
      ...STATIC,
      simulationGravity: 0.4,
      simulationDecay: 300,
    });
  });

  it("gives a large graph the weak pull and the slow settle", () => {
    expect(graphRendererConfig({ total: 5000 })).toEqual({
      ...STATIC,
      simulationGravity: 0.12,
      simulationDecay: 5000,
    });
  });

  it("switches at 1000 nodes", () => {
    expect(sizeDependentForces({ total: 999 }).simulationDecay).toBe(300);
    expect(sizeDependentForces({ total: 1000 }).simulationDecay).toBe(5000);
  });
});

describe("links during camera movement", () => {
  it("keeps nudges and small drawings intact, and restores every link at rest", () => {
    expect(linksDuringGesture(1_386_852, 20)).toBe(true);
    expect(linksDuringGesture(99_999, 80)).toBe(true);
    expect(linksDuringGesture(100_000, 79)).toBe(true);
    expect(linksDuringGesture(100_000, 80)).toBe(false);
    expect(linksDuringGesture(1_386_852, 500)).toBe(false);
    expect(linksDuringGesture(1_386_852, null)).toBe(true);
  });
});

describe("linkFade", () => {
  it("fades links with their length at rest", () => {
    expect(linkFade(false)).toEqual({
      linkVisibilityDistanceRange: [80, 900],
      linkVisibilityMinTransparency: 0.35,
    });
  });

  it("fades no link while a chain is lit", () => {
    expect(linkFade(true).linkVisibilityMinTransparency).toBe(1);
  });
});
