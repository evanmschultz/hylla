/**
 * Draws a laid-out flow graph: boxes, the edges between them, the shared
 * trunks and the blocks, from the level layout's result.
 *
 * Only what is in view, with a margin, is in the page: a spatial index built
 * once per layout finds it (flowIndex.ts), so a pan or a zoom costs what is
 * in view. Boxes are buttons, positioned in layout units under one camera
 * transform, so their text is the page's own text: it wraps, clamps and stays
 * sharp at every zoom. Edges and trunks are SVG paths under the same
 * transform. Zoomed so far out that no box can show a word, or that more
 * boxes are in view than the page can hold as elements, the view draws them
 * on one canvas instead, as marks (flowDraw.ts), at most once a frame: a pan
 * or a wheel moves the camera once per animation frame, however many events
 * it brings.
 *
 * An edge the engine could not route well is drawn as such, and a note in
 * the surface says how many there are (flowDraw.ts).
 *
 * The view state (what is lit, dimmed, selected and pinned) comes in as
 * props, and clicks and keys go out as callbacks: the surface keeps no
 * selection.
 *
 * The arrow keys step between boxes and follow the flow's direction: along
 * it, to the boxes one level edge up or down (left and right in a
 * left-to-right flow, up and down in a top-to-bottom one); across it, to the
 * next box of the same column. A step that reaches several boxes opens a
 * list of their names (FlowStepList.tsx). Shift with an arrow key pans. A
 * change of view is a jump, never an animation.
 *
 * Nothing moves on hover. A mouse or a pen that rests on a box for a moment
 * (flowHover.ts), or the keys on a box, shows a still box beside it with
 * the box's whole title and detail line; it picks nothing, moves no box and
 * no camera, and goes on a leave, a press, a pan, a zoom, Esc or a new
 * drawing. The caller is told which box it shows, to light its chain.
 *
 * A key, always in view, names each line style the graph draws and what lit
 * means while something is lit, and gives the selected box's whole title. It
 * sits in the corner of the view that covers no box at the flow's start,
 * chosen again whenever its size changes, and has nothing to press. On a
 * surface too narrow for it, it folds to one button that opens it, and the
 * selected box's title shows in a one-line strip under the drawing. A caller
 * may put one control of the selected box's own in the strip, after its
 * title.
 */
import "./flow.css";

import {
  type CSSProperties,
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { FlowStepList } from "./FlowStepList";
import { flowAdjacency } from "./flowChain";
import {
  canvasResolver,
  type FlowTone,
  flowThemeSignature,
  flowThemeVars,
  rootColorMode,
} from "./flowColors";
import {
  dashArray,
  drawnStraight,
  drawOverview,
  EDGE_DASH,
  edgeNotes,
  edgeNotesText,
  edgeStyle,
  type KeyStyle,
  keyStyles,
  type OverviewColors,
  type OverviewInput,
  selfLoops,
  straightEnds,
  traceLoop,
  traceStraight,
} from "./flowDraw";
import {
  createFlowHover,
  hoverPlace as hoverPlaceOf,
  hoversWith,
  hoverTakesEsc,
} from "./flowHover";
import {
  buildFlowIndex,
  edgeRun,
  type FlowIndex,
  type FlowIndexParts,
  type FlowLayout,
  joinFlowIndex,
  nodeAtPoint,
  queryNodes,
  queryVisible,
  type Visible,
} from "./flowIndex";
import { type FlowStep, type FlowStepGraph, flowStepTargets } from "./flowPick";
import {
  type Camera,
  contains,
  fitCamera,
  homeCamera,
  type KeyCorner,
  keyCorner,
  type Rect,
  titleLines,
  visibleRect,
  type ZoomBand,
  zoomAround,
  zoomBand,
  zoomLimits,
} from "./flowView";
import { HoverBox } from "./HoverBox";
import { edgePath, traceRun } from "./layout/levelLayout";

export type { FlowTone } from "./flowColors";

/** What one box says, by the layout's node index. */
export interface FlowNodeContent {
  readonly id: string;
  readonly title: string;
  /** A short kind mark, drawn as a chip before the title. */
  readonly mark?: string;
  /** The kind's colour: one of the theme's terminal hues. */
  readonly tone?: FlowTone;
  /** A second line, shown only when the whole box is readable. */
  readonly detail?: string;
}

/** One edge, by the layout's edge index. A wait edge is drawn in its own style. */
export interface FlowEdgeContent {
  readonly id: string;
  readonly kind: "level" | "wait";
  /** How many links the line stands for; above one, the line says so. */
  readonly count?: number;
}

export interface FlowSurfaceProps {
  readonly layout: FlowLayout;
  /**
   * The spatial index the layout worker built for this layout and these box
   * sizes; the surface builds it itself, on the page, when it is left out.
   */
  readonly index?: FlowIndexParts;
  /** Box sizes by node index, as given to the layout. */
  readonly boxWidth: ArrayLike<number>;
  readonly boxHeight: ArrayLike<number>;
  readonly nodes: readonly FlowNodeContent[];
  readonly edges: readonly FlowEdgeContent[];
  /**
   * Each edge's upper and lower box, by edge and node index: what an arrow
   * key steps along. With none, the arrows step only across the flow.
   */
  readonly edgeEnds?: {
    readonly upper: Int32Array;
    readonly lower: Int32Array;
  };
  /** Each block's header text, by block index; none when left out. */
  readonly blockHeaders?: readonly string[];
  /** The boxes lit, by id; null when nothing is. */
  readonly lit?: ReadonlySet<string> | null;
  /** The edges lit, by id. */
  readonly litEdges?: ReadonlySet<string> | null;
  /** Dim what is not lit. */
  readonly dimmed?: boolean;
  readonly selected?: string | null;
  readonly pinned?: string | null;
  /**
   * A click on a box. A double click calls this once, for its first click,
   * then onNodeDoubleClick: its second click is not a click of its own.
   */
  readonly onNodeClick: (id: string) => void;
  /**
   * A double click on a box; also Enter on the box that has the keys, else
   * on the selected box, when onNodeEnter is left out.
   */
  readonly onNodeDoubleClick: (id: string) => void;
  /**
   * Enter on the box that has the keys, else on the selected box, for a view
   * that tells it apart from a double click: a double click's first click
   * reached onNodeClick, a key press did not.
   */
  readonly onNodeEnter?: (id: string) => void;
  /**
   * The P key on the box that has the keys, else on the selected box: a way
   * to pin that never depends on how fast two clicks come.
   */
  readonly onNodePin: (id: string) => void;
  /** An arrow key reached a box, or a box was picked from a step's list. */
  readonly onNodeStep: (id: string) => void;
  /** Esc with a box pinned: the pin goes, the selection stays. */
  readonly onUnpin: () => void;
  /** Esc with a box selected and none pinned. */
  readonly onClearSelection: () => void;
  readonly onBackgroundClick: () => void;
  /** The surface's accessible name. */
  readonly label: string;
  /**
   * A box to bring into view, by id: centred when any of it is out of view,
   * and given the keys when `focus` is set. Each new `seq` asks again; a
   * box this layout lacks waits for a layout that has it.
   *
   * With `edge`, the view is read at that moment and the camera takes the
   * smallest move that shows the box whole, {@link FIT_PAD} in from the
   * view's edge, at the same zoom; a box this layout lacks is let go, as the
   * ask is about the drawing on screen.
   */
  readonly reveal?: {
    readonly id: string;
    readonly seq: number;
    readonly focus: boolean;
    readonly edge?: boolean;
  } | null;
  /** Told each `reveal` done, by its `seq`, so the caller can let it go:
   * a surface drawn again later asks nothing again. */
  readonly onRevealed?: (seq: number) => void;
  /** A pin draws only the pinned box's chain, so the help says so. */
  readonly pinShowsChain?: boolean;
  /** The caller names the pinned box itself, so the strip under a narrow
   * drawing does not name it again. */
  readonly pinNamed?: boolean;
  /** The hover box shows for this box: a pointer rested on it, or the keys. */
  readonly onNodeHover?: (id: string) => void;
  /** The hover box went. */
  readonly onHoverEnd?: () => void;
  /** What the strip under a narrow drawing holds after the selected box's
   * title, for that box, by its id. */
  readonly stripAction?: (id: string) => ReactNode;
}

/** Room round the drawing when it is fitted, in screen px. */
const FIT_PAD = 32;
/** The view's margin: what is rendered reaches this share of the view past each side. */
const MARGIN = 0.5;
/** A rendered window more than this many times the margined view's area is made again. */
const WINDOW_SLACK = 4;
/** Past this many boxes or runs in the window, the view draws on a canvas. */
const DOM_NODE_LIMIT = 1500;
const DOM_RUN_LIMIT = 4000;
/** How far a pointer moves before a press becomes a pan, in screen px. */
const DRAG_SLOP_PX = 4;
/** One Shift and arrow key's pan, in screen px. */
const KEY_PAN_PX = 80;
const KEY_ZOOM = 1.25;
/** A wheel's line, in px, for a wheel that counts in lines. */
const WHEEL_LINE_PX = 16;
/** An arrowhead's length, in layout px. */
const ARROW = 11;
/** Below this zoom a block header's words would be under 10 px: none are drawn. */
const HEADER_MIN_K = 0.5;
/** The key's room from the view's edges, in screen px. */
const KEY_INSET = 8;
/**
 * A surface narrower than this, in rem, folds its key to one button: the key
 * is up to 20rem wide, so below twice that it would cover a large part of the
 * view whatever corner it took.
 */
const KEY_FOLD_REM = 40;
/** How far a click on the canvas reaches for a box, in screen px. */
const PICK_REACH_PX = 2;
/**
 * A key sample's line, in its own units (sixteen to the rem): two whole
 * repeats of the longest dash pattern, so every pattern reads as itself.
 */
const KEY_SAMPLE =
  2 *
  Math.max(
    ...Object.values(EDGE_DASH).map((d) => d.reduce((s, v) => s + v, 0)),
  );

/** What each arrow key steps to, by the flow's direction: the keys turn with it. */
const STEP_KEYS: Record<
  FlowLayout["direction"],
  Readonly<Partial<Record<string, FlowStep>>>
> = {
  RIGHT: {
    ArrowLeft: "up",
    ArrowRight: "down",
    ArrowUp: "before",
    ArrowDown: "after",
  },
  DOWN: {
    ArrowUp: "up",
    ArrowDown: "down",
    ArrowLeft: "before",
    ArrowRight: "after",
  },
};

/** What each key entry says. The words name the line's look, not only its colour. */
const KEY_WORDS: Record<KeyStyle | "lit", string> = {
  line: "Edge (solid)",
  wait: "Wait (dotted)",
  flat: "Within one level (long dashes)",
  reversed: "Against the flow (short dashes)",
  straight: "Not routed, drawn straight (dash-dot)",
  lit: "Lit: the chain of the selected box",
};

/** The class of each key entry's sample line: its edge's own. */
const KEY_LINE_CLASS: Record<KeyStyle | "lit", string> = {
  line: "flow-line",
  wait: "flow-line flow-line--wait",
  flat: "flow-line flow-line--flat",
  reversed: "flow-line flow-line--reversed",
  straight: "flow-line flow-line--straight",
  lit: "flow-line",
};

/** The pin drawn in the pinned box's corner: a push pin, its point down left. */
export const PIN_PATH =
  "M10 1 15 6 13.5 6.8 10.2 10.1 10.6 13.4 9.2 14.8 6.1 11.7 1.9 15.9 0.1 14.1 4.3 9.9 1.2 6.8 2.6 5.4 5.9 5.8 9.2 2.5Z";

const NO_VISIBLE: Visible = { nodes: [], edges: [], trunks: [], blocks: [] };

interface ViewState {
  readonly cam: Camera;
  /** The part of the layout rendered now. */
  readonly win: Rect;
}

/**
 * The smallest shift that brings the span [a0, a1] inside [pad, room - pad].
 * A span too long for that margin shares what room is left equally on both
 * sides; one longer than the room has its start put at pad.
 */
function edgeShift(a0: number, a1: number, room: number, pad: number): number {
  const span = a1 - a0;
  if (span > room) return pad - a0;
  const lo = Math.min(pad, (room - span) / 2);
  if (a0 < lo) return lo - a0;
  if (a1 > room - lo) return room - lo - a1;
  return 0;
}

const area = (r: Rect) => Math.max(0, r.x1 - r.x0) * Math.max(0, r.y1 - r.y0);

/** The window for a camera: kept while it still holds the view and is not far bigger. */
function nextWindow(old: Rect | null, cam: Camera, w: number, h: number): Rect {
  const view = visibleRect(cam, w, h, 0);
  if (
    old !== null &&
    contains(old, view) &&
    area(old) <= WINDOW_SLACK * area(visibleRect(cam, w, h, MARGIN))
  ) {
    return old;
  }
  return visibleRect(cam, w, h, MARGIN);
}

/** Whether a scroller has room to scroll by a wheel's deltas: it overflows and is not at that end. */
function canScroll(el: HTMLElement, dx: number, dy: number): boolean {
  const down = el.scrollHeight - el.clientHeight - el.scrollTop;
  const right = el.scrollWidth - el.clientWidth - el.scrollLeft;
  // Under a px left is the end: a zoomed page scrolls by fractions.
  return (
    (dy > 0 && down >= 1) ||
    (dy < 0 && el.scrollTop >= 1) ||
    (dx > 0 && right >= 1) ||
    (dx < 0 && el.scrollLeft >= 1)
  );
}

const round = (v: number) => Math.round(v * 10) / 10;

/** Builds an SVG path's text from the moves traceRun makes. */
class SvgPath {
  d = "";
  moveTo(x: number, y: number) {
    this.d += `M${round(x)} ${round(y)}`;
  }
  lineTo(x: number, y: number) {
    this.d += `L${round(x)} ${round(y)}`;
  }
  bezierCurveTo(
    c1x: number,
    c1y: number,
    c2x: number,
    c2y: number,
    x: number,
    y: number,
  ) {
    this.d += `C${round(c1x)} ${round(c1y)} ${round(c2x)} ${round(c2y)} ${round(x)} ${round(y)}`;
  }
}

/** An SVG path through a run of points, as traceRun draws it. */
function runPath(
  points: ArrayLike<number>,
  from: number,
  to: number,
  layout: FlowLayout,
): string {
  const path = new SvgPath();
  traceRun(points, from, to, layout.direction, layout.bend, path);
  return path.d;
}

/** The point halfway along a run of points, by length. */
function midPoint(
  points: ArrayLike<number>,
  from: number,
  to: number,
): [number, number] {
  let total = 0;
  for (let p = from + 1; p < to; p += 1) {
    total += Math.hypot(
      points[2 * p] - points[2 * p - 2],
      points[2 * p + 1] - points[2 * p - 1],
    );
  }
  let left = total / 2;
  for (let p = from + 1; p < to; p += 1) {
    const x0 = points[2 * p - 2];
    const y0 = points[2 * p - 1];
    const step = Math.hypot(points[2 * p] - x0, points[2 * p + 1] - y0);
    if (step >= left && step > 0) {
      const t = left / step;
      return [x0 + t * (points[2 * p] - x0), y0 + t * (points[2 * p + 1] - y0)];
    }
    left -= step;
  }
  return [points[2 * from], points[2 * from + 1]];
}

/** Where the boxes of the first level lie across the flow; none when it has none. */
function firstLevel(
  index: FlowIndex,
): { start: number; end: number } | undefined {
  const { layout, levelStart, levelNodes } = index;
  if (levelStart.length < 2) return undefined;
  const right = layout.direction === "RIGHT";
  let start = Number.POSITIVE_INFINITY;
  let end = Number.NEGATIVE_INFINITY;
  for (let j = levelStart[0]; j < levelStart[1]; j += 1) {
    const i = levelNodes[j];
    const at = right ? layout.y[i] : layout.x[i];
    start = Math.min(start, at);
    end = Math.max(end, at + (right ? index.boxHeight[i] : index.boxWidth[i]));
  }
  return start <= end ? { start, end } : undefined;
}

/**
 * Keeps the theme's computed colours current while the surface is open; its
 * version moves whenever anything the canvas reads moves: a theme variable,
 * the mode or the root's font size, all set on the root's style or class.
 */
function useThemeVars(): { vars: Record<string, string>; version: number } {
  const [state, setState] = useState({
    vars: {} as Record<string, string>,
    version: 0,
  });
  useEffect(() => {
    const root = document.documentElement;
    let last: string | null = null;
    const update = () => {
      const style = window.getComputedStyle(root);
      const read = (name: string) => style.getPropertyValue(name).trim();
      const mode = rootColorMode(root);
      const signature = flowThemeSignature(read, mode, style.fontSize);
      if (signature === last) return;
      last = signature;
      const vars = flowThemeVars(read, mode, canvasResolver() ?? undefined);
      setState((s) => ({ vars, version: s.version + 1 }));
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(root, {
      attributes: true,
      attributeFilter: ["style", "class"],
    });
    const scheme = window.matchMedia?.("(prefers-color-scheme: dark)");
    scheme?.addEventListener("change", update);
    return () => {
      observer.disconnect();
      scheme?.removeEventListener("change", update);
    };
  }, []);
  return state;
}

/** The colours the canvas draws with, read from the surface's own style. */
function readCanvasColors(host: HTMLElement): OverviewColors {
  const style = window.getComputedStyle(host);
  const read = (name: string, behind: string) =>
    style.getPropertyValue(name).trim() ||
    style.getPropertyValue(behind).trim();
  const tone: Record<string, string> = {};
  for (const hue of ["blue", "magenta", "yellow", "green", "cyan", "red"]) {
    tone[hue] = read(`--flow-tone-${hue}`, `--terminal-ansi-${hue}`);
  }
  return {
    line: read("--muted-foreground", "--foreground"),
    lit: read("--primary", "--foreground"),
    wait: read("--flow-wait", "--terminal-ansi-yellow"),
    box: read("--muted-foreground", "--foreground"),
    card: read("--card", "--background"),
    selected: read("--flow-ring", "--foreground"),
    pinned: read("--flow-pin", "--primary"),
    tone,
  };
}

/** The device px per css px, kept current as the window moves between screens. */
function usePixelRatio(): number {
  const [ratio, setRatio] = useState(() => window.devicePixelRatio || 1);
  useEffect(() => {
    const query = window.matchMedia?.(`(resolution: ${ratio}dppx)`);
    if (!query) return;
    const update = () => setRatio(window.devicePixelRatio || 1);
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, [ratio]);
  return ratio;
}

export function FlowSurface({
  layout,
  index: builtIndex,
  boxWidth,
  boxHeight,
  nodes,
  edges,
  edgeEnds,
  blockHeaders,
  lit = null,
  litEdges = null,
  dimmed = false,
  selected = null,
  pinned = null,
  onNodeClick,
  onNodeDoubleClick,
  onNodeEnter = onNodeDoubleClick,
  onNodePin,
  onNodeStep,
  onUnpin,
  onClearSelection,
  onBackgroundClick,
  label,
  reveal,
  onRevealed,
  pinShowsChain = false,
  pinNamed = false,
  onNodeHover,
  onHoverEnd,
  stripAction,
}: FlowSurfaceProps): ReactElement {
  const hostRef = useRef<HTMLElement>(null);
  const keyRef = useRef<HTMLDivElement>(null);
  const stripRef = useRef<HTMLDivElement>(null);
  const paneRef = useRef<HTMLDivElement>(null);
  const stepRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const hoverRef = useRef<HTMLDivElement>(null);
  const markerId = useId().replace(/[^a-zA-Z0-9]/g, "");
  const helpId = `flow-help-${markerId}`;
  const keyListId = `flow-key-${markerId}`;
  const theme = useThemeVars();
  const pixelRatio = usePixelRatio();

  const index: FlowIndex = useMemo(
    () =>
      builtIndex === undefined
        ? buildFlowIndex(layout, boxWidth, boxHeight)
        : joinFlowIndex(builtIndex, layout, boxWidth, boxHeight),
    [builtIndex, layout, boxWidth, boxHeight],
  );
  const heights = useMemo(() => {
    let lo = Number.POSITIVE_INFINITY;
    let hi = 0;
    for (let i = 0; i < layout.x.length; i += 1) {
      lo = Math.min(lo, boxHeight[i]);
      hi = Math.max(hi, boxHeight[i]);
    }
    return { lo: Number.isFinite(lo) ? lo : 0, hi };
  }, [layout, boxHeight]);
  const edgeIndex = useMemo(() => {
    const map = new Map<string, number>();
    edges.forEach((e, k) => {
      map.set(e.id, k);
    });
    return map;
  }, [edges]);
  const nodeIndex = useMemo(
    () => new Map(nodes.map((node, i) => [node.id, i])),
    [nodes],
  );
  // What an arrow key steps along: the level edges each way, and the columns.
  const stepGraph = useMemo<FlowStepGraph>(() => {
    const { levelStart, levelNodes } = index;
    const columns = levelStart.length - 1;
    const near =
      edgeEnds === undefined || edgeEnds.upper.length > edges.length
        ? null
        : flowAdjacency({
            nodes,
            edges,
            upper: edgeEnds.upper,
            lower: edgeEnds.lower,
          });
    const walk =
      (side: "up" | "down") =>
      (box: number): number[] => {
        if (near === null || edgeEnds === undefined) return [];
        const out = near[side];
        const to = side === "up" ? edgeEnds.upper : edgeEnds.lower;
        const found: number[] = [];
        for (let j = out.start[box]; j < out.start[box + 1]; j += 1) {
          found.push(to[out.edges[j]]);
        }
        return found;
      };
    return {
      columns,
      column: (level) =>
        level < 0 || level >= columns
          ? []
          : levelNodes.subarray(levelStart[level], levelStart[level + 1]),
      level: (box) => layout.level[box] ?? -1,
      up: walk("up"),
      down: walk("down"),
    };
  }, [index, layout, nodes, edges, edgeEnds]);
  // The box the hover box shows, once its rest is done. What starts the rest
  // (a pointer or the keys) is kept, so a blur ends only the keys' own.
  const [hoverId, setHoverId] = useState<string | null>(null);
  const hoverBy = useRef<"pointer" | "focus">("pointer");
  const hoverTold = useRef({ onNodeHover, onHoverEnd });
  hoverTold.current = { onNodeHover, onHoverEnd };
  // A press hides the hover box at once but keeps the chain the hover lit
  // until the press ends, so a click that picks the box never shows its
  // chain dark while the button is down. "owed" is an end held back.
  const pressHold = useRef<"none" | "held" | "owed">("none");
  const [hover] = useState(() =>
    createFlowHover((id) => {
      setHoverId(id);
      if (id !== null) {
        if (pressHold.current === "owed") pressHold.current = "held";
        hoverTold.current.onNodeHover?.(id);
      } else if (pressHold.current === "none") hoverTold.current.onHoverEnd?.();
      else pressHold.current = "owed";
    }),
  );
  /** Ends a press's hold, telling the end it held back, if any. */
  const releasePress = useCallback(() => {
    const owed = pressHold.current === "owed";
    pressHold.current = "none";
    if (owed) hoverTold.current.onHoverEnd?.();
  }, []);
  const pressedOn = useRef<EventTarget | null>(null);
  // The surface going ends its hover, a held one too.
  useEffect(
    () => () => {
      hover.clear();
      releasePress();
    },
    [hover, releasePress],
  );
  // Esc ends a shown box while the keys are on the surface or on nothing,
  // before the surface's own keys take it; it is listened for only while a
  // box shows.
  const hoverOpen = hoverId !== null;
  useEffect(() => {
    if (!hoverOpen) return;
    const onKeyDown = (event: KeyboardEvent): void => {
      if (!hoverTakesEsc(event, hostRef.current)) return;
      event.preventDefault();
      hover.clear();
    };
    window.addEventListener("keydown", onKeyDown, { capture: true });
    return () =>
      window.removeEventListener("keydown", onKeyDown, { capture: true });
  }, [hoverOpen, hover]);
  // A new drawing ends it before it paints.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each new index is a new drawing.
  useLayoutEffect(() => {
    hover.clear();
  }, [hover, index]);
  // A press that gives a box the keys shows nothing; the keys' own focus does.
  const pressed = useRef(false);
  // Focus the browser rings as the keys' own (:focus-visible), so a box
  // focused by script after a click shows nothing either; where the query
  // is unknown, every focus but a press's counts.
  const keyFocus = (el: Element | null) => {
    if (el === null) return false;
    try {
      return el.matches(":focus-visible");
    } catch {
      return true;
    }
  };
  const loops = useMemo(() => selfLoops(index), [index]);
  const straight = useMemo(() => straightEnds(index), [index]);
  const note = useMemo(() => edgeNotesText(edgeNotes(layout)), [layout]);
  // A chain lit for the hover box alone adds no row: the key keeps its size
  // and its corner while a pointer rests, and while a press holds that
  // chain. An owed end is always told at its release, which draws again.
  const hoverLit = hoverId !== null || pressHold.current === "owed";
  const litShown =
    ((litEdges !== null && litEdges.size > 0) ||
      (lit !== null && lit.size > 0)) &&
    !(hoverLit && selected === null && pinned === null);
  const keyRows = useMemo(() => {
    const rows: (KeyStyle | "lit")[] = keyStyles(layout, edges);
    if (litShown) rows.push("lit");
    return rows;
  }, [layout, edges, litShown]);
  const selectedTitle = useMemo(
    () =>
      selected === null
        ? null
        : (nodes.find((n) => n.id === selected)?.title ?? null),
    [nodes, selected],
  );
  // The selected box's title as the key and the strip say it.
  const titleText =
    selectedTitle === null
      ? null
      : `${selected === pinned ? "Pinned" : "Selected"}: ${selectedTitle}`;
  // The strip leaves out a pinned box the caller names already.
  const stripTitle = pinNamed && selected === pinned ? null : titleText;
  const [corner, setCorner] = useState<KeyCorner>("bottom-left");
  const litEdgeList = useMemo(() => {
    const out: number[] = [];
    if (litEdges !== null) {
      for (const id of litEdges) {
        const e = edgeIndex.get(id);
        if (e !== undefined) out.push(e);
      }
    }
    return out;
  }, [litEdges, edgeIndex]);

  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const sizeRef = useRef(size);
  sizeRef.current = size;
  const [view, setView] = useState<ViewState | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;
  const fitRef = useRef<{ index: FlowIndex; k: number } | null>(null);
  // The box that has the keys, with the index its number belongs to: a
  // number from another layout names another box, so it counts as none.
  const [focusedAt, setFocusedAt] = useState<{
    box: number;
    index: FlowIndex;
  } | null>(null);
  const focused =
    focusedAt !== null && focusedAt.index === index ? focusedAt.box : null;
  // The box that has the keys while the canvas shows, the same way: the
  // surface holds the keys meanwhile, and gives them back when the box is on
  // the page again, if it is still of this layout.
  const parked = useRef<{ box: number; index: FlowIndex } | null>(null);
  // The camera with every move so far, ahead of the view until the next frame.
  const camRef = useRef<Camera | null>(null);
  const frameRef = useRef<number | null>(null);

  // The view is the surface less the title strip, when one shows.
  useLayoutEffect(() => {
    const pane = paneRef.current;
    if (pane === null) return;
    const measure = (w: number, h: number) =>
      setSize((s) => (s !== null && s.w === w && s.h === h ? s : { w, h }));
    measure(pane.clientWidth, pane.clientHeight);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (box) measure(box.width, box.height);
    });
    observer.observe(pane);
    return () => observer.disconnect();
  }, []);

  // One rem in css px, read again whenever the theme's version moves, which
  // the root's font size moves too.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the version stands for the root's font size.
  const remPx = useMemo(
    () =>
      Number.parseFloat(
        window.getComputedStyle(document.documentElement).fontSize,
      ) || 16,
    [theme.version],
  );
  // A narrow surface folds the key to a button and shows the selected
  // title in a strip under the drawing.
  const folded = size !== null && size.w < KEY_FOLD_REM * remPx;
  const [keyOpenState, setKeyOpen] = useState(false);
  const keyOpen = folded && keyOpenState;
  useEffect(() => {
    if (!folded) setKeyOpen(false);
  }, [folded]);

  // The flow's start: fitted while it reads, else its first level.
  const startCamera = useCallback(
    (w: number, h: number) =>
      homeCamera(
        layout.width,
        layout.height,
        w,
        h,
        FIT_PAD,
        layout.direction,
        firstLevel(index),
      ),
    [index, layout],
  );

  // The whole flow fitted, or its start.
  const jumpTo = useCallback(
    (whole: boolean) => {
      const s = sizeRef.current;
      if (s === null || s.w === 0 || s.h === 0) return;
      const fit = fitCamera(layout.width, layout.height, s.w, s.h, FIT_PAD);
      const cam = whole ? fit : startCamera(s.w, s.h);
      fitRef.current = { index, k: fit.k };
      camRef.current = cam;
      hover.clear();
      setView({ cam, win: nextWindow(null, cam, s.w, s.h) });
    },
    [index, layout, startCamera, hover],
  );

  // The key's size: measured when its words change, and on every resize, so
  // a long selected title or a note moves it out of the way too.
  const [keySize, setKeySize] = useState({ w: 0, h: 0 });
  const measureKey = useCallback(() => {
    const el = keyRef.current;
    if (el === null) return;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    setKeySize((s) => (s.w === w && s.h === h ? s : { w, h }));
  }, []);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the key's words change its size.
  useLayoutEffect(() => {
    measureKey();
  }, [measureKey, keyRows, titleText, note, folded, keyOpen]);
  useLayoutEffect(() => {
    const el = keyRef.current;
    if (el === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measureKey);
    observer.observe(el);
    return () => observer.disconnect();
  }, [measureKey]);

  // The key's corner: where it covers no box at the flow's start, chosen
  // again when the flow, the view's size or the key's size changes.
  useLayoutEffect(() => {
    if (size === null || size.w === 0 || size.h === 0) return;
    setCorner(
      keyCorner(
        (rect) => queryNodes(index, rect).length,
        startCamera(size.w, size.h),
        size.w,
        size.h,
        keySize.w,
        keySize.h,
        KEY_INSET,
      ),
    );
  }, [index, size, startCamera, keySize]);

  // A new layout opens at its home, before the first paint.
  useLayoutEffect(() => {
    if (size === null || size.w === 0 || size.h === 0) return;
    if (fitRef.current?.index === index) {
      // A new size fits the flow at a new zoom, and so moves the zoom limits.
      fitRef.current = {
        index,
        k: fitCamera(layout.width, layout.height, size.w, size.h, FIT_PAD).k,
      };
      setView((v) =>
        v === null
          ? v
          : { cam: v.cam, win: nextWindow(v.win, v.cam, size.w, size.h) },
      );
      return;
    }
    jumpTo(false);
  }, [index, size, jumpTo, layout]);

  const limits = zoomLimits(fitRef.current?.k ?? 1);
  // The camera moves in camRef at once and reaches the view once a frame;
  // a key's move reaches it at once.
  const commit = useCallback(() => {
    frameRef.current = null;
    const s = sizeRef.current;
    const cam = camRef.current;
    if (s === null || cam === null) return;
    setView((v) =>
      v === null || v.cam === cam
        ? v
        : { cam, win: nextWindow(v.win, cam, s.w, s.h) },
    );
  }, []);
  const move = useCallback(
    (next: (cam: Camera) => Camera, now = false) => {
      const base = camRef.current ?? viewRef.current?.cam;
      if (base === undefined || sizeRef.current === null) return;
      // The hover box stands beside its box: a camera move ends it.
      hover.clear();
      camRef.current = next(base);
      if (now) {
        if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
        commit();
      } else if (frameRef.current === null) {
        frameRef.current = requestAnimationFrame(commit);
      }
    },
    [commit, hover],
  );
  useEffect(
    () => () => {
      if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
    },
    [],
  );
  const limitsRef = useRef(limits);
  limitsRef.current = limits;
  const zoomBy = useCallback(
    (factor: number, sx?: number, sy?: number, now = false) => {
      const s = sizeRef.current;
      if (s === null) return;
      move(
        (cam) =>
          zoomAround(
            cam,
            factor,
            sx ?? s.w / 2,
            sy ?? s.h / 2,
            limitsRef.current,
          ),
        now,
      );
    },
    [move],
  );

  // The wheel: two fingers pan, a pinch (ctrl with the wheel) zooms about the
  // pointer. Attached by hand so it can stop the page from scrolling.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const onWheel = (e: WheelEvent) => {
      // Over the open step list, the wheel scrolls its names while they can
      // scroll that way, and else moves nothing; a pinch still zooms.
      const step = stepRef.current;
      if (
        !e.ctrlKey &&
        !e.metaKey &&
        step !== null &&
        e.target instanceof Node &&
        step.contains(e.target)
      ) {
        const list = step.querySelector<HTMLElement>('[role="listbox"]');
        if (list?.contains(e.target) && canScroll(list, e.deltaX, e.deltaY)) {
          return;
        }
        e.preventDefault();
        return;
      }
      e.preventDefault();
      // A wheel counts in px, in lines, or in pages: a page is the view's size.
      const unitX =
        e.deltaMode === 1
          ? WHEEL_LINE_PX
          : e.deltaMode === 2
            ? host.clientWidth
            : 1;
      const unitY =
        e.deltaMode === 1
          ? WHEEL_LINE_PX
          : e.deltaMode === 2
            ? host.clientHeight
            : 1;
      if (e.ctrlKey || e.metaKey) {
        const box = host.getBoundingClientRect();
        zoomBy(
          Math.exp(-e.deltaY * Math.min(unitY, WHEEL_LINE_PX) * 0.01),
          e.clientX - box.left,
          e.clientY - box.top,
        );
      } else {
        move((cam) => ({
          ...cam,
          x: cam.x - e.deltaX * unitX,
          y: cam.y - e.deltaY * unitY,
        }));
      }
    };
    host.addEventListener("wheel", onWheel, { passive: false });
    return () => host.removeEventListener("wheel", onWheel);
  }, [move, zoomBy]);

  const k = view?.cam.k ?? 1;
  // When even the tallest box is only a mark, the page has no words to show:
  // the canvas draws the marks, and the window is not looked up at all.
  const allMarks = zoomBand(k, heights.hi) === "mark";
  const win = view?.win ?? null;
  const visible = useMemo(
    () => (win === null || allMarks ? NO_VISIBLE : queryVisible(index, win)),
    [index, win, allMarks],
  );
  const overview =
    allMarks ||
    visible.nodes.length > DOM_NODE_LIMIT ||
    visible.edges.length + visible.trunks.length > DOM_RUN_LIMIT;

  // Every box draws the same at any k inside one band, so the boxes are
  // drawn again on a zoom only when a band changes; when the tallest and the
  // shortest box differ in band, on every zoom.
  const bandOf = (h: number) => `${zoomBand(k, h)}${titleLines(k, h)}`;
  const bandLo = bandOf(heights.lo);
  const bandKey = bandLo === bandOf(heights.hi) ? bandLo : k;
  const headersShown = k >= HEADER_MIN_K;

  // biome-ignore lint/correctness/useExhaustiveDependencies: bandKey stands for k, see above.
  const content = useMemo(() => {
    if (win === null || overview) return null;
    const shown = lit !== null && dimmed;
    // A lit edge draws its whole line, its trunk's part too, so it is drawn
    // when that part is in view even if its own points are not.
    const drawn = new Set(visible.edges);
    const trunkShown = new Set(visible.trunks);
    if (litEdges !== null) {
      for (const id of litEdges) {
        const e = edgeIndex.get(id);
        if (e !== undefined && trunkShown.has(layout.trunkOf[e])) drawn.add(e);
      }
    }
    const lines: {
      key: string;
      d: string;
      cls: string;
      dash?: string;
      on: boolean;
      dim: boolean;
      arrow: string | null;
    }[] = [];
    for (const t of visible.trunks) {
      lines.push({
        key: `t${t}`,
        d: runPath(
          layout.trunkPoints,
          layout.trunkStart[t],
          layout.trunkStart[t + 1],
          layout,
        ),
        cls: "flow-line flow-trunk",
        on: false,
        dim: shown,
        arrow: null,
      });
    }
    for (const e of drawn) {
      const run = edgeRun(layout, e);
      if (run === null) continue;
      const route = layout.route[e];
      const style = edgeStyle(route, edges[e]?.kind);
      const wait = style === "wait" || style === "waitStraight";
      const on = litEdges?.has(edges[e]?.id ?? "") ?? false;
      const whole = on && layout.trunkOf[e] >= 0 ? edgePath(layout, e) : null;
      const loop = loops.get(e);
      let cls = "flow-line";
      if (wait) cls += " flow-line--wait";
      if (style === "straight" || style === "waitStraight") {
        cls += " flow-line--straight";
      }
      if (style === "flat") cls += " flow-line--flat";
      if (style === "reversed") cls += " flow-line--reversed";
      if (loop !== undefined) cls += " flow-line--loop";
      let d: string;
      if (loop !== undefined) {
        const path = new SvgPath();
        traceLoop(loop, path);
        d = path.d;
      } else if (drawnStraight(route)) {
        const path = new SvgPath();
        const ends = straight.get(e);
        if (ends === undefined) {
          traceStraight(layout.points, run[0], run[1], path);
        } else traceStraight(ends, 0, ends.length / 2, path);
        d = path.d;
      } else if (whole !== null) {
        d = runPath(whole, 0, whole.length / 2, layout);
      } else d = runPath(layout.points, run[0], run[1], layout);
      lines.push({
        key: `e${e}`,
        d,
        cls,
        dash: dashArray(style),
        on,
        dim: shown && !on,
        arrow: wait ? "wait" : on ? "lit" : "rest",
      });
    }
    // Lit lines last, so they sit on top.
    lines.sort((a, b) => Number(a.on) - Number(b.on));

    // A line that stands for several links says how many, halfway along it.
    const counts: ReactElement[] = [];
    for (const e of drawn) {
      const count = edges[e]?.count ?? 1;
      const run = count > 1 ? edgeRun(layout, e) : null;
      if (run === null) continue;
      const ends = straight.get(e);
      const [x, y] =
        drawnStraight(layout.route[e]) && ends !== undefined
          ? midPoint(ends, 0, ends.length / 2)
          : midPoint(layout.points, run[0], run[1]);
      const upper = edgeEnds?.upper[e];
      const lower = edgeEnds?.lower[e];
      const between =
        upper === undefined || lower === undefined
          ? ""
          : ` between ${nodes[upper]?.title ?? ""} and ${nodes[lower]?.title ?? ""}`;
      const on = litEdges?.has(edges[e]?.id ?? "") ?? false;
      counts.push(
        <span
          key={`c${e}`}
          className="flow-edge-count"
          role="img"
          aria-label={`${count} links${between}`}
          data-dim={shown && !on ? "" : undefined}
          style={{ left: x, top: y }}
        >
          {`${count} links`}
        </span>,
      );
    }

    const ids =
      visible.nodes.includes(focused ?? -1) ||
      focused === null ||
      focused >= nodes.length
        ? visible.nodes
        : [...visible.nodes, focused];
    const boxes = ids.map((i) => {
      const node = nodes[i];
      if (node === undefined) return null;
      const band: ZoomBand = zoomBand(k, boxHeight[i]);
      const on = lit?.has(node.id) ?? false;
      const isPinned = pinned === node.id;
      const isSelected = selected === node.id;
      return (
        <button
          type="button"
          key={node.id}
          className="flow-box"
          data-flow-node={i}
          data-band={band}
          data-lines={
            band === "title" ? titleLines(k, boxHeight[i]) : undefined
          }
          data-tone={node.tone}
          data-lit={on && lit !== null ? "" : undefined}
          data-dim={shown && !on ? "" : undefined}
          data-selected={isSelected ? "" : undefined}
          data-pinned={isPinned ? "" : undefined}
          aria-current={isSelected ? "true" : undefined}
          aria-label={[
            node.title,
            ...(isSelected ? ["selected"] : []),
            ...(isPinned ? ["pinned"] : []),
          ].join(", ")}
          style={{
            left: layout.x[i],
            top: layout.y[i],
            width: boxWidth[i],
            height: boxHeight[i],
          }}
        >
          {band !== "mark" && node.mark !== undefined && (
            <span className="flow-box-mark" aria-hidden="true">
              {node.mark}
            </span>
          )}
          {band !== "mark" && (
            <span className="flow-box-text" aria-hidden="true">
              <span className="flow-box-title">{node.title}</span>
              {band === "full" && node.detail !== undefined && (
                <span className="flow-box-detail">{node.detail}</span>
              )}
            </span>
          )}
          {isPinned && (
            <svg
              className="flow-box-pin"
              aria-hidden="true"
              viewBox="0 0 16 16"
            >
              <path d={PIN_PATH} />
            </svg>
          )}
        </button>
      );
    });

    const headers =
      blockHeaders === undefined ||
      layout.blockHeader.length === 0 ||
      !headersShown
        ? []
        : visible.blocks.map((b) =>
            blockHeaders[b] === undefined ? null : (
              <div
                key={`h${b}`}
                className="flow-block-header"
                // Its words run along x, and stop at the label's reach:
                // the room the layout keeps wait edges off.
                style={{
                  left: layout.blockHeader[4 * b],
                  top: layout.blockHeader[4 * b + 1],
                  width: Math.min(
                    layout.blockHeader[4 * b + 2],
                    layout.blockLabel,
                  ),
                  height: layout.blockHeader[4 * b + 3],
                }}
              >
                <span>{blockHeaders[b]}</span>
              </div>
            ),
          );

    const w = win.x1 - win.x0;
    const h = win.y1 - win.y0;
    return (
      <>
        <svg
          className="flow-edges"
          aria-hidden="true"
          style={{ left: win.x0, top: win.y0, width: w, height: h }}
          viewBox={`${win.x0} ${win.y0} ${w} ${h}`}
        >
          <defs>
            {(["rest", "lit", "wait"] as const).map((kind) => (
              <marker
                key={kind}
                id={`${markerId}-${kind}`}
                viewBox="0 0 10 10"
                refX={9}
                refY={5}
                markerUnits="userSpaceOnUse"
                markerWidth={ARROW}
                markerHeight={ARROW}
                orient="auto"
              >
                <path
                  className={
                    kind === "rest"
                      ? "flow-arrow"
                      : `flow-arrow flow-arrow--${kind}`
                  }
                  d="M0,1 L10,5 L0,9 z"
                />
              </marker>
            ))}
          </defs>
          {blockHeaders !== undefined &&
            visible.blocks.map((b) => (
              <rect
                key={`b${b}`}
                className="flow-block"
                x={layout.blockBox[4 * b] - 8}
                y={layout.blockBox[4 * b + 1] - 8}
                width={layout.blockBox[4 * b + 2] + 16}
                height={layout.blockBox[4 * b + 3] + 16}
                rx={12}
              />
            ))}
          {lines.map((line) => (
            <path
              key={line.key}
              className={line.cls}
              d={line.d}
              strokeDasharray={line.dash}
              data-lit={line.on ? "" : undefined}
              data-dim={line.dim ? "" : undefined}
              markerEnd={
                line.arrow === null || line.dim
                  ? undefined
                  : `url(#${markerId}-${line.arrow})`
              }
            />
          ))}
        </svg>
        {counts}
        {headers}
        {boxes}
      </>
    );
  }, [
    win,
    overview,
    bandKey,
    headersShown,
    visible,
    layout,
    nodes,
    edges,
    edgeEnds,
    edgeIndex,
    loops,
    straight,
    blockHeaders,
    lit,
    litEdges,
    dimmed,
    selected,
    pinned,
    focused,
    boxWidth,
    boxHeight,
    markerId,
  ]);

  // The canvas, when zoomed far out: drawn at most once a frame, with what
  // is newest when the frame comes.
  const drawRef = useRef<OverviewInput | null>(null);
  const drawFrame = useRef<number | null>(null);
  // The colours and the rem, read from the style once per theme version
  // (which the root's font size moves too) and size.
  const paintRef = useRef<{
    key: string;
    colors: OverviewColors;
    remPx: number;
  } | null>(null);
  useEffect(() => {
    const host = hostRef.current;
    if (!overview || host === null || view === null || size === null) {
      drawRef.current = null;
      return;
    }
    const key = `${theme.version} ${size.w} ${size.h}`;
    if (paintRef.current?.key !== key) {
      paintRef.current = {
        key,
        colors: readCanvasColors(host),
        remPx:
          Number.parseFloat(
            window.getComputedStyle(document.documentElement).fontSize,
          ) || 16,
      };
    }
    drawRef.current = {
      index,
      nodes,
      edges,
      lit,
      litEdges: litEdgeList,
      dimmed,
      selected,
      pinned,
      loops,
      straight,
      cam: view.cam,
      width: size.w,
      height: size.h,
      dpr: pixelRatio,
      remPx: paintRef.current.remPx,
      colors: paintRef.current.colors,
    };
    if (drawFrame.current !== null) return;
    drawFrame.current = requestAnimationFrame(() => {
      drawFrame.current = null;
      const input = drawRef.current;
      const canvas = canvasRef.current;
      const ctx = canvas?.getContext("2d");
      if (input === null || canvas === null || !ctx) return;
      const pw = Math.round(input.width * input.dpr);
      const ph = Math.round(input.height * input.dpr);
      if (canvas.width !== pw) canvas.width = pw;
      if (canvas.height !== ph) canvas.height = ph;
      drawOverview(ctx, input);
    });
  }, [
    overview,
    view,
    size,
    index,
    nodes,
    edges,
    lit,
    litEdgeList,
    dimmed,
    selected,
    pinned,
    loops,
    straight,
    theme.version,
    pixelRatio,
  ]);

  // When the canvas takes over, the box that had the keys leaves the page:
  // the surface takes the keys, so they still pan and zoom. When the boxes
  // come back, that box takes them again, if the surface still has them.
  useLayoutEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    if (overview) {
      if (focused !== null && parked.current === null) {
        parked.current = { box: focused, index };
        host.focus({ preventScroll: true });
      }
      return;
    }
    const held = parked.current;
    if (held === null) return;
    if (
      held.index !== index ||
      held.box >= nodes.length ||
      document.activeElement !== host
    ) {
      parked.current = null;
      return;
    }
    const el = host.querySelector<HTMLElement>(
      `[data-flow-node="${held.box}"]`,
    );
    if (el !== null) {
      parked.current = null;
      el.focus({ preventScroll: true });
      return;
    }
    // Off the page: as the box with the keys it is drawn, then this runs again.
    setFocusedAt({ box: held.box, index });
  }, [overview, focused, index, nodes.length]);
  useEffect(
    () => () => {
      if (drawFrame.current !== null) cancelAnimationFrame(drawFrame.current);
    },
    [],
  );

  // Presses: a press that moves past the slop is a pan, and its click is
  // dropped; two pointers pinch.
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const drag = useRef<{
    x: number;
    y: number;
    cam: Camera;
    moved: boolean;
  } | null>(null);
  const pinch = useRef<{
    dist: number;
    cam: Camera;
    cx: number;
    cy: number;
  } | null>(null);

  const nodeAt = (
    target: EventTarget | null,
    clientX: number,
    clientY: number,
  ): string | null => {
    const el =
      target instanceof Element ? target.closest("[data-flow-node]") : null;
    if (el !== null)
      return nodes[Number(el.getAttribute("data-flow-node"))]?.id ?? null;
    const pane = paneRef.current;
    const v = viewRef.current;
    if (!overview || pane === null || v === null) return null;
    const box = pane.getBoundingClientRect();
    const lx = (clientX - box.left - v.cam.x) / v.cam.k;
    const ly = (clientY - box.top - v.cam.y) / v.cam.k;
    // The canvas draws the pinned box last, then the selected, then the lit.
    const above = (i: number) => {
      const id = nodes[i]?.id;
      if (id === undefined) return 0;
      if (id === pinned) return 3;
      if (id === selected) return 2;
      return lit?.has(id) ? 1 : 0;
    };
    const i = nodeAtPoint(index, lx, ly, PICK_REACH_PX / v.cam.k, above);
    return i < 0 ? null : (nodes[i]?.id ?? null);
  };

  // On the canvas no box is an element, so a resting pointer's box is looked
  // up at most once a frame, and only once the pointer is off the box it
  // rests on.
  const hoverPoint = useRef<{ x: number; y: number; type: string } | null>(
    null,
  );
  const hoverFrame = useRef<number | null>(null);
  const lookHover = useRef(() => {});
  lookHover.current = () => {
    hoverFrame.current = null;
    const p = hoverPoint.current;
    const pane = paneRef.current;
    const v = viewRef.current;
    if (p === null || !overview || pane === null || v === null) return;
    const over = hover.over();
    const at = over === null ? undefined : nodeIndex.get(over);
    if (at !== undefined) {
      const box = pane.getBoundingClientRect();
      const lx = (p.x - box.left - v.cam.x) / v.cam.k;
      const ly = (p.y - box.top - v.cam.y) / v.cam.k;
      if (
        lx >= layout.x[at] &&
        lx <= layout.x[at] + boxWidth[at] &&
        ly >= layout.y[at] &&
        ly <= layout.y[at] + boxHeight[at]
      )
        return;
    }
    const id = nodeAt(null, p.x, p.y);
    if (id === null) leavePointer();
    else restOn(id, p.type);
  };
  useEffect(
    () => () => {
      if (hoverFrame.current !== null) cancelAnimationFrame(hoverFrame.current);
    },
    [],
  );
  const restOn = (id: string, pointerType: string) => {
    if (!hoversWith(pointerType) || id === hover.over()) return;
    hoverBy.current = "pointer";
    hover.rest(id, pointerType);
  };
  // A pointer off every box ends only a pointer's own rest: the keys' box
  // stays until the keys move.
  const leavePointer = () => {
    if (hoverBy.current === "pointer") hover.clear();
  };

  // The key's button, the title strip and the step list take their own
  // presses and keys: a press on one never reaches the surface or a box
  // under it.
  const inKey = (target: EventTarget | null) =>
    target instanceof Node &&
    ((keyRef.current?.contains(target) ?? false) ||
      (stripRef.current?.contains(target) ?? false) ||
      (stepRef.current?.contains(target) ?? false));

  // The box that has the keys, which Enter opens and P pins: the one in
  // focus; else the one parked while the canvas shows, if it is of this
  // layout; else the selected one.
  const keyedBox = (target: EventTarget | null): string | undefined => {
    const el =
      target instanceof Element ? target.closest("[data-flow-node]") : null;
    if (el !== null)
      return nodes[Number(el.getAttribute("data-flow-node"))]?.id;
    const held = parked.current;
    const box = held !== null && held.index === index ? held.box : null;
    return (box === null ? undefined : nodes[box]?.id) ?? selected ?? undefined;
  };

  // The box that has the keys, as keyedBox finds it, by index; null with none.
  const keyedIndex = (target: EventTarget | null): number | null => {
    const el =
      target instanceof Element ? target.closest("[data-flow-node]") : null;
    if (el !== null) {
      const box = Number(el.getAttribute("data-flow-node"));
      return box < nodes.length ? box : null;
    }
    const held = parked.current;
    if (held !== null && held.index === index && held.box < nodes.length)
      return held.box;
    return selected === null ? null : (nodeIndex.get(selected) ?? null);
  };

  // A step's list while it is open: the box it opened from and the boxes it
  // offers, for the layout it was opened on only.
  const [stepState, setStepState] = useState<{
    from: number;
    /** The id of the box it opened from, to find that box in a new layout. */
    fromId: string;
    step: FlowStep;
    boxes: readonly number[];
    index: FlowIndex;
  } | null>(null);
  const stepOpen =
    stepState !== null && stepState.index === index ? stepState : null;
  // The box a step gave the keys to, until it is on the page.
  const pendingFocus = useRef<{ box: number; index: FlowIndex } | null>(null);
  // A new layout closes the list. Its keys go back to the box it opened
  // from, as goTo gives them, so the next step starts from it: on the page it
  // takes them; off the page it is drawn and then takes them; while the
  // canvas shows, the surface takes them with that box parked.
  const stepGone =
    stepState !== null && stepState.index !== index ? stepState : null;
  useLayoutEffect(() => {
    if (stepGone === null) return;
    setStepState(null);
    const host = hostRef.current;
    const active = document.activeElement;
    // Only keys the list held and lost with it come back.
    if (host === null || (active !== null && active !== document.body)) return;
    const box = nodeIndex.get(stepGone.fromId);
    const el =
      box === undefined || overview
        ? null
        : host.querySelector<HTMLElement>(`[data-flow-node="${box}"]`);
    if (el !== null) {
      el.focus({ preventScroll: true });
      return;
    }
    if (box !== undefined && overview) parked.current = { box, index };
    // The surface holds the keys until an off-page box is drawn.
    host.focus({ preventScroll: true });
    if (box === undefined || overview) return;
    pendingFocus.current = { box, index };
    setFocusedAt({ box, index });
  }, [stepGone, nodeIndex, overview, index]);

  // The list's size as drawn: its names wrap, so it is measured, not guessed.
  const [stepSize, setStepSize] = useState({ w: 0, h: 0 });
  const measureStep = useCallback(() => {
    const el = stepRef.current;
    if (el === null) return;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    setStepSize((s) => (s.w === w && s.h === h ? s : { w, h }));
  }, []);
  const stepShown = stepOpen !== null;
  useLayoutEffect(() => {
    if (!stepShown) return;
    measureStep();
    const el = stepRef.current;
    if (el === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measureStep);
    observer.observe(el);
    return () => observer.disconnect();
  }, [stepShown, measureStep]);

  useLayoutEffect(() => {
    const want = pendingFocus.current;
    if (want === null) return;
    if (want.index !== index || overview) {
      pendingFocus.current = null;
      return;
    }
    const el = hostRef.current?.querySelector<HTMLElement>(
      `[data-flow-node="${want.box}"]`,
    );
    if (el) {
      pendingFocus.current = null;
      el.focus({ preventScroll: true });
    }
  });

  // The view's size as laid out now: a room opened beside the surface in
  // this commit has not reached the observer yet.
  const sizeNow = () => {
    const pane = paneRef.current;
    const s = sizeRef.current;
    if (pane === null || pane.clientWidth === 0 || pane.clientHeight === 0)
      return s;
    const now = { w: pane.clientWidth, h: pane.clientHeight };
    if (s !== null && s.w === now.w && s.h === now.h) return s;
    sizeRef.current = now;
    setSize(now);
    return now;
  };

  // Gives a box the keys, unless told not to, and when any of it is out of
  // view centres it, or by `edge` moves it the least that shows it whole.
  const goTo = (box: number, focus = true, edge = false) => {
    const s = edge ? sizeNow() : sizeRef.current;
    const cam = camRef.current ?? viewRef.current?.cam;
    if (s !== null && cam !== undefined) {
      const x0 = layout.x[box] * cam.k + cam.x;
      const y0 = layout.y[box] * cam.k + cam.y;
      const x1 = x0 + boxWidth[box] * cam.k;
      const y1 = y0 + boxHeight[box] * cam.k;
      if (x0 < 0 || y0 < 0 || x1 > s.w || y1 > s.h) {
        // Only an axis the box leaves moves.
        const dx = x0 < 0 || x1 > s.w ? edgeShift(x0, x1, s.w, FIT_PAD) : 0;
        const dy = y0 < 0 || y1 > s.h ? edgeShift(y0, y1, s.h, FIT_PAD) : 0;
        move(
          (c) =>
            edge
              ? { ...c, x: c.x + dx, y: c.y + dy }
              : {
                  ...c,
                  x: s.w / 2 - (layout.x[box] + boxWidth[box] / 2) * c.k,
                  y: s.h / 2 - (layout.y[box] + boxHeight[box] / 2) * c.k,
                },
          true,
        );
      }
    }
    const host = hostRef.current;
    if (host === null || !focus) return;
    if (overview) {
      parked.current = { box, index };
      host.focus({ preventScroll: true });
      return;
    }
    const el = host.querySelector<HTMLElement>(`[data-flow-node="${box}"]`);
    if (el !== null) {
      el.focus({ preventScroll: true });
      return;
    }
    pendingFocus.current = { box, index };
    setFocusedAt({ box, index });
  };

  // The caller's ask to bring a box into view, once the layout has the box
  // and the camera is set: after the home a new layout opens at.
  const revealed = useRef<number | null>(null);
  // The box the last edge reveal showed, and the camera it left.
  const edgeLeft = useRef<{
    box: number;
    index: FlowIndex;
    cam: Camera | null;
  } | null>(null);
  useLayoutEffect(() => {
    if (reveal == null || revealed.current === reveal.seq) return;
    if ((camRef.current ?? viewRef.current) === null) return;
    const box = nodeIndex.get(reveal.id);
    if (box === undefined && reveal.edge !== true) return;
    revealed.current = reveal.seq;
    if (box !== undefined) goTo(box, reveal.focus, reveal.edge === true);
    edgeLeft.current =
      box !== undefined && reveal.edge === true
        ? { box, index, cam: camRef.current }
        : null;
    onRevealed?.(reveal.seq);
  });

  // The narrow band's strip comes with the selection, which may reach the
  // surface a commit after the room's edge reveal, and takes its height from
  // the view: the box that reveal showed is checked again, unless the camera
  // has moved since.
  const stripShown =
    folded &&
    titleText !== null &&
    selected != null &&
    (stripTitle !== null || stripAction !== undefined);
  // biome-ignore lint/correctness/useExhaustiveDependencies: only the strip coming in takes height from the view.
  useLayoutEffect(() => {
    const left = edgeLeft.current;
    edgeLeft.current = null;
    if (!stripShown || left === null) return;
    if (
      left.index !== index ||
      left.cam !== camRef.current ||
      nodes[left.box]?.id !== selected
    )
      return;
    goTo(left.box, false, true);
  }, [stripShown]);

  // An arrow key's step: one box reached is selected and takes the keys;
  // several open the list.
  const stepFrom = (step: FlowStep, target: EventTarget | null) => {
    const from = keyedIndex(target);
    const boxes = flowStepTargets(stepGraph, from, step);
    const [only] = boxes;
    if (only === undefined) return;
    const fromId = from === null ? undefined : nodes[from]?.id;
    if (boxes.length > 1 && from !== null && fromId !== undefined) {
      setStepState({ from, fromId, step, boxes, index });
      return;
    }
    const id = nodes[only]?.id;
    if (id === undefined) return;
    onNodeStep(id);
    goTo(only);
  };

  // The step list beside the box it opened from, on the side the step goes,
  // kept inside the view by its measured size; flow.css caps that size at
  // the view's less its margins.
  let stepPlace: CSSProperties | undefined;
  if (stepOpen !== null && view !== null && size !== null) {
    const { from, step } = stepOpen;
    const { k, x, y } = view.cam;
    const gap = KEY_INSET;
    const { w, h } = stepSize;
    const bx0 = layout.x[from] * k + x;
    const by0 = layout.y[from] * k + y;
    const bx1 = bx0 + boxWidth[from] * k;
    const by1 = by0 + boxHeight[from] * k;
    const down = step === "down";
    const right = layout.direction === "RIGHT";
    const left = right ? (down ? bx1 + gap : bx0 - gap - w) : bx0;
    const top = right ? by0 : down ? by1 + gap : by0 - gap - h;
    const clamp = (v: number, room: number) =>
      Math.max(gap, Math.min(v, room - gap));
    stepPlace = {
      left: clamp(left, size.w - w),
      top: clamp(top, size.h - h),
    };
  }

  // The hover box beside its box: after it, else before it, else below or
  // above it, on the first side where it fits whole in the view; kept inside
  // the view by its measured size, so it never covers its own box where the
  // view has room.
  const hoverAt = hoverId === null ? undefined : nodeIndex.get(hoverId);
  const hoverNode = hoverAt === undefined ? undefined : nodes[hoverAt];
  const [hoverSize, setHoverSize] = useState({ w: 0, h: 0 });
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new box or new words change its size.
  useLayoutEffect(() => {
    const el = hoverRef.current;
    if (el === null) return;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    setHoverSize((s) => (s.w === w && s.h === h ? s : { w, h }));
  }, [hoverNode]);
  let hoverPlace: CSSProperties | undefined;
  if (hoverAt !== undefined && view !== null && size !== null) {
    const { k, x, y } = view.cam;
    const left = layout.x[hoverAt] * k + x;
    const top = layout.y[hoverAt] * k + y;
    hoverPlace = hoverPlaceOf(
      {
        left,
        top,
        right: left + boxWidth[hoverAt] * k,
        bottom: top + boxHeight[hoverAt] * k,
      },
      hoverSize,
      size,
      KEY_INSET,
    );
  }

  const endPointer = (e: React.PointerEvent) => {
    pressed.current = false;
    // A release on the pressed box, or on the pressed element off any box, is
    // followed by its click, which ends the hold after it picks; any other
    // end of the press ends it now.
    const on = pressedOn.current;
    pressedOn.current = null;
    const boxOf = (t: EventTarget | null) =>
      t instanceof Element ? t.closest("[data-flow-node]") : null;
    const onBox = boxOf(on);
    const same =
      onBox !== null
        ? onBox === boxOf(e.target)
        : on instanceof Node &&
          e.target instanceof Node &&
          on.contains(e.target);
    if (e.type === "pointercancel" || drag.current?.moved === true || !same)
      releasePress();
    pointers.current.delete(e.pointerId);
    if (pointers.current.size >= 2 || pinch.current === null) return;
    pinch.current = null;
    // The finger still down pans on from where the pinch left the camera.
    const [rest] = [...pointers.current.values()];
    const cam = camRef.current ?? viewRef.current?.cam;
    drag.current =
      rest === undefined || cam === undefined
        ? null
        : { x: rest.x, y: rest.y, cam, moved: true };
  };

  const style = {
    ...theme.vars,
  } as CSSProperties;

  return (
    <section
      ref={hostRef}
      className="flow-surface"
      aria-label={label}
      aria-describedby={helpId}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: the surface takes the keys that pan and zoom it.
      tabIndex={0}
      style={style}
      onFocus={(e) => {
        const el = e.target.closest("[data-flow-node]");
        const byPress = pressed.current;
        pressed.current = false;
        const keyed =
          el === null
            ? undefined
            : nodes[Number(el.getAttribute("data-flow-node"))];
        if (keyed !== undefined && !byPress && keyFocus(el)) {
          hoverBy.current = "focus";
          hover.focus(keyed.id);
        }
        // The surface holding the keys for a box off the page keeps that box.
        if (el === null && parked.current !== null) return;
        setFocusedAt(
          el === null
            ? null
            : { box: Number(el.getAttribute("data-flow-node")), index },
        );
      }}
      onBlur={(e) => {
        if (
          hoverBy.current === "focus" &&
          e.target.closest("[data-flow-node]") !== null
        )
          hover.clear();
        const next = e.relatedTarget;
        if (next instanceof Node && e.currentTarget.contains(next)) return;
        const drop = () => {
          parked.current = null;
          setFocusedAt(null);
        };
        if (next instanceof Node) {
          drop();
          return;
        }
        // No target: the keys left the window, or their box left the page
        // and the surface takes them. Once this turn's work is done, the
        // keys still in the surface are kept.
        const host = e.currentTarget;
        queueMicrotask(() => {
          if (!host.contains(document.activeElement)) drop();
        });
      }}
      onKeyDown={(e) => {
        pressed.current = false;
        // A chord belongs to the app or the system, never to the pan.
        if (e.ctrlKey || e.altKey || e.metaKey) return;
        if (e.key !== "Escape" && inKey(e.target)) return;
        // An arrow steps between boxes; with Shift it pans.
        const stepTo = e.shiftKey
          ? undefined
          : STEP_KEYS[layout.direction][e.key];
        if (stepTo !== undefined) {
          e.preventDefault();
          stepFrom(stepTo, e.target);
          return;
        }
        const step = KEY_PAN_PX;
        const pan = (dx: number, dy: number) =>
          move((cam) => ({ ...cam, x: cam.x + dx, y: cam.y + dy }), true);
        switch (e.key) {
          case "Escape": {
            // An Esc the shown hover box took, by its window listener, does
            // nothing more.
            if (e.defaultPrevented) return;
            // Esc closes the hover box first; then it folds an open key; then
            // it unpins and keeps the selection, then clears it; with nothing
            // to clear it is the app's.
            if (hoverId !== null) {
              hover.clear();
              break;
            }
            hover.clear();
            if (keyOpen) {
              setKeyOpen(false);
              break;
            }
            if (pinned === null && selected === null) return;
            if (e.repeat) break;
            if (pinned !== null) onUnpin();
            else onClearSelection();
            break;
          }
          case "Enter": {
            // Enter opens a box, as a double click does; Space selects it.
            const id = keyedBox(e.target);
            if (id === undefined) return;
            onNodeEnter(id);
            break;
          }
          case "p":
          case "P": {
            // A held key does not pin again and again.
            if (e.repeat) return;
            const id = keyedBox(e.target);
            if (id === undefined) return;
            onNodePin(id);
            break;
          }
          case "ArrowLeft":
            pan(step, 0);
            break;
          case "ArrowRight":
            pan(-step, 0);
            break;
          case "ArrowUp":
            pan(0, step);
            break;
          case "ArrowDown":
            pan(0, -step);
            break;
          case "+":
          case "=":
            zoomBy(KEY_ZOOM, undefined, undefined, true);
            break;
          case "-":
          case "_":
            zoomBy(1 / KEY_ZOOM, undefined, undefined, true);
            break;
          case "0":
            jumpTo(true);
            break;
          case "Home":
            jumpTo(false);
            break;
          default:
            return;
        }
        e.preventDefault();
      }}
      onPointerDown={(e) => {
        releasePress();
        // A secondary button gives no box the keys, and its release may
        // never reach the surface, so it holds nothing.
        const primary = !(e.pointerType === "mouse" && e.button !== 0);
        if (primary) {
          pressHold.current = "held";
          pressedOn.current = e.target;
        }
        hover.clear();
        if (!primary) return;
        pressed.current = true;
        if (inKey(e.target)) return;
        const cam = camRef.current ?? viewRef.current?.cam;
        if (cam === undefined) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        if (pointers.current.size === 2) {
          const [a, b] = [...pointers.current.values()];
          const box = e.currentTarget.getBoundingClientRect();
          pinch.current = {
            dist: Math.hypot(a.x - b.x, a.y - b.y),
            cam,
            cx: (a.x + b.x) / 2 - box.left,
            cy: (a.y + b.y) / 2 - box.top,
          };
          if (drag.current !== null) drag.current.moved = true;
          return;
        }
        drag.current = { x: e.clientX, y: e.clientY, cam, moved: false };
      }}
      onPointerOver={(e) => {
        if (pointers.current.size > 0) return;
        const el =
          e.target instanceof Element && !inKey(e.target)
            ? e.target.closest("[data-flow-node]")
            : null;
        const id =
          el === null
            ? undefined
            : nodes[Number(el.getAttribute("data-flow-node"))]?.id;
        if (id !== undefined) restOn(id, e.pointerType);
        // The canvas's boxes are found as the pointer moves over it.
        else if (e.target !== canvasRef.current) leavePointer();
      }}
      onPointerLeave={(e) => {
        hoverPoint.current = null;
        leavePointer();
        // A mouse or a pen that leaves under the pan's slop is held by
        // nothing, so its release lands outside, unheard: its press ends
        // here. One whose button is still down may come back and pan on.
        if (
          hoversWith(e.pointerType) &&
          e.buttons === 0 &&
          e.currentTarget.hasPointerCapture?.(e.pointerId) !== true
        )
          pointers.current.delete(e.pointerId);
        if (pointers.current.size === 0) releasePress();
      }}
      onPointerMove={(e) => {
        if (
          overview &&
          pointers.current.size === 0 &&
          e.target === canvasRef.current &&
          hoversWith(e.pointerType)
        ) {
          hoverPoint.current = {
            x: e.clientX,
            y: e.clientY,
            type: e.pointerType,
          };
          if (hoverFrame.current === null)
            hoverFrame.current = requestAnimationFrame(() =>
              lookHover.current(),
            );
        }
        if (!pointers.current.has(e.pointerId)) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const pz = pinch.current;
        if (pz !== null && pointers.current.size >= 2) {
          const [a, b] = [...pointers.current.values()];
          const factor =
            Math.hypot(a.x - b.x, a.y - b.y) / Math.max(1, pz.dist);
          move(() =>
            zoomAround(pz.cam, factor, pz.cx, pz.cy, limitsRef.current),
          );
          return;
        }
        const d = drag.current;
        if (d === null) return;
        const dx = e.clientX - d.x;
        const dy = e.clientY - d.y;
        if (!d.moved) {
          if (Math.hypot(dx, dy) < DRAG_SLOP_PX) return;
          d.moved = true;
          e.currentTarget.setPointerCapture?.(e.pointerId);
        }
        move(() => ({ ...d.cam, x: d.cam.x + dx, y: d.cam.y + dy }));
      }}
      onPointerUp={endPointer}
      onPointerCancel={endPointer}
      // A context menu takes the press's click, which would end its hold.
      onContextMenu={releasePress}
      onClick={(e) => {
        // After the pick, in the same update: the chain goes from the
        // hover's to the pick's with no dark frame between.
        try {
          if (inKey(e.target)) return;
          const moved = drag.current?.moved ?? false;
          drag.current = null;
          // A click with no pointer (detail 0, Space on a box) never ends a
          // drag; the second click of a double click is the double click's.
          if (e.detail >= 2 || (moved && e.detail !== 0)) return;
          const id = nodeAt(e.target, e.clientX, e.clientY);
          if (id === null) {
            onBackgroundClick();
            return;
          }
          // A box clicked on the canvas is the one the keys act on now, not
          // the one parked before the click.
          parked.current = null;
          setFocusedAt(null);
          onNodeClick(id);
        } finally {
          releasePress();
        }
      }}
      onDoubleClick={(e) => {
        if (inKey(e.target)) return;
        const id = nodeAt(e.target, e.clientX, e.clientY);
        if (id !== null) onNodeDoubleClick(id);
      }}
    >
      <p id={helpId} className="sr-only">
        {layout.direction === "RIGHT"
          ? "Left and right arrows step to the boxes up and down the flow, and up and down arrows step within a column."
          : "Up and down arrows step to the boxes up and down the flow, and left and right arrows step within a row."}
        {
          " With no box selected, an arrow selects the first one. Where a step reaches several boxes, a list of them opens. Shift with an arrow key pans, plus and minus zoom, 0 fits the whole flow, and Home goes back to its start."
        }
        {overview ? " Zoomed far out: zoom in to reach the boxes." : ""}
        {
          " Enter opens the box that has the keys, or the selected box; P pins it. Escape unpins, then clears the selection."
        }
        {pinShowsChain
          ? " While pinned, only the pinned box's chain is shown."
          : ""}
      </p>
      <div ref={paneRef} className="flow-view">
        <div
          ref={keyRef}
          className="flow-key"
          data-corner={corner}
          data-folded={folded ? "" : undefined}
          data-empty={
            keyRows.length === 0 &&
            note === "" &&
            (folded || titleText === null)
              ? ""
              : undefined
          }
        >
          {folded && keyRows.length > 0 && (
            <button
              type="button"
              className="flow-key-toggle"
              aria-expanded={keyOpen}
              aria-controls={keyListId}
              onClick={() => setKeyOpen((open) => !open)}
            >
              Key
            </button>
          )}
          {keyRows.length > 0 && (
            <ul
              id={keyListId}
              className="flow-key-list"
              aria-label="Key"
              hidden={folded && !keyOpen}
            >
              {keyRows.map((style) => (
                <li key={style} className="flow-key-row" data-key-style={style}>
                  <svg
                    className="flow-key-sample"
                    aria-hidden="true"
                    viewBox={`0 0 ${KEY_SAMPLE + 2} 8`}
                    style={{ width: `${(KEY_SAMPLE + 2) / 16}rem` }}
                  >
                    <line
                      className={KEY_LINE_CLASS[style]}
                      strokeDasharray={
                        style === "lit" ? undefined : dashArray(style)
                      }
                      data-lit={style === "lit" ? "" : undefined}
                      x1={1}
                      y1={4}
                      x2={KEY_SAMPLE + 1}
                      y2={4}
                    />
                  </svg>
                  <span>{KEY_WORDS[style]}</span>
                </li>
              ))}
            </ul>
          )}
          {!folded && titleText !== null && (
            <p className="flow-key-title">{titleText}</p>
          )}
          <p
            className={
              folded && keyRows.length > 0 && !keyOpen
                ? "flow-note sr-only"
                : "flow-note"
            }
            role="status"
          >
            {note}
          </p>
        </div>
        {stepOpen !== null && (
          <FlowStepList
            rootRef={stepRef}
            label={`${stepOpen.boxes.length} boxes ${stepOpen.step === "up" ? "up" : "down"} the flow`}
            names={stepOpen.boxes.map((box) => nodes[box]?.title ?? "")}
            style={stepPlace}
            onPick={(place) => {
              const box = stepOpen.boxes[place];
              const id = box === undefined ? undefined : nodes[box]?.id;
              setStepState(null);
              if (box === undefined || id === undefined) return;
              onNodeStep(id);
              goTo(box);
            }}
            onClose={(back) => {
              setStepState(null);
              if (back) goTo(stepOpen.from);
            }}
          />
        )}
        {hoverNode !== undefined && hoverPlace !== undefined && (
          <HoverBox
            ref={hoverRef}
            name={hoverNode.title}
            detail={hoverNode.detail}
            style={hoverPlace}
          />
        )}
        {overview ? (
          <canvas ref={canvasRef} className="flow-overview" />
        ) : (
          view !== null && (
            <div
              className="flow-world"
              style={
                {
                  transform: `translate(${view.cam.x}px, ${view.cam.y}px) scale(${view.cam.k})`,
                  "--flow-k": view.cam.k,
                } as CSSProperties
              }
            >
              {content}
            </div>
          )
        )}
      </div>
      {stripShown && selected != null && (
        <div ref={stripRef} className="flow-strip-row">
          {stripTitle !== null && <p className="flow-strip">{stripTitle}</p>}
          {stripAction?.(selected)}
        </div>
      )}
    </section>
  );
}
