/**
 * What is known of an open card that left the board: its read found it
 * archived, found no card (deleted), or has not landed yet (unknown).
 */
export type CardGoneAs = "archived" | "deleted" | "unknown";

/**
 * The lines said under "This card is no longer on the board.", one per line.
 * An archived card's questions still take an answer and a deleted card's do
 * not, so the reply lines show only while a question takes one; until the
 * read lands both cases are said.
 */
export function cardGoneLines(
  as: CardGoneAs,
  answerable: boolean,
): readonly string[] {
  if (as === "archived")
    return answerable
      ? ["Someone archived it.", "It can still save a reply."]
      : ["Someone archived it."];
  if (as === "deleted")
    return answerable
      ? ["Someone deleted it.", "It cannot save a reply. Your text stays here."]
      : ["Someone deleted it."];
  return answerable
    ? [
        "Someone archived or deleted it.",
        "An archived card can still save a reply.",
        "A deleted card cannot. Your text stays here.",
      ]
    : ["Someone archived or deleted it."];
}
