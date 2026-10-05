import type { Terminal } from "@xterm/xterm";

/**
 * Whether the reader has reached the oldest row this phone holds while the
 * computer holds older ones: the desktop sent only its newest part, and that
 * part did not fill this phone's history.
 *
 * A phone whose history is full holds as many rows as the desktop's own
 * history keeps, so the computer has nothing older to show either.
 *
 * Said beside the grid, never written into it. Written into the terminal it
 * sat where a program draws, and the program's next redraw wrote over it.
 */
export function atHistoryTop(term: Terminal, cut: boolean): boolean {
  if (!cut) return false;
  const buffer = term.buffer.active;
  // A full-screen program keeps its own history; the grid has none to end.
  if (buffer.type !== "normal") return false;
  if (buffer.baseY === 0 || buffer.viewportY !== 0) return false;
  return buffer.length < term.rows + (term.options.scrollback ?? 0);
}
