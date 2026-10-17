/**
 * Send while it cannot send yet: nothing typed, or held with its reason. It
 * stays readable, as the reason it is held is read with it: the theme's muted
 * label on its muted fill, which clears AA in every shipped theme, never the
 * main fill faded to half (DL-652: the theme's own colours only).
 *
 * Its fill and label change at once, never by a fade: Send turns held and
 * back on every send, and each frame of a fade between the two pairs mixes
 * them, a pale label on a mid fill well below AA until it settles.
 */
export const HELD_SEND =
  "transition-[border-color,box-shadow,translate] aria-disabled:opacity-100 aria-disabled:bg-muted aria-disabled:text-muted-foreground aria-disabled:hover:bg-muted";
