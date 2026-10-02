import { useSyncExternalStore } from "react";

/**
 * Where the terminal's two phone buttons sit. The status strip under the
 * terminal lends its spare width, so the buttons cost the terminal no row; a
 * layout with no strip leaves this empty and the terminal draws them itself.
 */
let slot: HTMLElement | null = null;
const listeners = new Set<() => void>();

/** A ref callback: the strip mounts with its slot and takes it away with it. */
export function setTerminalKeysSlot(el: HTMLElement | null): void {
  if (slot === el) return;
  slot = el;
  for (const fn of [...listeners]) fn();
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function useTerminalKeysSlot(): HTMLElement | null {
  return useSyncExternalStore(subscribe, () => slot);
}

/**
 * Where the strip says who holds the terminal, beside its name. Drawn over
 * the terminal instead, the mark sat on the first line of its output.
 */
let ownerSlot: HTMLElement | null = null;

/** A ref callback, as `setTerminalKeysSlot` is. */
export function setTerminalOwnerSlot(el: HTMLElement | null): void {
  if (ownerSlot === el) return;
  ownerSlot = el;
  for (const fn of [...listeners]) fn();
}

export function useTerminalOwnerSlot(): HTMLElement | null {
  return useSyncExternalStore(subscribe, () => ownerSlot);
}

/**
 * True while the keys sheet holds the bottom of the screen. It takes height
 * from the terminal the way the soft keyboard does, and must no more resize
 * the terminal than the keyboard may.
 */
export const KEYS_OPEN_FLAG = "terminalKeys";

export function keysSheetOpen(): boolean {
  return document.documentElement.dataset[KEYS_OPEN_FLAG] === "open";
}
