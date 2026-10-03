import { isTypingField } from "./viewport";

/** One key on the bar above the keyboard. */
export type KeyboardBarKey = {
  /** Stable within its screen; the key's test id ends in it. */
  id: string;
  /** The word on the key, which is also its accessible name. */
  label: string;
  /** Says more than the label, for a pointer's tooltip. */
  title?: string;
  disabled?: boolean;
  run: () => void;
};

/**
 * What a screen puts on the bar. `"own"` is a screen that draws its own keys
 * above the keyboard, as the terminal does: the shared bar stays away there.
 */
export type KeyboardBarKeys = readonly KeyboardBarKey[] | "own";

type Source = () => KeyboardBarKeys;

const screens = new Map<Element, Source>();
const listeners = new Set<() => void>();
let version = 0;

/** Tells the bar a screen's keys may have changed. */
export function keyboardKeysChanged(): void {
  version += 1;
  for (const listener of listeners) listener();
}

export function subscribeKeyboardKeys(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function keyboardKeysVersion(): number {
  return version;
}

/**
 * Declares the keys for every field inside `el`. A screen inside another
 * declares its own: the nearest one to the field is the one that applies.
 * Returns the release.
 */
export function declareKeyboardKeys(el: Element, keys: Source): () => void {
  screens.set(el, keys);
  keyboardKeysChanged();
  return () => {
    if (screens.get(el) !== keys) return;
    screens.delete(el);
    keyboardKeysChanged();
  };
}

/**
 * The keys a field gets beside the one that hides the keyboard: those of the
 * nearest screen that declared any, else none.
 */
export function keysFor(field: Element): KeyboardBarKeys {
  for (let el: Element | null = field; el; el = el.parentElement) {
    const keys = screens.get(el);
    if (keys) return keys();
  }
  return [];
}

/**
 * A field the on-screen keyboard is up for. A read-only or disabled box takes
 * focus without raising one, and a bar offering to hide it would hide nothing.
 */
export function raisesKeyboard(el: Element | null): el is HTMLElement {
  if (!isTypingField(el)) return false;
  if (
    (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) &&
    (el.readOnly || el.disabled)
  ) {
    return false;
  }
  return true;
}
