/**
 * The flow surface's camera and its zoom bands, as plain numbers. A point at
 * layout (lx, ly) sits on screen at (x + lx * k, y + ly * k).
 */

export interface Camera {
  readonly x: number;
  readonly y: number;
  readonly k: number;
}

/** A rectangle in layout units. */
export interface Rect {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

/** A box title's size in layout px, as drawn at zoom 1. */
export const TITLE_PX = 14;
/** The smallest a title is drawn on screen. */
export const BAND_FLOOR_PX = 12;
/** A title's line height, as a share of its size. */
const TITLE_LINE = 1.25;
/** Room above and below a title inside its box, in screen px. */
const TITLE_ROOM_PX = 6;

/**
 * What a box shows at zoom k. "full": every line, while the title still reads
 * at its own size of at least 12 px on screen. "title": the title alone,
 * drawn at 12 px on screen, while the box is tall enough on screen to hold
 * it. "mark": no text, a mark only.
 */
export type ZoomBand = "full" | "title" | "mark";

export function zoomBand(k: number, boxHeight: number): ZoomBand {
  if (TITLE_PX * k >= BAND_FLOOR_PX) return "full";
  if (boxHeight * k >= BAND_FLOOR_PX * TITLE_LINE + TITLE_ROOM_PX) {
    return "title";
  }
  return "mark";
}

/**
 * How many lines a title takes in the title band: two while the box is tall
 * enough on screen to hold two lines of the floor size, else one.
 */
export function titleLines(k: number, boxHeight: number): 1 | 2 {
  return boxHeight * k >= 2 * BAND_FLOOR_PX * TITLE_LINE + TITLE_ROOM_PX
    ? 2
    : 1;
}

/**
 * A block header label's largest size, in rem, when the surface's own page
 * role (--fs-page, which its css caps it at) cannot be read. A guess, not a
 * bound: a label the estimate falls short of is cut, never crossed.
 */
const HEADER_FALLBACK_REM = 1.3125;
/** The room before and after a header label, in rem: its css padding. */
const HEADER_PAD_REM = 0.25;
/**
 * A character's width at most, on average, as a share of the text size: a
 * semibold sans letter is about 0.6 of it, so a label rarely runs past this.
 */
const CHAR_EM = 0.65;
/** The most a header label may reach, in layout units; the view cuts it there. */
export const MAX_BLOCK_LABEL = 480;

/**
 * The page role's size in rem, from its computed value on the surface: px
 * over the root's px, or rem as it is. Nothing when it is not set or is no
 * plain px or rem length.
 */
export function pageRem(value: string, remPx: number): number | undefined {
  const m = /^(\d+(?:\.\d+)?|\.\d+)(px|rem)$/.exec(value.trim());
  if (m === null || !(remPx > 0)) return undefined;
  const size = Number(m[1]);
  if (!(size > 0)) return undefined;
  return m[2] === "rem" ? size : size / remPx;
}

/**
 * How far the widest header label reaches from its header's start, in layout
 * units, at the largest size the view draws it (headerRem, the surface's page
 * role, else HEADER_FALLBACK_REM): its characters at CHAR_EM of that size,
 * plus its padding, at most MAX_BLOCK_LABEL. The layout keeps wait edges off
 * this reach, and the view cuts each label at it, so a label the estimate
 * falls short of is cut, never crossed.
 */
export function blockLabelFor(
  labels: readonly string[],
  remPx: number,
  headerRem: number = HEADER_FALLBACK_REM,
): number {
  let longest = 0;
  for (const label of labels) {
    longest = Math.max(longest, Array.from(label).length);
  }
  const text = longest * CHAR_EM * headerRem * remPx;
  return Math.min(
    MAX_BLOCK_LABEL,
    Math.ceil(text + 2 * HEADER_PAD_REM * remPx),
  );
}

/** The least zoom a flow opens at: there a title still reads, on two lines. */
export const HOME_MIN_K = 0.75;

/**
 * The camera a flow opens at. The whole drawing, fitted, while its boxes
 * still read at that zoom; else HOME_MIN_K at the start of the flow: level 0
 * at the near edge (the left for RIGHT, the top for DOWN), and across the
 * flow on the first level's boxes, from start to end in layout units
 * (the whole drawing when left out): centred when they fit, else from their
 * start.
 */
export function homeCamera(
  width: number,
  height: number,
  viewWidth: number,
  viewHeight: number,
  pad: number,
  direction: "RIGHT" | "DOWN",
  first?: { readonly start: number; readonly end: number },
): Camera {
  const fit = fitCamera(width, height, viewWidth, viewHeight, pad);
  if (fit.k >= HOME_MIN_K) return fit;
  const k = HOME_MIN_K;
  const right = direction === "RIGHT";
  const view = right ? viewHeight : viewWidth;
  const start = first?.start ?? 0;
  const size = (first?.end ?? (right ? height : width)) - start;
  const across =
    size * k > view - 2 * pad
      ? pad - start * k
      : (view - size * k) / 2 - start * k;
  return right ? { k, x: pad, y: across } : { k, x: across, y: pad };
}

/** A corner of the view the key sits in. */
export type KeyCorner =
  | "bottom-left"
  | "bottom-right"
  | "top-right"
  | "top-left";

const KEY_CORNERS: readonly KeyCorner[] = [
  "bottom-left",
  "bottom-right",
  "top-right",
  "top-left",
];

/**
 * The corner of a view of viewWidth by viewHeight where a key of keyWidth by
 * keyHeight, inset px from the edges, covers no box at camera cam; else the
 * one that covers the fewest. Corners are tried bottom left first, then round
 * the view clockwise from the bottom right. boxesIn counts the boxes that
 * meet a rectangle in layout units.
 */
export function keyCorner(
  boxesIn: (rect: Rect) => number,
  cam: Camera,
  viewWidth: number,
  viewHeight: number,
  keyWidth: number,
  keyHeight: number,
  inset: number,
): KeyCorner {
  let best: KeyCorner = KEY_CORNERS[0];
  let fewest = Number.POSITIVE_INFINITY;
  for (const corner of KEY_CORNERS) {
    const left = corner.endsWith("left");
    const top = corner.startsWith("top");
    const sx = left ? inset : viewWidth - inset - keyWidth;
    const sy = top ? inset : viewHeight - inset - keyHeight;
    const count = boxesIn({
      x0: (sx - cam.x) / cam.k,
      y0: (sy - cam.y) / cam.k,
      x1: (sx + keyWidth - cam.x) / cam.k,
      y1: (sy + keyHeight - cam.y) / cam.k,
    });
    if (count === 0) return corner;
    if (count < fewest) {
      fewest = count;
      best = corner;
    }
  }
  return best;
}

interface ZoomLimits {
  readonly min: number;
  readonly max: number;
}

/** The most a person can zoom in. */
const MAX_ZOOM = 4;

/**
 * The zoom range for a drawing whose whole fits at fitK: out to half of that
 * (or a quarter, whichever is less), so the whole always fits with room, and
 * in to MAX_ZOOM.
 */
export function zoomLimits(fitK: number): ZoomLimits {
  return { min: Math.min(0.25, fitK / 2), max: MAX_ZOOM };
}

/**
 * The camera that shows a drawing of width by height whole in a view of
 * viewWidth by viewHeight, with pad px at each side, centred. It never zooms
 * past 1: a small drawing is shown at its own size.
 */
export function fitCamera(
  width: number,
  height: number,
  viewWidth: number,
  viewHeight: number,
  pad: number,
): Camera {
  const roomW = Math.max(1, viewWidth - 2 * pad);
  const roomH = Math.max(1, viewHeight - 2 * pad);
  const k = Math.min(
    1,
    roomW / Math.max(1, width),
    roomH / Math.max(1, height),
  );
  return {
    k,
    x: (viewWidth - width * k) / 2,
    y: (viewHeight - height * k) / 2,
  };
}

/** The camera zoomed by factor about the screen point (sx, sy), clamped. */
export function zoomAround(
  cam: Camera,
  factor: number,
  sx: number,
  sy: number,
  limits: ZoomLimits,
): Camera {
  const k = Math.min(limits.max, Math.max(limits.min, cam.k * factor));
  return {
    k,
    x: sx - ((sx - cam.x) * k) / cam.k,
    y: sy - ((sy - cam.y) * k) / cam.k,
  };
}

/**
 * The part of the layout a view of width by height shows, grown by margin
 * (a share of the view's size) at each side.
 */
export function visibleRect(
  cam: Camera,
  width: number,
  height: number,
  margin: number,
): Rect {
  const w = width / cam.k;
  const h = height / cam.k;
  const x0 = -cam.x / cam.k;
  const y0 = -cam.y / cam.k;
  return {
    x0: x0 - w * margin,
    y0: y0 - h * margin,
    x1: x0 + w * (1 + margin),
    y1: y0 + h * (1 + margin),
  };
}

/** True when inner lies wholly inside outer. */
export function contains(outer: Rect, inner: Rect): boolean {
  return (
    inner.x0 >= outer.x0 &&
    inner.y0 >= outer.y0 &&
    inner.x1 <= outer.x1 &&
    inner.y1 <= outer.y1
  );
}
