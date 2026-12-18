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

/** Only sustained gestures on dense maps need a cheaper frame. The delay
 * distinguishes a nudge from a gesture; neither transition animates. */
export function linksDuringGesture(
  linkCount: number,
  elapsedMs: number | null,
): boolean {
  return elapsedMs === null || elapsedMs < 80 || linkCount < 100_000;
}

/** How far a link fades with its length on screen, at rest. */
const LINK_FADE_RANGE: [number, number] = [80, 900];
const LINK_FADE_MIN_TRANSPARENCY = 0.35;

/**
 * The link fade for the picture as it stands. At rest, curved links that fade
 * with their length keep a dense graph readable. While a chain is lit no link
 * fades, so a long lit link draws as strong as a short one.
 */
export function linkFade(
  lit: boolean,
): Pick<
  GraphConfig,
  "linkVisibilityDistanceRange" | "linkVisibilityMinTransparency"
> {
  return {
    linkVisibilityDistanceRange: LINK_FADE_RANGE,
    linkVisibilityMinTransparency: lit ? 1 : LINK_FADE_MIN_TRANSPARENCY,
  };
}

/**
 * The renderer settings that never depend on component state, with the
 * size-dependent forces for `total`, the node count.
 */
export function graphRendererConfig({ total }: { total: number }): GraphConfig {
  return {
    // Let the seed picture reach the screen before runLayout allocates the
    // force tables. The canvas announces readiness only after layout settles.
    enableSimulation: false,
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
    curvedLinks: true,
    ...linkFade(false),
    // Seeds are already space-scaled; a rescale would undo the centring
    // the simulation needs to keep the graph on camera.
    rescalePositions: false,
    transitionDuration: 0,
    // The canvas makes its own first fit, capped at the zoom ceiling: the
    // library's own fit takes a graph of one point far past it.
    fitViewOnInit: false,
    enableZoom: true,
    enableDrag: false,
    // Nothing moves on hover, and the point is not marked: no ring around
    // the point under the pointer, and the canvas cursor stays "auto" (the
    // library writes this value while the pointer is over a point). A
    // resting pointer's box is GraphCanvas's own (mapHover.ts).
    renderHoveredPointRing: false,
    hoveredPointCursor: "auto",
  };
}
