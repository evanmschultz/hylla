import type {
  BoardSearchAnswer,
  BoardSearchMode,
  BoardSearchRequest,
} from "@/lib/hylla";
import type { Answer } from "./desktop.test-support";

/**
 * The desktop's `hylla_board_search_offer`: the modes it offers, keyword
 * alone unless the test says otherwise.
 */
export function offering(
  modes: readonly BoardSearchMode[] = ["keyword"],
): Answer {
  return () => ({ modes: [...modes] });
}

/**
 * The desktop's `hylla_board_search` for a test whose subject is not the
 * search: it offers keyword alone and answers each query with the card ids
 * `found` names for it, none for any other. A table, never a matcher, so no
 * test stands in for the search itself.
 */
export function answering(
  found: Readonly<Record<string, string[]>> = {},
): Answer {
  return ({ request }): BoardSearchAnswer => {
    const { query } = request as BoardSearchRequest;
    const ids = query === undefined ? [] : (found[query] ?? []);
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
  };
}
