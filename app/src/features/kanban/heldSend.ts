/**
 * Send while it cannot send yet: nothing typed, or held with its reason. It
 * stays readable, as the reason it is held is read with it: the theme's muted
 * label on its muted fill, which clears AA in every shipped theme, never the
 * main fill faded to half (DL-652: the theme's own colours only).
 */
export const HELD_SEND =
  "aria-disabled:opacity-100 aria-disabled:bg-muted aria-disabled:text-muted-foreground aria-disabled:hover:bg-muted";
