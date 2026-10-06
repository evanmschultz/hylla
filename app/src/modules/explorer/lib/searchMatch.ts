/**
 * How a typed search matches a file's path. Fuzzy finds the letters in order
 * with anything between them; consecutive finds them side by side. Yazi offers
 * the same two.
 */
export type SearchMatch = "fuzzy" | "consecutive";

export const SEARCH_MATCHES: readonly SearchMatch[] = ["fuzzy", "consecutive"];

export const SEARCH_MATCH_DEFAULT: SearchMatch = "fuzzy";

export function isSearchMatch(value: unknown): value is SearchMatch {
  return value === "fuzzy" || value === "consecutive";
}

/**
 * A word the desktop's matcher already reads as a kind of its own: `!` leaves
 * out, `^` anchors at the start, `'` asks for the letters together, and `\`
 * takes the next one as a letter.
 */
const MARKED = /^[!^'\\]/;

/**
 * The query as the desktop's matcher (nucleo) reads it. Each word marked `'`
 * is matched as letters side by side, which is what consecutive asks; fuzzy is
 * the matcher's own reading, so the words go as typed.
 */
export function searchPattern(query: string, match: SearchMatch): string {
  const q = query.trim();
  if (match === "fuzzy") return q;
  return q
    .split(/\s+/)
    .filter((word) => word !== "")
    .map((word) => (MARKED.test(word) ? word : `'${word}`))
    .join(" ");
}
