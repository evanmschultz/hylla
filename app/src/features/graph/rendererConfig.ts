import type { GraphConfig } from "@cosmos.gl/graph";
import { SMALL_GRAPH, SPACE_SIZE } from "./toCosmos";

/** Pins the layout so the same corpus lays out the same way twice. */
const LAYOUT_SEED = "hylla-graph";

/**
 * The force settings that vary with graph size `total`: a board pulls to the
 * centre and settles quickly, a codebase spreads and settles slowly. The
 * renderer is made before the node count may be known, so these are applied
 * again when a projection is loaded.
 */
export function sizeDependentForces({
  total,
}: {
  total: number;
}): Pick<GraphConfig, "simulationGravity" | "simulationDecay"> {
  const small = total < SMALL_GRAPH;
  return {
    simulationGravity: small ? 0.4 : 0.12,
    simulationDecay: small ? 300 : 5000,
  };
}

/**
 * The renderer settings that never depend on component state, with the
 * size-dependent forces for `total`, the node count.
 */
export function graphRendererConfig({ total }: { total: number }): GraphConfig {
  return {
    // The force layout IS the picture: a seed scatter shows insertion
    // order, not topology. It runs at mount and stops itself.
    enableSimulation: true,
    enableSimulationDuringZoom: false,
    spaceSize: SPACE_SIZE,
    randomSeed: LAYOUT_SEED,
    ...sizeDependentForces({ total }),
    simulationRepulsion: 1.3,
    simulationLinkSpring: 0.9,
    simulationLinkDistance: 10,
    simulationFriction: 0.86,
    // Points that settle on top of each other are both unreadable and
    // unpickable — a click resolves to whichever of the stack the picker
    // reached first. Collision buys legibility and pick determinism at once.
    simulationCollision: 1,
    simulationCollisionPadding: 0.5,
    // Curved links that fade with their length keep a dense graph readable.
    curvedLinks: true,
    linkVisibilityDistanceRange: [80, 900],
    linkVisibilityMinTransparency: 0.35,
    // Seeds are already space-scaled; a rescale would undo the centring
    // the simulation needs to keep the graph on camera.
    rescalePositions: false,
    transitionDuration: 0,
    fitViewOnInit: true,
    fitViewDelay: 0,
    fitViewDuration: 0,
    enableZoom: true,
    enableDrag: false,
    // Nothing happens on hover: no ring around the point under the pointer,
    // and the canvas cursor stays "auto" (the library writes this value while
    // the pointer is over a point; a pointing hand would be a reaction).
    renderHoveredPointRing: false,
    hoveredPointCursor: "auto",
  };
}
