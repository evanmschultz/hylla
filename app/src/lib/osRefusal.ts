/**
 * The system's own words for a refusal the desktop passes up as text, macOS,
 * Linux and Windows alike. The desktop sends the OS text, not a kind, so the
 * text is all there is to read.
 */

/** A path that is not there: never made, deleted, or moved away. */
export const NOT_THERE =
  /^(no such file or directory|the system cannot find the (path|file) specified)\b/i;
