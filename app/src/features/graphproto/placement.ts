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

/** The box a name takes on one side of a circle of radius `r` at (x, y). */
export function nameRectAt(
  text: string,
  x: number,
  y: number,
  r: number,
  remPx: number,
  side: Side,
  width?: number,
): Rect {
  const { w, h } = nameSize(text, remPx, width);
  const gap = r + NAME_GAP_PX;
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

/** Every side's box for one name, in `SIDES` order. */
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

export interface NameSite {
  index: number;
  /** The box the name takes on each side; a name not asked for only ever goes below. */
  rects: Record<Side, Rect>;
  /** The reader asked for this one (focus, cursor, pin): always written, on the clearest side. */
  must: boolean;
  /** Higher is written first among the rest. */
  rank: number;
}

export interface NamePick {
  /** The names written, each with the side it is written on. */
  sides: Map<number, Side>;
  /**
   * Names the reader asked for that cover a lit circle or another name on
   * every side, so were written where they cover least. Zero is the goal; a
   * check reads it.
   */
  covering: number;
}

/**
 * The names to write. Each `must` takes the first side (below, above, right,
 * left) that covers no circle in `avoid`, no name already written and nothing
 * outside `view`; with no such side, the side that covers least. Then the best
 * ranked of the rest, below their circle only, that cover none of those, until
 * `budget` names are written.
 */
export function pickNames(
  sites: readonly NameSite[],
  avoid: readonly Rect[],
  budget: number,
  view?: Rect,
): NamePick {
  const order = [...sites].sort(
    (a, b) =>
      Number(b.must) - Number(a.must) || b.rank - a.rank || a.index - b.index,
  );
  const kept: Rect[] = [];
  const sides = new Map<number, Side>();
  let covering = 0;
  const outside = (r: Rect) =>
    view !== undefined &&
    (r.left < view.left ||
      r.top < view.top ||
      r.right > view.right ||
      r.bottom > view.bottom);
  for (const s of order) {
    if (s.must) {
      let best: Side = SIDES[0];
      let least = Number.POSITIVE_INFINITY;
      for (const side of SIDES) {
        const rect = s.rects[side];
        const hits =
          avoid.filter((c) => overlaps(c, rect)).length +
          kept.filter((k) => overlaps(k, rect)).length;
        // Off screen is worse than any cover: an unread name helps no one.
        const cost =
          hits + (outside(rect) ? avoid.length + kept.length + 1 : 0);
        if (cost < least) {
          least = cost;
          best = side;
        }
        if (cost === 0) break;
      }
      if (least > 0) covering += 1;
      kept.push(s.rects[best]);
      sides.set(s.index, best);
      continue;
    }
    if (sides.size >= budget) break;
    const rect = s.rects.below;
    if (kept.some((k) => overlaps(k, rect))) continue;
    if (avoid.some((c) => overlaps(c, rect))) continue;
    kept.push(rect);
    sides.set(s.index, "below");
  }
  return { sides, covering };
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
