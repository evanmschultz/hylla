import { vi } from "vitest";

/**
 * A board mark that moves on every poll, for a test whose board changes under
 * it without saying so: every poll then reads the board, as it would after a
 * write. A test of the mark itself uses a mark it controls.
 */
export function movingMark() {
  let n = 0;
  return vi.fn(async () => ({ mark: String(++n) }));
}
