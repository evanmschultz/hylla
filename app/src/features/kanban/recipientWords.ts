/**
 * Says, beside the "To" row, why Send waits when no one is picked, and the
 * other way to pick (DL-681 item 1).
 */
export const PICK_RECIPIENT = "Pick who gets this, or type @ to pick a name.";

/** Every name, in words: "a", "a and b", "a, b and c". */
export function namesInWords(names: readonly string[]): string {
  if (names.length < 2) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Who a composer's text goes to, every name, in one sentence. */
export function toWords(picked: readonly string[]): string {
  return picked.length === 0 ? PICK_RECIPIENT : `To ${namesInWords(picked)}`;
}

/** What follows the first name where the rest are behind one press. */
export function andMore(picked: readonly string[]): string {
  return picked.length < 2 ? "" : ` and ${picked.length - 1} more`;
}
