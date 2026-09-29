/**
 * Whether the reader put the phone's soft keyboard away. xterm focuses its
 * input on any tap, and on iOS a focused text field raises the keyboard, so a
 * tap to read or scroll would bring back what the reader just put away.
 * `inputmode="none"` keeps the field focusable — a hardware keyboard and the
 * key row still type — while the soft keyboard stays down.
 */

let hidden = false;
const listeners = new Set<() => void>();

export function softKeyboardHidden(): boolean {
  return hidden;
}

export function subscribeSoftKeyboard(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Puts the choice on `field`, which a rebound terminal gets fresh. */
export function applySoftKeyboard(field: HTMLElement | null | undefined): void {
  if (!field) return;
  if (hidden) field.setAttribute("inputmode", "none");
  else field.removeAttribute("inputmode");
}

function set(next: boolean, field: HTMLElement | null | undefined): void {
  hidden = next;
  applySoftKeyboard(field);
  for (const fn of [...listeners]) fn();
}

/** Drops the keyboard and keeps it down until `showSoftKeyboard`. */
export function hideSoftKeyboard(field: HTMLElement | null | undefined): void {
  set(true, field);
  const active = document.activeElement;
  if (active instanceof HTMLElement) active.blur();
}

/**
 * Lets the keyboard back and raises it. Call inside the tap: iOS raises the
 * keyboard only for a focus made during a gesture.
 */
export function showSoftKeyboard(
  field: HTMLElement | null | undefined,
  focus: () => void,
): void {
  set(false, field);
  // A field that is already focused raises nothing when focused again, and
  // with `inputmode="none"` it may well be.
  if (field && document.activeElement === field) field.blur();
  focus();
}
