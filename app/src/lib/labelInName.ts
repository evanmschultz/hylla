/**
 * Label in Name (WCAG 2.5.3): a control is named by voice with the words it
 * shows, so its accessible name must hold them. A mark such as ⌃ or ← is a
 * symbol, not words, and is left to the name's own wording.
 */

/** Letters and digits only, in lower case: how a spoken name is matched. */
function bare(text: string): string {
  return text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
}

/**
 * The words a label shows, its marks dropped: "CtrlC" shows "Ctrl C", "⌃C"
 * shows "C", "⌃⌥" shows none.
 */
export function shownWords(label: string): string {
  return label
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .replace(/(\p{Ll})(\p{Lu})/gu, "$1 $2")
    .trim()
    .replace(/\s+/g, " ");
}

/** True when `name` holds the words `label` shows, as speech would match. */
export function nameHoldsLabel(label: string, name: string): boolean {
  return bare(name).includes(bare(shownWords(label)));
}

/**
 * `name` where it already holds what `label` shows; otherwise the shown words
 * first, so a voice command saying them reaches the control: "Chars" with
 * "Show Characters keys" gives "Chars, show Characters keys". A comma, since a
 * screen reader pauses on one and may speak a colon.
 */
export function labelInName(label: string, name: string): string {
  if (nameHoldsLabel(label, name)) return name;
  return lead(shownWords(label), name);
}

/**
 * `name` with the words `label` shows always first, even where it holds them
 * further on: one of a row of worded controls is read out as the rest are,
 * and is found by the word heard first ("Move, hide Move keys" beside
 * "Chars, hide Characters keys"). A label of marks alone leaves `name` as is.
 */
export function labelFirst(label: string, name: string): string {
  const words = shownWords(label);
  if (words === "" || bare(name).startsWith(bare(words))) return name;
  return lead(words, name);
}

function lead(words: string, name: string): string {
  return `${words}, ${name.charAt(0).toLowerCase()}${name.slice(1)}`;
}
