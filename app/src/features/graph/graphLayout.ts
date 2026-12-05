/**
 * How the graph lays itself out: by the size of its own container, never by
 * the window's. A pane beside other panes is as narrow as a phone's screen may
 * be, so one width rule serves the full page, a pane and the phone alike.
 *
 * Three bands, by the container's width in rem (sizes follow the reader's text
 * size and zoom):
 *
 * - wide, from {@link WIDE_FROM_REM}: one docked column at the left holds the
 *   graph's boxes, stacked; the search field sits at the top of the canvas
 *   area beside it; the info box is docked at the right edge.
 * - narrow, from {@link PHONE_BELOW_REM}: nothing floats over the canvas. Each
 *   box sits behind one button of a slim bar at the top, and the info box is
 *   a sheet over the bottom.
 * - phone, below {@link PHONE_BELOW_REM}: the narrow band's bar in two rows,
 *   the search field alone in the first.
 *
 * Every box is drawn into one host element of its own ({@link GraphHosts}),
 * and the frame moves that element into the place its band gives it, so a
 * band change never remounts a box and its state (a typed query, an open list,
 * a running ingest) stays.
 */

import * as React from "react";
import { createPortal } from "react-dom";

export type GraphBand = "wide" | "narrow" | "phone";

/** Below this container width, in rem, the graph takes the phone's layout. A
 * phone held upright is at most about 27.5rem wide; a docked pane is wider. */
export const PHONE_BELOW_REM = 30;

/** The docked left column's width in the wide band: Tailwind `w-[18rem]`. */
export const DOCK_REM = 18;

/** The info box's width at the right edge in the wide band: Tailwind `w-80`. */
export const SIDE_BOX_REM = 20;

/** The least width, in rem, of the canvas left free between the two columns
 * of the wide band: a narrower one frames a graph too small to pick from. */
export const FREE_MIN_REM = 30;

/**
 * From this container width, in rem, the graph takes the wide band: the
 * docked column, the least free canvas and the info box side by side.
 */
export const WIDE_FROM_REM = DOCK_REM + FREE_MIN_REM + SIDE_BOX_REM;

/** The least container height, in rem, for the wide band: the search row
 * (about 3rem) over a free canvas as high as the least free width less one
 * row, so a pane lower than this is narrow. */
export const WIDE_MIN_HEIGHT_REM = 32;

/** The pixels one rem is when the page gives none. */
const DEFAULT_REM_PX = 16;

/** The pixels one rem is now: the root's text size, which follows the
 * reader's settings and zoom. */
export function rootRemPx(): number {
  const px = Number.parseFloat(
    window.getComputedStyle(document.documentElement).fontSize,
  );
  return px > 0 ? px : DEFAULT_REM_PX;
}

export interface GraphLayout {
  readonly band: GraphBand;
  /** The info box is a sheet over the bottom of the graph, not a box at its
   * right edge. */
  readonly sheet: boolean;
  /** The graph's own boxes sit behind the buttons of a bar at the top. */
  readonly bar: boolean;
  /** The bar's rows: two on the phone (the search field alone in the
   * first), one in the narrow band, none in the wide band. */
  readonly barRows: 0 | 1 | 2;
  /** The pixels the info box covers at the right edge in the wide band. */
  readonly sideBoxPx: number;
}

/**
 * The layout for a container `width` by `height` CSS pixels, with one rem
 * `remPx` pixels.
 */
export function graphLayoutFor(
  width: number,
  height: number,
  remPx: number = DEFAULT_REM_PX,
): GraphLayout {
  const rem = remPx > 0 ? remPx : DEFAULT_REM_PX;
  const w = width / rem;
  const h = height / rem;
  const band: GraphBand =
    w < PHONE_BELOW_REM
      ? "phone"
      : w >= WIDE_FROM_REM && h >= WIDE_MIN_HEIGHT_REM
        ? "wide"
        : "narrow";
  return {
    band,
    sheet: band !== "wide",
    bar: band !== "wide",
    barRows: band === "wide" ? 0 : band === "phone" ? 2 : 1,
    sideBoxPx: SIDE_BOX_REM * rem,
  };
}

/** The layout a graph part takes with no measured container: the page as
 * designed. */
export const WIDE_LAYOUT: GraphLayout = graphLayoutFor(
  WIDE_FROM_REM * DEFAULT_REM_PX,
  WIDE_MIN_HEIGHT_REM * DEFAULT_REM_PX,
);

const GraphLayoutContext = React.createContext<GraphLayout>(WIDE_LAYOUT);

export const GraphLayoutProvider = GraphLayoutContext.Provider;

/** The layout of the graph this part is in. */
export function useGraphLayout(): GraphLayout {
  return React.useContext(GraphLayoutContext);
}

function sameLayout(a: GraphLayout, b: GraphLayout): boolean {
  return a.band === b.band && a.sideBoxPx === b.sideBoxPx;
}

/**
 * The layout for the element `ref` holds, read before the first paint and
 * again whenever it changes size or the root's text size changes (the text
 * size setting writes the root's own style, which moves no container's size).
 * A container with no width (behind a tab, or not laid out) keeps the layout
 * it had.
 */
export function useContainerLayout(
  ref: React.RefObject<HTMLElement | null>,
): GraphLayout {
  const [layout, setLayout] = React.useState<GraphLayout>(WIDE_LAYOUT);
  React.useLayoutEffect(() => {
    const element = ref.current;
    if (element === null) return;
    const read = (): void => {
      const rect = element.getBoundingClientRect();
      if (!(rect.width > 0)) return;
      const next = graphLayoutFor(rect.width, rect.height, rootRemPx());
      setLayout((prev) => (sameLayout(prev, next) ? prev : next));
    };
    read();
    const resize =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(read);
    resize?.observe(element);
    const textSize =
      typeof MutationObserver === "undefined"
        ? null
        : new MutationObserver(read);
    textSize?.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["style"],
    });
    return () => {
      resize?.disconnect();
      textSize?.disconnect();
    };
  }, [ref]);
  return layout;
}

/** A box of the bar, or of the wide band's docked column. */
export type BarBox = "artifacts" | "concepts" | "status" | "legend" | "ingest";

/** The boxes in the order the bar and the docked column show them. */
export const BAR_BOXES: readonly BarBox[] = [
  "artifacts",
  "concepts",
  "status",
  "legend",
  "ingest",
];

/** The element id of a bar box, which its button's `aria-controls` names. */
export function barBoxId(box: BarBox): string {
  return box === "artifacts" ? "artifact-pane" : `graph-box-${box}`;
}

/** The look of a box opened from the bar: the app's popover look, under the
 * bar, at the right, never taller than the graph. */
export const BAR_BOX_CLASS =
  "absolute top-2 right-2 left-2 z-40 ml-auto flex max-h-[calc(100%-1rem)] max-w-md flex-col gap-2 overflow-y-auto rounded-3xl bg-popover p-4 text-body text-popover-foreground shadow-lg ring-1 ring-foreground/5 dark:ring-foreground/10";

/** The look of a box in the wide band's docked column: a card in a stack. */
export const DOCK_BOX_CLASS =
  "flex shrink-0 flex-col gap-2 rounded-md border bg-card p-3 text-body text-card-foreground";

/**
 * What a box has to show:
 *
 * - absent: no graph at all (empty, failed, or none drawn yet), or the Flow
 *   layout is shown, which mounts no canvas; so a box the graph fills has
 *   nothing; its button is muted and says why.
 * - rebuilding: a graph is there, but the canvas that fills the box is being
 *   built again from a newer view; the box opens and says "Updating…".
 * - filled: the box shows its content. The picker and the ingest form are
 *   always filled.
 */
export type BoxState = "absent" | "rebuilding" | "filled";

export interface GraphBarState {
  /** The one box open from the bar, or null. */
  readonly open: BarBox | null;
  readonly setOpen: (box: BarBox | null) => void;
  /** Closes the open box and gives focus back to its button. */
  readonly closeBox: () => void;
  /** An ingest runs. Steady for the whole run, so the frame and the Ingest
   * button's name keep still while the ingest box counts the time. */
  readonly ingestRun: boolean;
  readonly setIngestRun: (running: boolean) => void;
  /** What the graph gives the boxes it fills ({@link boxState}). */
  readonly graph: BoxState;
  /** The canvas is mounted in the frame (true), or taken out (false). */
  readonly setCanvasIn: (canvasIn: boolean) => void;
  /** There is no graph at all: empty, failed, or no view yet. */
  readonly setGraphGone: () => void;
  /** Notes the focus inside a box the graph fills, before the canvas that
   * fills it is taken out to be rebuilt, so it can come back once the box is
   * filled again. */
  readonly holdBoxFocus: () => void;
  /** The slug of the concept group open in the concept box, or null. Held
   * by the frame, so a rebuild that remounts the box keeps it open. */
  readonly openConcept: string | null;
  readonly setOpenConcept: (slug: string | null) => void;
  /** Whether a key event belongs to the graph ({@link keyFromFrame}): the
   * graph's keys leave every other key alone, untouched. */
  readonly keyFromFrame: (event: Event) => boolean;
}

const NO_BAR: GraphBarState = {
  open: null,
  setOpen: () => {},
  closeBox: () => {},
  ingestRun: false,
  setIngestRun: () => {},
  graph: "absent",
  setCanvasIn: () => {},
  setGraphGone: () => {},
  holdBoxFocus: () => {},
  openConcept: null,
  setOpenConcept: () => {},
  // With no frame around it (a canvas shown alone) every key is the graph's.
  keyFromFrame: () => true,
};

/**
 * Whether the graph's frame `frame` is in sight: in the page, and under
 * nothing hidden. A frame kept mounted behind another tab is hidden.
 */
export function frameInSight(frame: Element): boolean {
  if (!frame.isConnected) return false;
  if (frame.closest('[aria-hidden="true"], [hidden], [inert]') !== null)
    return false;
  const style = getComputedStyle(frame);
  return style.visibility !== "hidden" && style.display !== "none";
}

/**
 * Whether a key pressed on `target` belongs to the graph whose frame is
 * `frame`: the frame is in sight and the key comes from inside it (the
 * canvas, the bar, an open box, the info box). A key with no element of its
 * own (on the window, or with focus on the page's body) comes from where focus
 * is, and from the body only when `lastInFrame`: the last press or focus in
 * the page was inside the frame, even if what it reached has gone since (a
 * rebuild takes the focused control out). The view's own surface around the
 * frame counts as inside it ({@link inFrameView}). Any other key is left to
 * the rest of the page.
 */
export function keyFromFrame(
  target: EventTarget | null,
  frame: Element | null,
  lastInFrame: boolean,
): boolean {
  if (frame === null || !frameInSight(frame)) return false;
  const from = target instanceof Element ? target : document.activeElement;
  if (
    from === null ||
    from === document.body ||
    from === document.documentElement
  )
    return lastInFrame;
  return inFrameView(from, frame);
}

/**
 * Whether `node` is inside the graph's frame `frame`, or is the view's own
 * surface around it: the section FeatureSurface draws for the graph and
 * focuses when the graph is opened. That surface holds the graph's page
 * alone, so focus on it is the graph's. Other elements around the frame are
 * shared with the rest of the page and are not.
 */
export function inFrameView(node: Node, frame: Element): boolean {
  if (frame.contains(node)) return true;
  const surface = frame.parentElement?.closest("[data-feature-surface]");
  return surface != null && surface === node;
}

/** The boxes the canvas fills: empty while it is out of the page. */
const GRAPH_FILLED: ReadonlySet<BarBox> = new Set<BarBox>([
  "concepts",
  "status",
  "legend",
]);

/** Whether the canvas fills `box`, so a rebuild empties it. */
export function graphFills(box: BarBox): boolean {
  return GRAPH_FILLED.has(box);
}

/** What `box` has to show while the graph is `graph`: a box the canvas
 * fills follows the graph; the others are always filled. */
export function boxState(box: BarBox, graph: BoxState): BoxState {
  return graphFills(box) ? graph : "filled";
}

/** The graph's state from whether there is one, whether its canvas is
 * mounted, and whether the Flow layout is shown: Flow mounts no canvas, so
 * nothing fills the boxes the graph fills there. */
export function graphState(
  present: boolean,
  canvasIn: boolean,
  flow = false,
): BoxState {
  if (!present || flow) return "absent";
  return canvasIn ? "filled" : "rebuilding";
}

const GraphBarContext = React.createContext<GraphBarState>(NO_BAR);

export const GraphBarProvider = GraphBarContext.Provider;

/** The bar's state: which box is open, and a running ingest. */
export function useGraphBar(): GraphBarState {
  return React.useContext(GraphBarContext);
}

/**
 * Tells the frame the calling canvas is mounted in it (`framed`): there is a
 * graph, and the boxes it fills are filled. A canvas taken out to be rebuilt
 * from a newer view leaves those boxes rebuilding, so a box open from the bar
 * stays open and says so; it notes the focus inside the box first.
 * {@link useGraphPresent} makes them absent when there is no graph at all.
 */
export function useGraphDrawn(framed: boolean): void {
  const { setCanvasIn, holdBoxFocus } = useGraphBar();
  React.useLayoutEffect(() => {
    if (!framed) return;
    setCanvasIn(true);
    return () => {
      holdBoxFocus();
      setCanvasIn(false);
    };
  }, [framed, setCanvasIn, holdBoxFocus]);
}

/** Makes the boxes the graph fills absent while `present` is false: the
 * graph is empty, failed, or has no view yet. */
export function useGraphPresent(present: boolean): void {
  const { setGraphGone } = useGraphBar();
  React.useLayoutEffect(() => {
    if (!present) setGraphGone();
  }, [present, setGraphGone]);
}

/**
 * The classes of a box the bar opens: its popover look, shown only while it
 * is the open one.
 */
export function barBoxClass(box: BarBox, open: BarBox | null): string {
  return open === box ? BAR_BOX_CLASS : `${BAR_BOX_CLASS} hidden`;
}

/** The classes of a box in the docked column: a card, left out while it has
 * nothing to show. */
export function dockBoxClass(state: BoxState): string {
  return state === "absent" ? `${DOCK_BOX_CLASS} hidden` : DOCK_BOX_CLASS;
}

/** A part of the graph the frame places by band: a box, the search field,
 * or the kind filter, which the phone's bar puts in its second row. */
export type GraphPart = BarBox | "search" | "kind";

/** One host element per part, made once per frame. */
export type GraphHosts = Readonly<Record<GraphPart, HTMLElement>>;

/** The hosts of a new frame. A host draws no box of its own (`contents`):
 * the place it is moved into gives the look. */
export function createGraphHosts(): GraphHosts {
  const host = (part: GraphPart): HTMLElement => {
    const element = document.createElement("div");
    element.className = "contents";
    element.dataset.graphHost = part;
    return element;
  };
  return {
    artifacts: host("artifacts"),
    concepts: host("concepts"),
    status: host("status"),
    legend: host("legend"),
    ingest: host("ingest"),
    search: host("search"),
    kind: host("kind"),
  };
}

const GraphHostsContext = React.createContext<GraphHosts | null>(null);

export const GraphHostsProvider = GraphHostsContext.Provider;

/** The frame's hosts, or null where a graph part is drawn with no frame (a
 * preview, a test of one part): it then draws in place. */
export function useGraphHosts(): GraphHosts | null {
  return React.useContext(GraphHostsContext);
}

/** Draws `children` into the frame's host for `part`, or in place with no
 * frame. The host never changes for a frame, so neither does the tree. */
export function InHost({
  part,
  children,
}: {
  part: GraphPart;
  children: React.ReactNode;
}): React.ReactNode {
  const hosts = useGraphHosts();
  return hosts === null ? children : createPortal(children, hosts[part]);
}

/** The box whose host holds the focus now, or null. */
export function boxWithFocus(hosts: GraphHosts): BarBox | null {
  const active = document.activeElement;
  if (active === null || active === document.body) return null;
  return BAR_BOXES.find((box) => hosts[box].contains(active)) ?? null;
}

/** What had focus inside a host, with a text field's caret. */
export interface HeldFocus {
  readonly element: HTMLElement;
  readonly start: number | null;
  readonly end: number | null;
  readonly direction: "forward" | "backward" | "none" | null;
}

/** The element with focus inside `host`, and its caret, or null. */
export function focusIn(host: HTMLElement): HeldFocus | null {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement) || !host.contains(active)) return null;
  const field =
    active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement
      ? active
      : null;
  // A field type with no caret (a checkbox, a number) reads null here.
  return {
    element: active,
    start: field?.selectionStart ?? null,
    end: field?.selectionEnd ?? null,
    direction: field?.selectionDirection ?? null,
  };
}

/**
 * Gives focus back to `held` after its host moved: only when the move took it
 * (focus fell to the page's body) and the element is still in the page, so a
 * focus the person moved elsewhere stays where they put it.
 */
export function giveFocusBack(held: HeldFocus): void {
  const active = document.activeElement;
  if (active !== null && active !== document.body && active !== held.element)
    return;
  if (!held.element.isConnected) return;
  if (active !== held.element) held.element.focus({ preventScroll: true });
  const field = held.element;
  if (
    held.start !== null &&
    held.end !== null &&
    (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement)
  )
    field.setSelectionRange(held.start, held.end, held.direction ?? undefined);
}

/** Focus a host held when its place was taken away, until its next place
 * takes it in. */
const heldFocus = new WeakMap<HTMLElement, HeldFocus>();

/**
 * A place in the frame for one part: it takes the part's host in. Only the
 * frame's own elements change by band; the host, and the part drawn into it,
 * move along unchanged. Moving an element out of the page takes its focus, so
 * focus inside the host, and a field's caret, are noted before the old place
 * goes and given back once the new place holds the host: typing goes on
 * across a band change.
 */
export function HostSlot({
  part,
  className,
  ...rest
}: { part: GraphPart; className?: string } & Omit<
  React.HTMLAttributes<HTMLDivElement>,
  "children"
>): React.ReactElement {
  const hosts = useGraphHosts();
  const host = hosts?.[part] ?? null;
  const adopt = React.useCallback(
    (element: HTMLDivElement | null) => {
      if (element === null || host === null) return;
      if (host.parentElement !== element) {
        const held = heldFocus.get(host) ?? focusIn(host);
        heldFocus.delete(host);
        element.appendChild(host);
        if (held !== null) giveFocusBack(held);
      } else {
        // The same place taken again (a ref run twice) moved nothing, so
        // the focus noted when it was let go is no longer owed.
        heldFocus.delete(host);
      }
      // React lets go of this place before it takes it out of the page, so
      // the focus inside the host is still there to note.
      return () => {
        const held = focusIn(host);
        if (held !== null) heldFocus.set(host, held);
      };
    },
    [host],
  );
  return React.createElement("div", { ref: adopt, className, ...rest });
}
