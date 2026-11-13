/**
 * Which way text in a phone terminal is selected by touch.
 *
 * True: the app draws the selection in the terminal's own selection model,
 * with its own handles and Copy bar (`touchSelection.ts`). False: the grid's
 * text is laid over it, invisible, for iOS to select (`textLayer.ts`).
 *
 * The one switch for both ways: the renderer pool loads the text layer only
 * when this is false, and the long-press goes to one way or the other.
 */
export const APP_DRAWS_TOUCH_SELECTION = true;
