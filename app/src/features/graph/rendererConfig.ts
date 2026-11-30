import type { GraphConfig } from "@cosmos.gl/graph";
import { SPACE_SIZE } from "./toCosmos";

/** Pins the layout so the same corpus lays out the same way twice. */
const LAYOUT_SEED = "hylla-graph";
/** Keeps settled points off each other; the radius derives from point size. */
const COLLISION_STRENGTH = 0.7;
const COLLISION_PADDING = 1;

/**
 * The renderer settings that never depend on component state. `total` is the
 * node count, taken so a setting can vary with graph size.
 */
export function graphRendererConfig({
  total: _total,
}: {
  total: number;
}): GraphConfig {
  return {
    // The force layout IS the picture: a seed scatter shows insertion
    // order, not topology. It runs at mount and stops itself.
    enableSimulation: true,
    enableSimulationDuringZoom: false,
    spaceSize: SPACE_SIZE,
    randomSeed: LAYOUT_SEED,
    // Points that settle on top of each other are both unreadable and
    // unpickable — a click resolves to whichever of the stack the picker
    // reached first. Collision buys legibility and pick determinism at once.
    simulationCollision: COLLISION_STRENGTH,
    simulationCollisionPadding: COLLISION_PADDING,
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
