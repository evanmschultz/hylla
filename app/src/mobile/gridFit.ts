/**
 * How the phone shows a grid sized to whichever device has control. Until the
 * phone takes it, that is the desktop's size, so the phone scales the font,
 * capped by BOTH axes so the desktop's rows fit on screen where legibility
 * allows: `fit` shrinks until every column is visible; `read` never drops below
 * a legible size and lets the grid pan past the screen edge.
 */
export type GridMode = "fit" | "read";

/** Smallest font a phone reader is expected to read without zooming. */
export const READ_MIN_FONT = 11;
/** Below this even an overview is noise; `fit` pans past it too. */
export const FIT_MIN_FONT = 5;
/** Upper bound: a small desktop grid should not render as billboard text. */
export const MAX_FONT = 16;

/** Cell metrics per px of font size: glyph advance and row height. */
export type CellRatio = { advance: number; line: number };

export type GridBox = { width: number; height: number };

/**
 * Font size in CSS px for a `cols`x`rows` grid in `box`. Null while the box
 * has not laid out yet, so a caller never applies a zero or infinite font.
 */
export function gridFontSize(
  mode: GridMode,
  box: GridBox,
  cols: number,
  rows: number,
  cell: CellRatio,
): number | null {
  if (!(box.width > 0) || !(box.height > 0)) return null;
  if (!(cols > 0) || !(rows > 0)) return null;
  if (!(cell.advance > 0) || !(cell.line > 0)) return null;
  const byWidth = box.width / (cols * cell.advance);
  const byHeight = box.height / (rows * cell.line);
  const floor = mode === "read" ? READ_MIN_FONT : FIT_MIN_FONT;
  const size = Math.min(MAX_FONT, Math.max(floor, Math.min(byWidth, byHeight)));
  // Tenth-px steps: finer gains nothing visible and churns xterm's re-measure.
  return Math.floor(size * 10) / 10;
}

/** A font step this small draws the same cells, so it is not worth a redraw. */
export const FONT_DEADBAND = 0.1;

/**
 * The font to draw at, given the one drawn now. A size that sits on a tenth's
 * edge measures a hair either side of it from one frame to the next, and each
 * flip redraws the whole grid under the reader's eyes.
 */
export function steadyFontSize(
  current: number | undefined,
  wanted: number,
): number {
  if (current === undefined) return wanted;
  return Math.abs(wanted - current) <= FONT_DEADBAND + 1e-9 ? current : wanted;
}

/**
 * The row the view's bottom edge rests on. A full-screen program keeps rows
 * under the cursor — its status lines — so the view goes on to the last row
 * with anything on it, but never so far that the cursor row leaves the top.
 */
export function pinRow(
  cursorRow: number,
  lastContentRow: number,
  rowsInView: number,
): number {
  const reach = cursorRow + Math.max(1, Math.floor(rowsInView)) - 1;
  return Math.max(cursorRow, Math.min(lastContentRow, reach));
}

/**
 * The grid this screen holds at the reader's own font: what the terminal is
 * resized to when this phone takes control. Null until laid out.
 */
export function screenGrid(
  box: GridBox,
  cell: CellRatio,
  fontSize: number,
): { cols: number; rows: number } | null {
  if (!(box.width > 0) || !(box.height > 0) || !(fontSize > 0)) return null;
  if (!(cell.advance > 0) || !(cell.line > 0)) return null;
  // A screen that holds a whole number of cells divides to a hair under it.
  const cols = Math.floor(box.width / (cell.advance * fontSize) + 1e-6);
  const rows = Math.floor(box.height / (cell.line * fontSize) + 1e-6);
  return cols > 0 && rows > 0 ? { cols, rows } : null;
}

/** True when the grid at `fontSize` is wider than the screen, so it pans. */
export function gridPans(
  width: number,
  cols: number,
  advance: number,
  fontSize: number,
): boolean {
  return cols * advance * fontSize > width + 0.5;
}

/**
 * scrollTop that keeps the cursor row's bottom edge in view, as low as the
 * content allows: the prompt sits at the bottom, like a native terminal.
 */
export function pinScrollTop(
  cursorRow: number,
  rowHeight: number,
  gridHeight: number,
  viewHeight: number,
): number {
  const max = Math.max(0, gridHeight - viewHeight);
  const cursorBottom = (cursorRow + 1) * rowHeight;
  return Math.min(max, Math.max(0, cursorBottom - viewHeight));
}

/**
 * scrollTop with something standing over the view's bottom: the keyboard, the
 * keys sheet or Compose. The view keeps the bottom edge it had at `restHeight`
 * with nothing over it (`restTop`), so the picture slides up by what covers it
 * and the lines that were at the bottom stay the bottom lines (DL-458). Never
 * past `extent`, the height of what the view scrolls over.
 *
 * Never further than puts `contentBottom`, the bottom edge of the row the view
 * rests on, at the view's bottom edge: under a few written lines the rest of
 * the screen is empty, and sliding that up takes the prompt off the top.
 */
export function slideScrollTop(
  restTop: number,
  restHeight: number,
  viewHeight: number,
  extent: number,
  contentBottom: number = Number.POSITIVE_INFINITY,
): number {
  const max = Math.max(0, extent - viewHeight);
  const slid = Math.min(
    restTop + restHeight - viewHeight,
    contentBottom - viewHeight,
  );
  return Math.min(max, Math.max(0, slid));
}

/**
 * scrollLeft that keeps the cursor's column in view, moving as little as it
 * can: a pan that re-centred on every keystroke would be unusable.
 *
 * `home` is a view the reader has not panned by hand. It goes back to the
 * grid's left edge whenever the cursor fits there, because that is where text
 * starts: a view left panned right by one long line shows the blank end of
 * every shorter line after it, and reads as a terminal that stopped drawing.
 */
export function panScrollLeft(
  cursorCol: number,
  colWidth: number,
  gridWidth: number,
  viewWidth: number,
  scrollLeft: number,
  home = false,
): number {
  const max = Math.max(0, gridWidth - viewWidth);
  const at = Math.min(max, Math.max(0, scrollLeft));
  const left = cursorCol * colWidth;
  const right = left + colWidth;
  if (home && right <= viewWidth) return 0;
  if (left < at) return Math.min(max, left);
  if (right > at + viewWidth) return Math.min(max, right - viewWidth);
  return at;
}

/**
 * Whether a scroll position still follows the cursor. More than one row above
 * the pin means the reader is looking back; returning to it resumes following.
 */
export function followsCursor(
  scrollTop: number,
  pinTop: number,
  rowHeight: number,
): boolean {
  return scrollTop >= pinTop - rowHeight;
}

/**
 * Whether to move the view back to the cursor. A RESIZE — the soft keyboard
 * taking half the height — moves the pin without the reader touching
 * anything, and the old offset is then further above it than a look-back ever
 * is, so measuring after the resize reads every keyboard as "they scrolled
 * away" and strands the prompt off-screen. What the reader was doing BEFORE
 * the resize is the only honest answer, so a resize carries it forward.
 *
 * Measured against the NEW pin alone, the view also "leaves" when the cursor
 * jumps many rows in one go (a replay, a burst of output) or when the browser
 * clamped the last pin because the grid had not grown yet — and the prompt is
 * stranded below. So a view still where it was last put (`pinnedAt`) keeps
 * following: only the reader scrolling up from there stops it.
 */
export function pinsToCursor(
  resized: boolean,
  wasFollowing: boolean,
  scrollTop: number,
  pinTop: number,
  rowHeight: number,
  pinnedAt: number | null = null,
): boolean {
  if (resized) return wasFollowing;
  if (followsCursor(scrollTop, pinTop, rowHeight)) return true;
  return wasFollowing && pinnedAt !== null && scrollTop >= pinnedAt - rowHeight;
}
