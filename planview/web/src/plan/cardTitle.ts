/**
 * Where an option card's title may end when it does not fit two lines. A cut
 * lands only between words, never inside inline code, a link or bold text,
 * and prefers the end of a clause; it never leaves a dangling "and" or "the".
 */

import { INLINE } from "./Markdown";

/** Words a title may not end on: the phrase they start is not there. */
const DANGLING = new Set([
  "a", "an", "the", "and", "or", "but", "nor", "of", "to", "in", "on", "at", "by", "for", "from",
  "with", "as", "into", "onto", "than", "then", "that", "which", "who", "its", "their", "his", "her",
  "plus", "via", "per", "if", "when", "while", "until", "so", "not", "no", "is", "are", "be", "+",
  "·", "-", "–", "—", "/", "&",
]);

/** A colon is left out: "Question 1:" ends a label, not a phrase, and says nothing. */
const CLAUSE_END = /[,;)]$/;
const TRAILING = /[\s,;:.\-–—·(+/&]+$/;

/** Indices of the spaces a title may end at: outside every inline token. */
export function cutPoints(text: string): { at: number; depth: number }[] {
  const inside: [number, number][] = [];
  for (const m of text.matchAll(INLINE)) {
    const at = m.index ?? 0;
    inside.push([at, at + m[0].length]);
  }
  const out: { at: number; depth: number }[] = [];
  let depth = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === "(") depth++;
    else if (c === ")") depth = Math.max(0, depth - 1);
    else if (c === " " && i > 0 && !inside.some(([s, e]) => i > s && i < e)) out.push({ at: i, depth });
  }
  return out;
}

/** What the reader sees of some Markdown, for measuring. */
export function visible(md: string): string {
  return md.replace(INLINE, (tok) => {
    if (tok.startsWith("`")) return tok.slice(1, -1);
    if (tok.startsWith("**")) return tok.slice(2, -2);
    if (tok.startsWith("[")) return tok.slice(1, tok.indexOf("]"));
    if (tok.startsWith("![")) return tok.slice(2, tok.indexOf("]"));
    return tok.slice(1, -1);
  });
}

function lastWord(text: string, end: number): string {
  const head = text.slice(0, end).trimEnd();
  const i = head.lastIndexOf(" ");
  return head.slice(i + 1).toLowerCase();
}

/**
 * The cut to use when the first `fit` + 1 cut points are the most that fit.
 * Prefers a clause end that keeps two thirds of what fits; otherwise steps
 * back past dangling words. Returns the title text, ending in "…".
 */
export function shorten(text: string, points: { at: number; depth: number }[], fit: number): string {
  let pick = -1;
  for (let j = fit; j >= Math.max(1, Math.ceil((fit * 2) / 3)); j--) {
    if (points[j].depth === 0 && CLAUSE_END.test(text.slice(0, points[j].at).trimEnd())) {
      pick = j;
      break;
    }
  }
  if (pick < 0) {
    pick = fit;
    while (pick > 0 && DANGLING.has(lastWord(text, points[pick].at).replace(/[,;:.]+$/, ""))) pick--;
  }
  return `${text.slice(0, points[pick].at).replace(TRAILING, "")}…`;
}
