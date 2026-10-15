import type { IconSvgElement } from "@hugeicons/react";
import { isTypingField } from "./viewport";

/** One key on the bar above the keyboard. */
export type KeyboardBarKey = {
  /** Stable within its screen; the key's test id ends in it. */
  id: string;
  /**
   * The key's accessible name. The word on the key, unless it shows `icon`,
   * where it is its tooltip too.
   */
  label: string;
  /** Drawn instead of the word: the mark a keyboard bar uses for it. */
  icon?: IconSvgElement;
  /** Says more than the label, for a pointer's tooltip. */
  title?: string;
  disabled?: boolean;
  /** One side of a switch: whether it is the side chosen. */
  pressed?: boolean;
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

/** Bars a screen keeps above the keyboard, each with its own key to hide it. */
const standing = new Set<Element>();

/** Declares `el` as such a bar while it is on screen. Returns the release. */
export function declareStandingKeys(el: Element): () => void {
  standing.add(el);
  keyboardKeysChanged();
  return () => {
    if (!standing.delete(el)) return;
    keyboardKeysChanged();
  };
}

/** A panel or dialog drawn over the screen, which covers its bars. */
const OVERLAY = '[role="dialog"], [role="alertdialog"]';

/**
 * Whether a bar the screen keeps already stands above the keyboard for
 * `field`: one is on screen, and neither it nor the field is in a panel over
 * the other.
 */
export function standingKeysFor(field: Element): boolean {
  const over = field.closest(OVERLAY);
  for (const el of standing) {
    if (el.isConnected && el.closest(OVERLAY) === over) return true;
  }
  return false;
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
 * Marks an element that keeps the bar while it holds focus, though it raises
 * no keyboard: an answer's preview, whose way back to the text is on the bar.
 */
export const KEEPS_BAR = "data-keeps-keyboard-bar";

/**
 * Whether the bar stands for `el` while it has focus. Not for a box whose
 * text is being sent (`aria-busy`): its keys have nothing to act on, and a
 * bar standing through the send went with the box a reply replaces, after
 * the card had brought the sent line into view, and left it under the
 * thread's foot. It comes back where the box stands once the send lands.
 */
export function holdsBar(el: Element | null): el is HTMLElement {
  if (el?.getAttribute("aria-busy") === "true") return false;
  return (
    raisesKeyboard(el) ||
    (el instanceof HTMLElement && el.hasAttribute(KEEPS_BAR))
  );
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
