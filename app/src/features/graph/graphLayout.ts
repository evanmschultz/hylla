/**
 * How the graph lays itself out: by the size of its own container, never by
 * the window's. A pane beside other panes is as narrow as a phone's screen may
 * be, so one width rule serves the full page, a pane and the phone alike.
 *
 * Three bands, by the container's width in rem (sizes follow the reader's text
 * size and zoom):
 *
 * - wide, from {@link WIDE_FROM_REM}: the page as designed. The artifact
 *   picker, the status and legend column and the concepts box float at the
 *   left, the search box in the middle, the info box at the right edge.
 * - narrow, from {@link PHONE_BELOW_REM}: nothing floats over the canvas. Each
 *   box sits behind one button of a slim bar at the top, and the info box is
 *   a sheet over the bottom.
 * - phone, below {@link PHONE_BELOW_REM}: the phone's layout, with the info
 *   box as a sheet over the bottom.
 */

import * as React from "react";

export type GraphBand = "wide" | "narrow" | "phone";

/** Below this container width, in rem, the graph takes the phone's layout. A
 * phone held upright is at most about 27.5rem wide; a docked pane is wider. */
export const PHONE_BELOW_REM = 30;

/**
 * From this container width, in rem, the boxes float beside the canvas. It is
 * the narrowest width at which none of them covers another: the artifact
 * picker takes 17rem at the left, the info box 20rem at the right, and the
 * search box, 28rem wide in the middle, then ends 3rem short of the picker
 * and 0 short of the info box. The left column then takes a quarter of the
 * width; anything narrower puts a box over another box's controls.
 */
export const WIDE_FROM_REM = 68;

/** The least container height, in rem, for the wide band: the artifact picker
 * at the top and the status and legend column at the bottom of the left
 * column meet above it. */
export const WIDE_MIN_HEIGHT_REM = 32;

/** The info box's width at the right edge in the wide band: Tailwind `w-80`. */
export const SIDE_BOX_REM = 20;

/** The pixels one rem is when the page gives none. */
const DEFAULT_REM_PX = 16;

export interface GraphLayout {
  readonly band: GraphBand;
  /** The info box is a sheet over the bottom of the graph, not a box at its
   * right edge. */
  readonly sheet: boolean;
  /** The graph's own boxes sit behind the buttons of one bar at the top. */
  readonly bar: boolean;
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
    bar: band === "narrow",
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
 * again whenever it changes size. A container with no width (behind a tab,
 * or not laid out) keeps the layout it had.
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
      const remPx = Number.parseFloat(
        window.getComputedStyle(document.documentElement).fontSize,
      );
      const next = graphLayoutFor(rect.width, rect.height, remPx);
      setLayout((prev) => (sameLayout(prev, next) ? prev : next));
    };
    read();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(read);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return layout;
}

/** A box of the narrow band's bar. */
export type BarBox = "artifacts" | "concepts" | "status" | "legend" | "ingest";

/** The element id of a bar box, which its button's `aria-controls` names. */
export function barBoxId(box: BarBox): string {
  return box === "artifacts" ? "artifact-pane" : `graph-box-${box}`;
}

/** The look of a box opened from the bar: the app's popover look, under the
 * bar, at the right, never taller than the graph. */
export const BAR_BOX_CLASS =
  "absolute top-2 right-2 left-2 z-40 ml-auto flex max-h-[calc(100%-1rem)] max-w-md flex-col gap-2 overflow-y-auto rounded-3xl bg-popover p-4 text-body text-popover-foreground shadow-lg ring-1 ring-foreground/5 dark:ring-foreground/10";

export interface GraphBarState {
  /** The one box open from the bar, or null. */
  readonly open: BarBox | null;
  readonly setOpen: (box: BarBox | null) => void;
  /** Where the search box goes in the bar, once the bar is mounted. */
  readonly searchSlot: HTMLElement | null;
}

const NO_BAR: GraphBarState = {
  open: null,
  setOpen: () => {},
  searchSlot: null,
};

const GraphBarContext = React.createContext<GraphBarState>(NO_BAR);

export const GraphBarProvider = GraphBarContext.Provider;

/** The bar's state: which box is open, and where the search box goes. */
export function useGraphBar(): GraphBarState {
  return React.useContext(GraphBarContext);
}

/**
 * The classes of a box the narrow band opens from the bar: its popover look,
 * shown only while it is the open one.
 */
export function barBoxClass(box: BarBox, open: BarBox | null): string {
  return open === box ? BAR_BOX_CLASS : `${BAR_BOX_CLASS} hidden`;
}
