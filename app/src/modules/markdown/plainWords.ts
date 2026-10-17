/**
 * Markdown as the words a reader sees it render to, on one line: for the
 * places that cannot render it, such as a name a screen reader says, a
 * notice, or a title. A link or a picture is its own words; its address is
 * never said, because an item's link address (`./ref/c1`) means nothing to a
 * person.
 */

/** `[words](address)` and `![words](address)`, an optional title included. */
const LINK = /!?\[([^\]\n]*)\]\([^)\n]*\)/g;
/** Marks that only style the words round them. */
const STYLE = /[*`~]+/g;
/** A heading's or a quote's mark at the start of a line. */
const LINE_MARK = /^[ \t]*(?:#{1,6}|>+)[ \t]*/gm;
/**
 * An underscore that marks emphasis: one not inside a word. A name such as
 * `file_name` keeps its own.
 */
const EMPHASIS = /(^|[^\p{L}\p{N}])_+|_+(?=[^\p{L}\p{N}]|$)/gu;

export function plainWords(markdown: string): string {
  return markdown
    .replace(LINK, "$1")
    .replace(LINE_MARK, "")
    .replace(STYLE, "")
    .replace(EMPHASIS, "$1")
    .replace(/\s+/g, " ")
    .trim();
}
