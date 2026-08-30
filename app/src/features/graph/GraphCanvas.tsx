/**
 * Imperative cosmos.gl renderer for the graph window.
 *
 * The graphology model remains the semantic authority; {@link toCosmos} projects
 * it into the stable index-keyed typed arrays consumed by cosmos.gl. This
 * component owns exactly one renderer and destroys it on every cleanup, including
 * React StrictMode's throwaway mount.
 */

import { Graph } from "@cosmos.gl/graph";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { SearchPane } from "./SearchPane";
import { useGraphStore } from "./store";
import { type CosmosInput, toCosmos, visiblePointIndex } from "./toCosmos";
import type { HyllaGraph } from "./toGraphology";
import {
  type FoldControls,
  type SelectedFoldControl,
  selectedFoldLabel,
} from "./useFold";

const SETTLE_BUDGET_MS = 4000;
const FOCUS_DURATION_MS = 500;
const FOCUS_SCALE = 3;
/** Keeps a mobile single-click from opening the full-screen detail panel before
 * a browser-recognized second click can reach the canvas and fold the node. */
const CLICK_DISCRIMINATION_MS = 500;
const MOBILE_DETAIL_QUERY = "(max-width: 767px)";
/** Same-pixel tolerance for the point a double-click gesture is still aimed at;
 * matches the drift a browser already tolerates within one double-click. */
const PICK_OWNERSHIP_PX = 8;
/** Bounds the DEV pick seam's real-mouse verification list. */
const DEV_PICK_CANDIDATE_LIMIT = 12;
/** Fractions of a point's own pick radius probed for an unoccluded cursor spot. */
const PICK_PROBE_RINGS = [0, 0.35, 0.6] as const;
const PICK_PROBE_DIRECTIONS = 12;
/** Keeps a probe off a neighbouring disc's edge, where sub-pixel cursor
 * quantization decides the pick. */
const PICK_PROBE_CLEARANCE_PX = 1.5;
const DEV_RENDERER_GENERATION_KEY = "__hyllaNextRendererGeneration";
let nextModuleRendererGeneration = 1;

/**
 * Mints a DEV renderer identity. Vite preserves `import.meta.hot.data` while it
 * re-evaluates this module, so HMR replacements cannot reuse a prior generation;
 * runtimes without HMR use the ordinary module-lifetime sequence.
 */
export function mintDevRendererGeneration(
  hotData?: Record<string, unknown>,
): number {
  if (hotData !== undefined) {
    const persisted = hotData[DEV_RENDERER_GENERATION_KEY];
    const generation =
      typeof persisted === "number" &&
      Number.isSafeInteger(persisted) &&
      persisted > 0
        ? persisted
        : 1;
    hotData[DEV_RENDERER_GENERATION_KEY] = generation + 1;
    return generation;
  }
  const generation = nextModuleRendererGeneration;
  nextModuleRendererGeneration += 1;
  return generation;
}

interface CameraState {
  x: number;
  y: number;
  k: number;
}

interface CameraProbe {
  action: string;
  armedAt: number;
  startedAt: number | null;
  firstMoveAt: number | null;
  firstPaintAt: number | null;
  completedAt: number | null;
  durationMs: number | null;
  userDriven: boolean;
}

/** One drawn point in canvas-relative screen space, with its own pick radius. */
interface DrawnPoint {
  index: number;
  x: number;
  y: number;
  radius: number;
}

type Rgba = [number, number, number, number];

interface PointStyleSample {
  id: string;
  index: number;
  color: Rgba;
}

interface LinkStyleSample {
  index: number;
  color: Rgba;
}

interface SelectionStyleProbe {
  pointColorCount: number;
  linkCount: number;
  linkColorCount: number;
  selected: PointStyleSample;
  neighbor: PointStyleSample | null;
  unrelated: PointStyleSample | null;
  incidentLink: LinkStyleSample | null;
  unrelatedLink: LinkStyleSample | null;
}

interface HyllaCosmosSeam {
  readonly ready: boolean;
  /** Changes iff this module successfully constructs a replacement renderer. */
  readonly rendererGeneration: number;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  /** Semantic ID whose index Cosmos most recently accepted as focused. */
  readonly focusedNodeId: string | null;
  hasChildren(id: string): boolean;
  hasVisibleNeighbor(id: string): boolean;
  getVisiblePointCandidates(
    requirement: "connected" | "foldable",
  ): readonly { id: string; x: number; y: number }[];
  getCamera(): CameraState;
  getPointIndex(id: string): number | null;
  getPointPosition(id: string): { x: number; y: number } | null;
  getPointScreenPosition(id: string): { x: number; y: number } | null;
  readSelectionStyle(id: string): SelectionStyleProbe | null;
  armCameraProbe(action: string): void;
  readCameraProbe(): CameraProbe | null;
}

type CosmosWindow = Window & { __hyllaCosmos?: HyllaCosmosSeam };

export interface GraphCanvasProps {
  graph: HyllaGraph;
  /** GraphPage-owned view state shared with the responsive inspector action. */
  fold: FoldControls;
  /** Selected-node fold action; the canvas renders its md+ control only. */
  selectedFold: SelectedFoldControl;
  onReady: () => void;
}

function loadProjection(cosmos: Graph, input: CosmosInput): void {
  cosmos.setPointPositions(input.pointPositions, true);
  cosmos.setPointColors(input.pointColors);
  cosmos.setPointSizes(input.pointSizes);
  cosmos.setLinks(input.links);
  cosmos.setLinkColors(input.linkColors);
  cosmos.render(undefined, 0);
}

/** Fold/style refresh that deliberately preserves Cosmos's live GPU positions. */
export function updateProjection(
  cosmos: Pick<
    Graph,
    "setPointColors" | "setPointSizes" | "setLinks" | "setLinkColors" | "render"
  >,
  input: CosmosInput,
): void {
  cosmos.setPointColors(input.pointColors);
  cosmos.setPointSizes(input.pointSizes);
  cosmos.setLinks(input.links);
  cosmos.setLinkColors(input.linkColors);
  cosmos.render(undefined, 0);
}

/** Applies visible-only Cosmos focus and returns the semantic id it accepted. */
export function applySelectionFocus(
  cosmos: Pick<Graph, "setConfigPartial">,
  input: CosmosInput,
  selection: string | null,
): string | null {
  const focusedPointIndex = visiblePointIndex(input, selection);
  cosmos.setConfigPartial({ focusedPointIndex });
  return focusedPointIndex === undefined ? null : selection;
}

/** Copies one renderer RGBA tuple into the data-only DEV probe. */
function colorAt(colors: Float32Array, index: number): Rgba | null {
  const offset = index * 4;
  if (offset + 3 >= colors.length) return null;
  return [
    colors[offset],
    colors[offset + 1],
    colors[offset + 2],
    colors[offset + 3],
  ];
}

export function GraphCanvas({
  graph,
  fold,
  selectedFold,
  onReady,
}: GraphCanvasProps): React.ReactElement {
  const hostRef = useRef<HTMLDivElement>(null);
  const cosmosRef = useRef<Graph | null>(null);
  const inputRef = useRef<CosmosInput | null>(null);
  const cameraRef = useRef<CameraState>({ x: 0, y: 0, k: 1 });
  const probeRef = useRef<CameraProbe | null>(null);
  const hoveredRef = useRef<string | null>(null);
  const focusedNodeRef = useRef<string | null>(null);
  const pendingSelectRef = useRef<{ id: string; timer: number } | null>(null);
  const pointPickRef = useRef<{
    id: string;
    x: number;
    y: number;
    lastClickAt: number;
  } | null>(null);
  const refineTimerRef = useRef<number | null>(null);
  const readyRaf1Ref = useRef<number | null>(null);
  const readyRaf2Ref = useRef<number | null>(null);
  const probeRaf1Ref = useRef<number | null>(null);
  const probeRaf2Ref = useRef<number | null>(null);
  const projectionReadyRef = useRef(false);
  const initiallyLoadedInputRef = useRef<CosmosInput | null>(null);
  const devRendererGenerationRef = useRef<number | null>(null);

  const select = useGraphStore((state) => state.select);
  const selection = useGraphStore((state) => state.selection);
  const input = useMemo(
    () => toCosmos(graph, fold.hidden, selection),
    [graph, fold.hidden, selection],
  );
  inputRef.current = input;

  const [readyGeneration, setReadyGeneration] = useState(0);
  const [refining, setRefining] = useState(false);

  const cancelCameraProbeFrames = useCallback(() => {
    if (probeRaf1Ref.current !== null) {
      window.cancelAnimationFrame(probeRaf1Ref.current);
      probeRaf1Ref.current = null;
    }
    if (probeRaf2Ref.current !== null) {
      window.cancelAnimationFrame(probeRaf2Ref.current);
      probeRaf2Ref.current = null;
    }
  }, []);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    let active = true;
    projectionReadyRef.current = false;
    initiallyLoadedInputRef.current = null;
    focusedNodeRef.current = null;
    let cosmos: Graph;
    try {
      cosmos = new Graph(host, {
        enableSimulation: false,
        enableSimulationDuringZoom: false,
        transitionDuration: 0,
        fitViewOnInit: true,
        fitViewDelay: 0,
        fitViewDuration: 0,
        enableZoom: true,
        enableDrag: false,
        renderHoveredPointRing: true,
        onPointClick: (index, _position, event) => {
          const id = inputRef.current?.indexToId[index];
          if (id === undefined) return;
          pointPickRef.current = {
            id,
            x: event.clientX,
            y: event.clientY,
            lastClickAt: event.timeStamp,
          };
          const needsClickArbitration =
            window.matchMedia(MOBILE_DETAIL_QUERY).matches;
          if (!needsClickArbitration) {
            select(id);
            if (event.detail === 2) fold.toggle(id);
            return;
          }
          const pending = pendingSelectRef.current;
          if (event.detail === 2 && pending?.id === id) {
            window.clearTimeout(pending.timer);
            pendingSelectRef.current = null;
            // A narrow-layout double-click is the fold gesture, not a delayed
            // single selection: mounting the full-screen detail panel here
            // would block the same-node double-click needed to expand again.
            fold.toggle(id);
            return;
          }
          if (pending !== null) {
            window.clearTimeout(pending.timer);
            pendingSelectRef.current = null;
          }
          const timer = window.setTimeout(() => {
            if (pendingSelectRef.current?.timer !== timer) return;
            pendingSelectRef.current = null;
            select(id);
          }, CLICK_DISCRIMINATION_MS);
          pendingSelectRef.current = { id, timer };
        },
        onBackgroundClick: () => {
          if (pendingSelectRef.current !== null) {
            window.clearTimeout(pendingSelectRef.current.timer);
            pendingSelectRef.current = null;
          }
          select(null);
        },
        onPointMouseOver: (index) => {
          const id = inputRef.current?.indexToId[index] ?? null;
          hoveredRef.current = id;
        },
        onPointMouseOut: () => {
          hoveredRef.current = null;
        },
        onZoomStart: (_event, userDriven) => {
          const probe = probeRef.current;
          if (!probe || !userDriven) return;
          if (probe.startedAt === null) probe.startedAt = performance.now();
          probe.userDriven = true;
        },
        onZoom: (event, userDriven) => {
          // A moved camera detaches the screen pick from its node.
          if (userDriven) pointPickRef.current = null;
          cameraRef.current = {
            x: event.transform.x,
            y: event.transform.y,
            k: event.transform.k,
          };
          const probe = probeRef.current;
          if (probe && userDriven) {
            probe.userDriven = true;
            if (probe.firstMoveAt === null) {
              probe.firstMoveAt = performance.now();
              cancelCameraProbeFrames();
              probeRaf1Ref.current = window.requestAnimationFrame(() => {
                probeRaf1Ref.current = null;
                if (probeRef.current !== probe) return;
                probeRaf2Ref.current = window.requestAnimationFrame(() => {
                  probeRaf2Ref.current = null;
                  if (probeRef.current !== probe) return;
                  probe.firstPaintAt = performance.now();
                  probe.durationMs = probe.firstPaintAt - probe.armedAt;
                });
              });
            }
          }
        },
        onZoomEnd: (_event, userDriven) => {
          const probe = probeRef.current;
          if (!probe || !userDriven || probe.startedAt === null) return;
          probe.completedAt = performance.now();
          probe.userDriven = true;
        },
      });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      useGraphStore
        .getState()
        .setError(`Failed to initialize graph renderer: ${message}`);
      return;
    }
    if (import.meta.env.DEV) {
      devRendererGenerationRef.current = mintDevRendererGeneration(
        import.meta.hot?.data,
      );
    }

    // Cosmos installs D3's native dblclick zoom on its child canvas. A native
    // host capture listener blocks that separate event before the canvas target
    // while leaving both click callbacks, pointer pan, and wheel untouched.
    const preventNativeDoubleClick = (event: MouseEvent): void => {
      event.preventDefault();
      event.stopPropagation();
    };
    host.addEventListener("dblclick", preventNativeDoubleClick, {
      capture: true,
    });

    const aimedAtPick = (event: MouseEvent): boolean => {
      const pick = pointPickRef.current;
      return (
        pick !== null &&
        Math.abs(event.clientX - pick.x) <= PICK_OWNERSHIP_PX &&
        Math.abs(event.clientY - pick.y) <= PICK_OWNERSHIP_PX
      );
    };

    // The node inspector opens over the canvas, so the first click of a fold can
    // put an opaque overlay on the very point the second click needs. The pick
    // keeps that pixel until the pointer leaves it or the selection moves on:
    // whatever mounted on top gets no click, and the graph completes the gesture
    // it started. Without this the fold is a silent no-op for every node under
    // the panel.
    const reclaimCoveredClick = (event: MouseEvent): void => {
      const pick = pointPickRef.current;
      if (pick === null || host.contains(event.target as Node)) return;
      if (!aimedAtPick(event)) return;
      if (useGraphStore.getState().selection !== pick.id) {
        pointPickRef.current = null;
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      // Browsers reset the click counter when the target changes under the
      // pointer, so the covered second click cannot be trusted to arrive as
      // detail 2; the gesture's own timing decides.
      const repeat =
        event.detail === 2 ||
        event.timeStamp - pick.lastClickAt <= CLICK_DISCRIMINATION_MS;
      // A completed pair closes: a fold and the expand that follows it are two
      // gestures, and chaining them would toggle twice for one double-click.
      pick.lastClickAt = repeat ? Number.NEGATIVE_INFINITY : event.timeStamp;
      if (repeat) fold.toggle(pick.id);
    };

    // Leaving the pick ends the gesture; otherwise that pixel would stay inert
    // for clicks the user genuinely aims at the panel.
    const releasePick = (event: MouseEvent): void => {
      if (pointPickRef.current !== null && !aimedAtPick(event))
        pointPickRef.current = null;
    };

    window.addEventListener("click", reclaimCoveredClick, { capture: true });
    window.addEventListener("mousemove", releasePick, { capture: true });

    cosmosRef.current = cosmos;
    void (async () => {
      try {
        await cosmos.ready;
        if (!active) return;
        const currentInput = inputRef.current;
        if (!currentInput) throw new Error("cosmos projection was unavailable");
        loadProjection(cosmos, currentInput);
        initiallyLoadedInputRef.current = currentInput;
        readyRaf1Ref.current = window.requestAnimationFrame(() => {
          readyRaf1Ref.current = null;
          if (!active) return;
          readyRaf2Ref.current = window.requestAnimationFrame(() => {
            readyRaf2Ref.current = null;
            if (!active) return;
            projectionReadyRef.current = true;
            setReadyGeneration((generation) => generation + 1);
            onReady();
          });
        });
      } catch (error) {
        if (!active) return;
        const message = error instanceof Error ? error.message : String(error);
        useGraphStore
          .getState()
          .setError(`Failed to initialize graph renderer: ${message}`);
      }
    })();

    return () => {
      active = false;
      projectionReadyRef.current = false;
      initiallyLoadedInputRef.current = null;
      focusedNodeRef.current = null;
      cancelCameraProbeFrames();
      probeRef.current = null;
      if (pendingSelectRef.current !== null) {
        window.clearTimeout(pendingSelectRef.current.timer);
        pendingSelectRef.current = null;
      }
      host.removeEventListener("dblclick", preventNativeDoubleClick, {
        capture: true,
      });
      window.removeEventListener("click", reclaimCoveredClick, {
        capture: true,
      });
      window.removeEventListener("mousemove", releasePick, { capture: true });
      pointPickRef.current = null;
      if (refineTimerRef.current !== null) {
        window.clearTimeout(refineTimerRef.current);
        refineTimerRef.current = null;
      }
      if (readyRaf1Ref.current !== null) {
        window.cancelAnimationFrame(readyRaf1Ref.current);
        readyRaf1Ref.current = null;
      }
      if (readyRaf2Ref.current !== null) {
        window.cancelAnimationFrame(readyRaf2Ref.current);
        readyRaf2Ref.current = null;
      }
      try {
        if (cosmos.isReady) {
          cosmos.setConfigPartial({ enableSimulation: false });
          cosmos.stop();
        }
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        useGraphStore
          .getState()
          .setError(`Failed to stop graph renderer during cleanup: ${message}`);
      } finally {
        if (cosmosRef.current === cosmos) cosmosRef.current = null;
        devRendererGenerationRef.current = null;
        cosmos.destroy();
      }
    };
  }, [cancelCameraProbeFrames, fold.toggle, onReady, select]);

  // Fold changes preserve point indices and reload only the projected arrays.
  useEffect(() => {
    const cosmos = cosmosRef.current;
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      readyGeneration === 0
    )
      return;
    if (initiallyLoadedInputRef.current === input) {
      initiallyLoadedInputRef.current = null;
      return;
    }
    initiallyLoadedInputRef.current = null;
    updateProjection(cosmos, input);
  }, [input, readyGeneration]);

  // Selection is a Cosmos config concern, independent from fold data uploads.
  useEffect(() => {
    // A search hit, edge-row navigation, or other external selection wins over
    // any not-yet-committed narrow-layout canvas click.
    if (pendingSelectRef.current !== null) {
      window.clearTimeout(pendingSelectRef.current.timer);
      pendingSelectRef.current = null;
    }
    focusedNodeRef.current = null;
    const cosmos = cosmosRef.current;
    if (
      !cosmos?.isReady ||
      !projectionReadyRef.current ||
      readyGeneration === 0
    )
      return;
    focusedNodeRef.current = applySelectionFocus(cosmos, input, selection);
  }, [input, readyGeneration, selection]);

  const focusNode = useCallback((id: string): boolean => {
    const cosmos = cosmosRef.current;
    const currentInput = inputRef.current;
    const index =
      currentInput === null ? undefined : visiblePointIndex(currentInput, id);
    if (!cosmos?.isReady || !projectionReadyRef.current || index === undefined)
      return false;
    cosmos.zoomToPointByIndex(
      index,
      FOCUS_DURATION_MS,
      FOCUS_SCALE,
      true,
      false,
    );
    return true;
  }, []);

  const refine = useCallback(() => {
    const cosmos = cosmosRef.current;
    if (!cosmos?.isReady || !projectionReadyRef.current || refining) return;
    setRefining(true);
    try {
      cosmos.setConfigPartial({ enableSimulation: true });
      cosmos.start();
    } catch (error) {
      setRefining(false);
      const message = error instanceof Error ? error.message : String(error);
      try {
        cosmos.setConfigPartial({ enableSimulation: false });
      } catch (cleanupError) {
        const cleanupMessage =
          cleanupError instanceof Error
            ? cleanupError.message
            : String(cleanupError);
        useGraphStore
          .getState()
          .setError(
            `Failed to start graph refinement: ${message}; cleanup failed: ${cleanupMessage}`,
          );
        return;
      }
      useGraphStore
        .getState()
        .setError(`Failed to start graph refinement: ${message}`);
      return;
    }
    refineTimerRef.current = window.setTimeout(() => {
      refineTimerRef.current = null;
      if (cosmosRef.current !== cosmos) return;
      let failure: unknown = null;
      try {
        cosmos.stop();
      } catch (error) {
        failure = error;
      }
      try {
        cosmos.setConfigPartial({ enableSimulation: false });
      } catch (error) {
        failure ??= error;
      }
      setRefining(false);
      if (failure !== null) {
        const message =
          failure instanceof Error ? failure.message : String(failure);
        useGraphStore
          .getState()
          .setError(`Failed to stop graph refinement: ${message}`);
      }
    }, SETTLE_BUDGET_MS);
  }, [refining]);

  useEffect(() => {
    if (!import.meta.env.DEV) return;
    const target = window as CosmosWindow;
    const seam: HyllaCosmosSeam = {
      get ready() {
        return projectionReadyRef.current;
      },
      get rendererGeneration() {
        return devRendererGenerationRef.current ?? -1;
      },
      get nodeCount() {
        return cosmosRef.current?.graph.pointsNumber ?? 0;
      },
      get hoveredNodeId() {
        return hoveredRef.current;
      },
      get focusedNodeId() {
        return focusedNodeRef.current;
      },
      hasChildren(id) {
        return graph.hasNode(id) && graph.getNodeAttribute(id, "hasChildren");
      },
      hasVisibleNeighbor(id) {
        const currentInput = inputRef.current;
        return (
          currentInput !== null &&
          graph.hasNode(id) &&
          graph
            .neighbors(id)
            .some(
              (neighbor) =>
                visiblePointIndex(currentInput, neighbor) !== undefined,
            )
        );
      },
      getVisiblePointCandidates(requirement) {
        const cosmos = cosmosRef.current;
        const currentInput = inputRef.current;
        const host = hostRef.current;
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          currentInput === null ||
          host === null
        )
          return [];
        const bounds = host.getBoundingClientRect();
        const positions = cosmos.getPointPositions();
        // Cosmos hover keeps the LAST point whose own screen radius covers the
        // cursor, and points draw in ascending index order, so the highest index
        // wins every overlap. Descending order therefore reaches the addressable
        // points first.
        const drawn: DrawnPoint[] = [];
        let cell = 1;
        for (let index = currentInput.total - 1; index >= 0; index -= 1) {
          if (!(currentInput.pointSizes[index] > 0)) continue;
          const spaceX = positions[index * 2];
          const spaceY = positions[index * 2 + 1];
          if (!Number.isFinite(spaceX) || !Number.isFinite(spaceY)) continue;
          const [x, y] = cosmos.spaceToScreenPosition([spaceX, spaceY]);
          if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
          // Cosmos hover-tests half the drawn diameter, and spaceToScreenRadius
          // doubles its argument before applying the same zoom clamp.
          const radius = cosmos.spaceToScreenRadius(
            (cosmos.getPointRadiusByIndex(index) ?? 0) / 2,
          );
          if (!Number.isFinite(radius)) continue;
          if (radius > cell) cell = radius;
          drawn.push({ index, x, y, radius });
        }
        // Cell >= the widest occluding reach keeps the 3x3 lookup exhaustive.
        cell += PICK_PROBE_CLEARANCE_PX;
        const buckets = new Map<string, DrawnPoint[]>();
        const keyAt = (x: number, y: number): string =>
          `${Math.floor(x / cell)}:${Math.floor(y / cell)}`;
        for (const point of drawn) {
          const key = keyAt(point.x, point.y);
          const bucket = buckets.get(key);
          if (bucket === undefined) buckets.set(key, [point]);
          else bucket.push(point);
        }
        const overdrawn = (
          point: DrawnPoint,
          x: number,
          y: number,
        ): boolean => {
          const column = Math.floor(x / cell);
          const row = Math.floor(y / cell);
          for (let dx = -1; dx <= 1; dx += 1) {
            for (let dy = -1; dy <= 1; dy += 1) {
              const bucket = buckets.get(`${column + dx}:${row + dy}`);
              if (bucket === undefined) continue;
              for (const other of bucket) {
                if (other.index <= point.index) continue;
                if (
                  Math.hypot(other.x - x, other.y - y) <
                  other.radius + PICK_PROBE_CLEARANCE_PX
                )
                  return true;
              }
            }
          }
          return false;
        };
        // The center is preferred but a later-drawn point may cover it, so the
        // point's own disc is probed until a cursor position resolves back to it.
        const addressable = (point: DrawnPoint): [number, number] | null => {
          for (const ring of PICK_PROBE_RINGS) {
            const reach = point.radius * ring;
            for (let step = 0; step < PICK_PROBE_DIRECTIONS; step += 1) {
              const angle = (step / PICK_PROBE_DIRECTIONS) * Math.PI * 2;
              const x = point.x + Math.cos(angle) * reach;
              const y = point.y + Math.sin(angle) * reach;
              if (!overdrawn(point, x, y)) return [x, y];
              if (ring === 0) break;
            }
          }
          return null;
        };
        const candidates: { id: string; x: number; y: number }[] = [];
        for (const point of drawn) {
          if (candidates.length >= DEV_PICK_CANDIDATE_LIMIT) break;
          if (
            point.x < bounds.width * 0.18 ||
            point.x > bounds.width * 0.72 ||
            point.y < bounds.height * 0.25 ||
            point.y > bounds.height * 0.78
          )
            continue;
          const id = currentInput.indexToId[point.index];
          if (id === undefined || !graph.hasNode(id)) continue;
          const matches =
            requirement === "foldable"
              ? graph.getNodeAttribute(id, "hasChildren")
              : graph
                  .neighbors(id)
                  .some(
                    (neighbor) =>
                      visiblePointIndex(currentInput, neighbor) !== undefined,
                  );
          if (!matches) continue;
          const cursor = addressable(point);
          if (cursor === null) continue;
          candidates.push({
            id,
            x: bounds.x + cursor[0],
            y: bounds.y + cursor[1],
          });
        }
        return candidates;
      },
      getCamera() {
        return { ...cameraRef.current };
      },
      getPointIndex(id) {
        return inputRef.current?.idToIndex.get(id) ?? null;
      },
      getPointPosition(id) {
        const cosmos = cosmosRef.current;
        const index = inputRef.current?.idToIndex.get(id);
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          index === undefined
        )
          return null;
        const positions = cosmos.getPointPositions();
        const x = positions[index * 2];
        const y = positions[index * 2 + 1];
        return Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
      },
      getPointScreenPosition(id) {
        const cosmos = cosmosRef.current;
        const index = inputRef.current?.idToIndex.get(id);
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          index === undefined
        )
          return null;
        const positions = cosmos.getPointPositions();
        const x = positions[index * 2];
        const y = positions[index * 2 + 1];
        if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
        const [screenX, screenY] = cosmos.spaceToScreenPosition([x, y]);
        if (!Number.isFinite(screenX) || !Number.isFinite(screenY)) return null;
        return { x: screenX, y: screenY };
      },
      readSelectionStyle(id) {
        const cosmos = cosmosRef.current;
        const currentInput = inputRef.current;
        if (
          !cosmos?.isReady ||
          !projectionReadyRef.current ||
          currentInput === null ||
          !graph.hasNode(id)
        )
          return null;
        const selectedIndex = visiblePointIndex(currentInput, id);
        if (selectedIndex === undefined) return null;
        const pointColors = cosmos.getPointColors();
        const linkColors = cosmos.getLinkColors();
        const selectedColor = colorAt(pointColors, selectedIndex);
        if (selectedColor === null) return null;

        const neighbors = new Set(graph.neighbors(id));
        let neighborId: string | null = null;
        for (const candidate of neighbors) {
          if (visiblePointIndex(currentInput, candidate) !== undefined) {
            neighborId = candidate;
            break;
          }
        }
        let unrelatedId: string | null = null;
        graph.forEachNode((candidate) => {
          if (
            unrelatedId === null &&
            candidate !== id &&
            !neighbors.has(candidate) &&
            visiblePointIndex(currentInput, candidate) !== undefined
          ) {
            unrelatedId = candidate;
          }
        });

        const pointSample = (
          sampleId: string | null,
        ): PointStyleSample | null => {
          if (sampleId === null) return null;
          const index = visiblePointIndex(currentInput, sampleId);
          if (index === undefined) return null;
          const color = colorAt(pointColors, index);
          return color === null ? null : { id: sampleId, index, color };
        };

        let incidentLink: LinkStyleSample | null = null;
        let unrelatedLink: LinkStyleSample | null = null;
        for (
          let linkIndex = 0;
          linkIndex < currentInput.linkCount;
          linkIndex += 1
        ) {
          const source = currentInput.links[linkIndex * 2];
          const target = currentInput.links[linkIndex * 2 + 1];
          const color = colorAt(linkColors, linkIndex);
          if (color === null) continue;
          if (source === selectedIndex || target === selectedIndex) {
            incidentLink ??= { index: linkIndex, color };
          } else {
            unrelatedLink ??= { index: linkIndex, color };
          }
          if (incidentLink !== null && unrelatedLink !== null) break;
        }

        return {
          pointColorCount: pointColors.length,
          linkCount: currentInput.linkCount,
          linkColorCount: linkColors.length,
          selected: { id, index: selectedIndex, color: selectedColor },
          neighbor: pointSample(neighborId),
          unrelated: pointSample(unrelatedId),
          incidentLink,
          unrelatedLink,
        };
      },
      armCameraProbe(action) {
        cancelCameraProbeFrames();
        probeRef.current = {
          action,
          armedAt: performance.now(),
          startedAt: null,
          firstMoveAt: null,
          firstPaintAt: null,
          completedAt: null,
          durationMs: null,
          userDriven: false,
        };
      },
      readCameraProbe() {
        return probeRef.current ? { ...probeRef.current } : null;
      },
    };
    target.__hyllaCosmos = seam;
    return () => {
      cancelCameraProbeFrames();
      probeRef.current = null;
      focusedNodeRef.current = null;
      if (target.__hyllaCosmos === seam) delete target.__hyllaCosmos;
    };
  }, [cancelCameraProbeFrames, graph]);

  return (
    <>
      <div
        ref={hostRef}
        className="absolute inset-0"
        data-testid="cosmos-graph"
      />
      <SearchPane focusNode={focusNode} />
      <div className="pointer-events-none absolute left-3 top-3 z-10 flex flex-col gap-1 text-xs">
        <div
          className="rounded-md bg-black/60 px-3 py-2 text-neutral-200"
          role="status"
          aria-label="Graph status"
          data-testid="graph-hud"
        >
          <p data-testid="graph-rendered-count">rendered: {input.total}</p>
          <p data-testid="graph-visible-count">visible: {input.visibleCount}</p>
          <p data-testid="graph-folded-count">folded: {fold.foldedCount}</p>
          <p data-testid="graph-hidden-count">hidden: {input.hiddenCount}</p>
          <p data-testid="graph-selection">selected: {selection ?? "none"}</p>
        </div>
        <button
          type="button"
          onClick={refine}
          disabled={refining}
          aria-busy={refining}
          className="pointer-events-auto self-start rounded-md bg-black/60 px-3 py-1 text-neutral-200 hover:bg-black/80 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white disabled:opacity-60"
          data-testid="graph-refine-layout"
        >
          {refining ? "Refining layout…" : "Refine layout"}
        </button>
        <button
          type="button"
          onClick={selectedFold.toggle}
          disabled={!selectedFold.canFold}
          aria-pressed={selectedFold.isFolded}
          aria-label={selectedFoldLabel(selectedFold.isFolded)}
          className="pointer-events-auto hidden self-start rounded-md bg-black/60 px-3 py-1 text-neutral-200 hover:bg-black/80 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white disabled:opacity-60 md:block"
          data-testid="graph-fold-selected"
        >
          {selectedFoldLabel(selectedFold.isFolded)}
        </button>
      </div>
    </>
  );
}
