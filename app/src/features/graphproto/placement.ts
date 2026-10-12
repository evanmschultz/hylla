/**
 * Where text goes over the board graph: which names are written so none sits
 * on another, and where the hover card goes so it hides no part of the lit
 * chain. Everything here is in screen pixels.
 */

export interface Rect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export function overlaps(a: Rect, b: Rect): boolean {
  return (
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
  );
}

/** A square around a circle. */
export function circleRect(x: number, y: number, r: number): Rect {
  return { left: x - r, top: y - r, right: x + r, bottom: y + r };
}

/** A circle as drawn: its centre and outer radius, border included. */
export interface Circle {
  x: number;
  y: number;
  r: number;
}

/**
 * Whether a box covers any of a circle. A name tucked into the empty corner of
 * a circle's square covers nothing, so the square would rule out sides that
 * are clear.
 */
export function coversCircle(c: Circle, b: Rect): boolean {
  const dx = c.x - Math.min(Math.max(c.x, b.left), b.right);
  const dy = c.y - Math.min(Math.max(c.y, b.top), b.bottom);
  return dx * dx + dy * dy < c.r * c.r;
}

/** The type a name under a circle is set in, in rem: `.gp-under` in graphproto.css must say the same. */
const NAME_FONT_REM = 0.8125;
const NAME_LINE = 1.25;
const NAME_MAX_REM = 10;
/** Space between a circle's outer edge and its name, in px: `.gp-under`'s offsets add the circle's border to it. */
const NAME_GAP_PX = 4;
/** Advance of one character, as a share of the font size. Generous, so an estimate never undersells a name. */
const CHAR_EM = 0.56;

/**
 * A name is as wide as its text up to the column, wrapping to at most two
 * lines. `width` is the text measured on one line in the font it is drawn in;
 * without it, a generous estimate, which wraps names that would fit on one line
 * and so rules out sides that are clear.
 */
function nameSize(
  text: string,
  remPx: number,
  width?: number,
): { w: number; h: number } {
  const font = NAME_FONT_REM * remPx;
  const max = NAME_MAX_REM * remPx;
  const natural = width ?? text.length * CHAR_EM * font;
  const lines = natural > max ? 2 : 1;
  return { w: Math.min(natural, max), h: lines * NAME_LINE * font };
}

/** Which side of its circle a name is written on: `.gp-under[data-side]` in graphproto.css draws each. */
export type Side = "below" | "above" | "right" | "left";

/** The sides a name may take, in the order they are tried. */
export const SIDES: readonly Side[] = ["below", "above", "right", "left"];

/**
 * How far a name moves out at each step, in px, when no side next to its
 * circle is clear. It keeps stepping out until a side is clear or every side
 * is given up (see `pickNames`). `.gp-circle[data-out]` in graphproto.css draws the
 * leader line that joins it back.
 */
export const LEADER_STEP_PX = 8;

/**
 * The box a name takes on one side of a circle of radius `r` at (x, y), `out`
 * px further away than the usual gap.
 */
export function nameRectAt(
  text: string,
  x: number,
  y: number,
  r: number,
  remPx: number,
  side: Side,
  width?: number,
  out = 0,
): Rect {
  return nameBox(nameSize(text, remPx, width), { x, y, r }, side, out);
}

/** The box a name of this size takes on one side of a circle, `out` px further than the usual gap. */
function nameBox(
  { w, h }: { w: number; h: number },
  { x, y, r }: Circle,
  side: Side,
  out: number,
): Rect {
  const gap = r + NAME_GAP_PX + out;
  switch (side) {
    case "below":
      return {
        left: x - w / 2,
        top: y + gap,
        right: x + w / 2,
        bottom: y + gap + h,
      };
    case "above":
      return {
        left: x - w / 2,
        top: y - gap - h,
        right: x + w / 2,
        bottom: y - gap,
      };
    case "right":
      return {
        left: x + gap,
        top: y - h / 2,
        right: x + gap + w,
        bottom: y + h / 2,
      };
    case "left":
      return {
        left: x - gap - w,
        top: y - h / 2,
        right: x - gap,
        bottom: y + h / 2,
      };
  }
}

/** Every side's box for one name, in `SIDES` order, at the usual gap. */
export function nameRects(
  text: string,
  x: number,
  y: number,
  r: number,
  remPx: number,
  width?: number,
): Record<Side, Rect> {
  return {
    below: nameRectAt(text, x, y, r, remPx, "below", width),
    above: nameRectAt(text, x, y, r, remPx, "above", width),
    right: nameRectAt(text, x, y, r, remPx, "right", width),
    left: nameRectAt(text, x, y, r, remPx, "left", width),
  };
}

/**
 * The leader line joining a name moved `out` px further away back to its
 * circle: a hairline box from just past the circle's edge to the name. Its
 * first pixel is left off so it never counts as touching its own circle.
 */
export function leaderRect({ x, y, r }: Circle, side: Side, out: number): Rect {
  const from = r + 1;
  const to = r + NAME_GAP_PX + out;
  switch (side) {
    case "below":
      return { left: x - 0.5, top: y + from, right: x + 0.5, bottom: y + to };
    case "above":
      return { left: x - 0.5, top: y - to, right: x + 0.5, bottom: y - from };
    case "right":
      return { left: x + from, top: y - 0.5, right: x + to, bottom: y + 0.5 };
    case "left":
      return { left: x - to, top: y - 0.5, right: x - from, bottom: y + 0.5 };
  }
}

export interface NameSite {
  index: number;
  /** The text, and its width on one line where it was measured. */
  text: string;
  width?: number;
  /** Its circle: a name not asked for only ever goes below it. */
  circle: Circle;
  /** The reader asked for this one (focus, cursor, pin): always written, on the clearest side. */
  must: boolean;
  /** Higher is written first among the rest. */
  rank: number;
}

/** Where a written name sits: a side of its circle, and how far past the usual gap. */
export interface NameSpot {
  side: Side;
  /** Px further out than the usual gap; above zero, a leader line joins it to its circle. */
  out: number;
}

export interface NamePick {
  /** The names written, each with where it is written. */
  spots: Map<number, NameSpot>;
  /**
   * Names the reader asked for that cover a lit circle or another name
   * wherever they go, so were written where they cover least. Zero is the
   * goal; a check reads it.
   */
  covering: number;
}

/**
 * The names to write, inside `view` (the canvas). Each `must` takes the first
 * side (below, above, right, left) whose name covers no circle in `avoid` and
 * no name or leader line already written. With none, it moves out
 * `LEADER_STEP_PX` at a time, as far as it needs, and takes the first side
 * clear there whose leader line also crosses nothing. A side is given up the
 * first time its leader line crosses something, since the line only grows,
 * or its name leaves the canvas: further out it only leaves further, or, for
 * a circle past the canvas's edge, it would be written across the canvas
 * away from it. Once every side is given up, the name takes the side
 * next to its circle that covers least, counted in `covering`. Then the best
 * ranked of the rest, below their circle only, that cover none of those,
 * until `budget` names are written.
 */
export function pickNames(
  sites: readonly NameSite[],
  avoid: readonly Circle[],
  budget: number,
  remPx: number,
  view: Rect,
): NamePick {
  const order = [...sites].sort(
    (a, b) =>
      Number(b.must) - Number(a.must) || b.rank - a.rank || a.index - b.index,
  );
  const kept: Rect[] = [];
  const spots = new Map<number, NameSpot>();
  let covering = 0;
  const outside = (r: Rect) =>
    r.left < view.left ||
    r.top < view.top ||
    r.right > view.right ||
    r.bottom > view.bottom;
  const hits = (r: Rect) =>
    avoid.filter((c) => coversCircle(c, r)).length +
    kept.filter((k) => overlaps(k, r)).length;
  for (const s of order) {
    const size = nameSize(s.text, remPx, s.width);
    if (s.must) {
      let spot: NameSpot | null = null;
      const open = new Set<Side>(SIDES);
      for (let out = 0; open.size > 0 && spot === null; out += LEADER_STEP_PX) {
        for (const side of SIDES) {
          if (!open.has(side)) continue;
          const rect = nameBox(size, s.circle, side, out);
          if (outside(rect)) {
            open.delete(side);
            continue;
          }
          const line = leaderRect(s.circle, side, out);
          // Further out the line only grows, so it crosses this for good.
          if (out > 0 && hits(line) > 0) {
            open.delete(side);
            continue;
          }
          if (hits(rect) > 0) continue;
          spot = { side, out };
          kept.push(rect);
          // A name written later may not run across this one's leader line.
          if (out > 0) kept.push(line);
          break;
        }
      }
      if (spot === null) {
        let best: Side = SIDES[0];
        let least = Number.POSITIVE_INFINITY;
        for (const side of SIDES) {
          const rect = nameBox(size, s.circle, side, 0);
          // Off screen is worse than any cover: an unread name helps no one.
          const cost =
            hits(rect) + (outside(rect) ? avoid.length + kept.length + 1 : 0);
          if (cost < least) {
            least = cost;
            best = side;
          }
        }
        covering += 1;
        spot = { side: best, out: 0 };
        kept.push(nameBox(size, s.circle, best, 0));
      }
      spots.set(s.index, spot);
      continue;
    }
    if (spots.size >= budget) break;
    const rect = nameBox(size, s.circle, "below", 0);
    if (hits(rect) > 0) continue;
    kept.push(rect);
    spots.set(s.index, { side: "below", out: 0 });
  }
  return { spots, covering };
}

/** A name in the dots look: written under its point, never past the canvas. */
export interface DotName {
  index: number;
  text: string;
  /** Its width as drawn, padding included, in px. */
  width: number;
  /** Its point, and the point's drawn radius. */
  circle: Circle;
  /** The reader asked for this one (pinned, cursor): always written. */
  must: boolean;
  /** Higher is written first among the rest. */
  rank: number;
}

/** Space kept between a point and its name, and between two names, in px. */
const DOT_NAME_GAP_PX = 4;
const DOT_NAME_PAD_PX = 2;

/**
 * The names to write in the dots look, each as the box it takes. A name takes
 * the first side of its point (below, above, right, left) where it covers no
 * name already written or text in `blocked`, no point in `points` and not its own point, slid along
 * to stay whole inside `view` less `edge`. One the reader asked for is always
 * written, below when no side is clear. The rest, best ranked first and never
 * the same text twice, are written only where a side is clear, until `budget`
 * of them are written.
 */
export function pickDotNames(
  sites: readonly DotName[],
  points: readonly { index: number; circle: Circle }[],
  budget: number,
  view: Rect,
  height: number,
  edge: number,
  blocked: readonly Rect[] = [],
): Map<number, Rect> {
  const order = [...sites].sort(
    (a, b) =>
      Number(b.must) - Number(a.must) || b.rank - a.rank || a.index - b.index,
  );
  const kept = new Map<number, Rect>();
  // Text already on the canvas (a block's own name) is kept clear like a name.
  blocked.forEach((r, k) => {
    kept.set(-1 - k, r);
  });
  const spoken = new Set<string>();
  const place = (s: DotName, side: Side): Rect => {
    const { x, y, r } = s.circle;
    const off = r + DOT_NAME_GAP_PX;
    const left =
      side === "right"
        ? x + off
        : side === "left"
          ? x - off - s.width
          : x - s.width / 2;
    const top =
      side === "below"
        ? y + off
        : side === "above"
          ? y - off - height
          : y - height / 2;
    const l = Math.min(
      Math.max(left, view.left + edge),
      view.right - edge - s.width,
    );
    const t = Math.max(
      view.top + edge,
      Math.min(top, view.bottom - edge - height),
    );
    return { left: l, top: t, right: l + s.width, bottom: t + height };
  };
  const pad = (r: Rect): Rect => ({
    left: r.left - DOT_NAME_PAD_PX,
    top: r.top - DOT_NAME_PAD_PX,
    right: r.right + DOT_NAME_PAD_PX,
    bottom: r.bottom + DOT_NAME_PAD_PX,
  });
  const clear = (s: DotName, r: Rect) => {
    if (coversCircle(s.circle, r)) return false;
    const room = pad(r);
    for (const k of kept.values()) if (overlaps(k, room)) return false;
    for (const p of points)
      if (p.index !== s.index && coversCircle(p.circle, r)) return false;
    return true;
  };
  const firstClear = (s: DotName): Rect | null => {
    for (const side of SIDES) {
      const r = place(s, side);
      if (clear(s, r)) return r;
    }
    return null;
  };
  let rest = 0;
  for (const s of order) {
    if (s.must) {
      kept.set(s.index, firstClear(s) ?? place(s, "below"));
      spoken.add(s.text);
      continue;
    }
    if (rest >= budget) break;
    if (spoken.has(s.text)) continue;
    const r = firstClear(s);
    if (r === null) continue;
    kept.set(s.index, r);
    spoken.add(s.text);
    rest += 1;
  }
  for (let k = 0; k < blocked.length; k += 1) kept.delete(-1 - k);
  return kept;
}

const CARD_GAP = 10;
const EDGE = 8;
const GRID_STEP = 24;

/**
 * Where the hover card goes: beside its node if that hides nothing lit,
 * otherwise the nearest spot in view that hides nothing, otherwise the spot
 * that hides least.
 */
export function placeCard(
  anchor: { x: number; y: number; r: number },
  card: { w: number; h: number },
  view: { w: number; h: number },
  avoid: readonly Rect[],
): { left: number; top: number } {
  const inView = (left: number, top: number) => ({
    left: Math.min(
      Math.max(left, EDGE),
      Math.max(EDGE, view.w - card.w - EDGE),
    ),
    top: Math.min(Math.max(top, EDGE), Math.max(EDGE, view.h - card.h - EDGE)),
  });
  const beside = [
    inView(anchor.x - card.w / 2, anchor.y - anchor.r - CARD_GAP - card.h),
    inView(anchor.x - card.w / 2, anchor.y + anchor.r + CARD_GAP),
    inView(anchor.x + anchor.r + CARD_GAP, anchor.y - card.h / 2),
    inView(anchor.x - anchor.r - CARD_GAP - card.w, anchor.y - card.h / 2),
  ];
  const grid: { left: number; top: number }[] = [];
  for (let top = EDGE; top + card.h <= view.h - EDGE; top += GRID_STEP)
    for (let left = EDGE; left + card.w <= view.w - EDGE; left += GRID_STEP)
      grid.push({ left, top });
  const centre = (p: { left: number; top: number }) =>
    Math.hypot(p.left + card.w / 2 - anchor.x, p.top + card.h / 2 - anchor.y);
  grid.sort((a, b) => centre(a) - centre(b));

  let best = beside[0];
  let fewest = Number.POSITIVE_INFINITY;
  for (const p of [...beside, ...grid]) {
    const rect = {
      left: p.left,
      top: p.top,
      right: p.left + card.w,
      bottom: p.top + card.h,
    };
    const hidden = avoid.filter((a) => overlaps(a, rect)).length;
    if (hidden === 0) return p;
    if (hidden < fewest) {
      fewest = hidden;
      best = p;
    }
  }
  return best;
}
