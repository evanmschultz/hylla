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
/** Space between a circle and its name, in px, as `.gp-under`'s top. */
const NAME_GAP_PX = 4;
/** Advance of one character, as a share of the font size. Generous, so an estimate never undersells a name. */
const CHAR_EM = 0.56;

/**
 * The box a name takes under its circle: as wide as its text up to the
 * column, wrapping to at most two lines.
 */
export function nameRect(
  text: string,
  x: number,
  circleBottom: number,
  remPx: number,
): Rect {
  const font = NAME_FONT_REM * remPx;
  const max = NAME_MAX_REM * remPx;
  const natural = text.length * CHAR_EM * font;
  const lines = natural > max ? 2 : 1;
  const w = Math.min(natural, max);
  const top = circleBottom + NAME_GAP_PX;
  return {
    left: x - w / 2,
    top,
    right: x + w / 2,
    bottom: top + lines * NAME_LINE * font,
  };
}

export interface NameSite {
  index: number;
  rect: Rect;
  /** The reader asked for this one (focus, cursor, pin): written whatever it covers. */
  must: boolean;
  /** Higher is written first among the rest. */
  rank: number;
}

/**
 * The names to write: every `must`, then the best ranked that cover no name
 * already written and no circle in `avoid`, up to `budget` of them.
 */
export function pickNames(
  sites: readonly NameSite[],
  avoid: readonly Rect[],
  budget: number,
): Set<number> {
  const order = [...sites].sort(
    (a, b) =>
      Number(b.must) - Number(a.must) || b.rank - a.rank || a.index - b.index,
  );
  const kept: Rect[] = [];
  const out = new Set<number>();
  for (const s of order) {
    if (!s.must) {
      if (out.size >= budget) break;
      if (kept.some((k) => overlaps(k, s.rect))) continue;
      if (avoid.some((c) => overlaps(c, s.rect))) continue;
    }
    kept.push(s.rect);
    out.add(s.index);
  }
  return out;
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
