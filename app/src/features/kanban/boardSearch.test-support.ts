import type { BoardSearchAnswer, BoardSearchRequest } from "@/lib/hylla";
import { vi } from "vitest";

/**
 * A desktop's board search for a test whose subject is not the search: it
 * offers keyword alone and answers each query with the card ids `found`
 * names for it, none for any other. A table, never a matcher, so no test
 * stands in for the search itself.
 */
export function answering(found: Readonly<Record<string, string[]>> = {}) {
  return vi.fn(
    async (request: BoardSearchRequest): Promise<BoardSearchAnswer> => {
      const ids =
        request.query === undefined ? [] : (found[request.query] ?? []);
      return {
        at_seq: 1,
        cards: ids.map((id) => ({
          id,
          key: id.split("/").pop() ?? id,
          score: 1,
          reasons: [],
        })),
        matched: ids.length,
        truncated: false,
        next_cursor: null,
        modes: ["keyword"],
      };
    },
  );
}
