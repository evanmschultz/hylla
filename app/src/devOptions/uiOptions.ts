/**
 * THROWAWAY, DEV-ONLY: screenshot options for the "UI Fixes Needed" card
 * (DL-556 item 6: a UI change is picked from clean screenshot options before
 * it is built). Nothing here ships: every reader checks `uiOptionsOn()`, which
 * is true only in a build made with `VITE_HYLLA_UI_OPTIONS=1`.
 *
 * One letter per item, one number per option:
 *   A  where the screen's title lives once the phone's top bar is gone
 *   B  the Connected indicator
 *   C  how the board's header row looks with its search expanded (DL-557)
 *   D  how several terminals with notices are picked
 *   E  the desktop's top bar
 */

import { canGoBack, watchBack } from "@/lib/back";
import { useSyncExternalStore } from "react";

/** Whether back has somewhere to go, kept current. */
export function useCanGoBack(): boolean {
  return useSyncExternalStore(watchBack, canGoBack, canGoBack);
}

export type UiOptions = {
  A: 1 | 2 | 3;
  B: 1 | 2 | 3;
  C: 1 | 2;
  D: 1 | 2 | 3;
  E: 0 | 1 | 2;
};

export const UI_OPTION_COUNT: Record<keyof UiOptions, number> = {
  A: 3,
  B: 3,
  C: 2,
  D: 3,
  E: 2,
};

const DEFAULTS: UiOptions = { A: 1, B: 1, C: 1, D: 1, E: 0 };
const KEY = "hylla:uiopt";

export function uiOptionsOn(): boolean {
  return import.meta.env.VITE_HYLLA_UI_OPTIONS === "1";
}

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

/** `A2B1C2D1E2` → options; letters left out keep their defaults. */
export function parseUiOptions(text: string): UiOptions {
  const out: UiOptions = { ...DEFAULTS };
  for (const m of text.toUpperCase().matchAll(/([A-E])(\d)/g)) {
    const k = m[1] as keyof UiOptions;
    const v = Number(m[2]);
    if (v >= (k === "E" ? 0 : 1) && v <= UI_OPTION_COUNT[k]) {
      (out as Record<string, number>)[k] = v;
    }
  }
  return out;
}

export function formatUiOptions(o: UiOptions): string {
  return `A${o.A}B${o.B}C${o.C}D${o.D}E${o.E}`;
}

function readStored(): UiOptions {
  const fromUrl =
    typeof location === "undefined"
      ? null
      : new URLSearchParams(location.search).get("uiopt");
  if (fromUrl) return parseUiOptions(fromUrl);
  const raw = storage()?.getItem(KEY) ?? null;
  return raw === null ? { ...DEFAULTS } : parseUiOptions(raw);
}

let current: UiOptions | null = null;
const listeners = new Set<() => void>();

function emit(): void {
  for (const l of listeners) l();
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

export function uiOptions(): UiOptions {
  current ??= readStored();
  return current;
}

export function setUiOption<K extends keyof UiOptions>(
  key: K,
  value: UiOptions[K],
): void {
  current = { ...uiOptions(), [key]: value };
  try {
    storage()?.setItem(KEY, formatUiOptions(current));
  } catch {
    // A store that refuses keeps the choice for this session only.
  }
  emit();
}

/** The options in force, or null when this is not an options build. */
export function useUiOptions(): UiOptions | null {
  const o = useSyncExternalStore(subscribe, uiOptions, uiOptions);
  return uiOptionsOn() ? o : null;
}

/** One value the options build shares between places, kept current. */
function shared<T>(initial: T): {
  get: () => T;
  set: (next: T) => void;
  use: () => T;
} {
  let value = initial;
  const get = () => value;
  return {
    get,
    set: (next) => {
      if (Object.is(next, value)) return;
      value = next;
      emit();
    },
    use: () => useSyncExternalStore(subscribe, get, get),
  };
}

// ---------------------------------------------------------------- shared bits

/** The open screen's name, said by the App and read by A2/A3. */
const title = shared("");
export const setScreenTitle = title.set;
export const useScreenTitle = title.use;

/** The link indicator's state, said by the phone's boot and drawn by B2. */
export type LinkInfo = {
  tone: "live" | "waiting" | "off" | "fault";
  label: string;
  detail: string[];
  actions: { label: string; onClick: () => void; destructive?: boolean }[];
};
const link = shared<LinkInfo | null>(null);
export const setLinkInfo = link.set;
export const useLinkInfo = link.use;

/**
 * B2: the header rows the indicator folds into. The terminal's row wins over
 * the board's, because the terminal's row is mounted only while it is shown.
 */
const boardSlot = shared<HTMLElement | null>(null);
const terminalSlot = shared<HTMLElement | null>(null);
export const setBoardLinkSlot = boardSlot.set;
export const setTerminalLinkSlot = terminalSlot.set;
export function useLinkSlot(): HTMLElement | null {
  const t = terminalSlot.use();
  const b = boardSlot.use();
  return t ?? b;
}

/** The board's search shown open, by a tap or by the options picker. */
const searchOpen = shared(false);
export const setSearchOpen = searchOpen.set;
export const useSearchOpen = searchOpen.use;

/** The picker sheet, opened by a long press on the bar's Sidebar item. */
const pickerOpen = shared(false);
export const setPickerOpen = pickerOpen.set;
export const usePickerOpen = pickerOpen.use;

/**
 * SAMPLE notice counts: the per-level notice feed the bubbles would read is
 * not built, so the options build shows fixed numbers, the same in every shot.
 */
export type SampleNotices = { board: number; terminals: number[] };
const SAMPLE: SampleNotices = { board: 3, terminals: [2, 1] };
export function useSampleNotices(): SampleNotices {
  return SAMPLE;
}
