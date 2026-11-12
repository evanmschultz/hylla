/**
 * How many tiles a column draws at first, and the least it adds each time
 * the reader comes near the drawn end. A large board holds thousands of
 * cards; drawing them all made it slow (card
 * speed-1-window-the-board-2026-11-12).
 */
export const WINDOW_PAGE = 30;

/**
 * The most tiles one step of growth may add. A jump far down a page that a
 * taller neighbour holds open can leave a column's drawn end tens of
 * thousands of pixels above the view. Steps of up to this many follow one
 * another, a frame or two apart, until the view is filled: drawing hundreds
 * of tiles in one step holds a single frame for a third of a second, and in
 * all takes no less time.
 */
export const GROW_BOUND = 2 * WINDOW_PAGE;

/**
 * How many tiles to add so a column's drawn end passes `bottom`, the lowest
 * point of the column the reader sees. `top` is where the column's tiles
 * start and `end` is where the `drawn` tiles end: the shortfall is counted in
 * their mean height, and a page more puts the next mark out of view. Never
 * less than a page, never more than {@link GROW_BOUND}.
 */
export function growStep(
  drawn: number,
  top: number,
  end: number,
  bottom: number,
): number {
  const mean = drawn > 0 && end > top ? (end - top) / drawn : 0;
  const short = mean > 0 && bottom > end ? Math.ceil((bottom - end) / mean) : 0;
  return Math.min(GROW_BOUND, short + WINDOW_PAGE);
}
