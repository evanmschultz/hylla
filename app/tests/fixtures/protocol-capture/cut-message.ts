/** Where the flake's message was cut: two 64 KiB pipe packets. */
export const CUT_AT = 131_072;

/** The start of the cut message, which a capture must show. */
export const CUT_HEAD = '{"id":7,"result":{"value":"';

/** A protocol message cut mid-string at `CUT_AT` characters, as the pipe delivered it. */
export function cutMessage(): string {
  return CUT_HEAD + "x".repeat(CUT_AT - CUT_HEAD.length);
}
