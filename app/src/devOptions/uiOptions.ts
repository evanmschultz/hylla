/**
 * THROWAWAY, DEV-ONLY: screenshot options for the "UI Fixes Needed" card
 * (DL-556 item 6: a UI change is picked from clean screenshot options before
 * it is built). Nothing here ships: every reader checks `uiOptionsOn()`, which
 * is true only in a build made with `VITE_HYLLA_UI_OPTIONS=1`.
 *
 * One letter per item, one number per option:
 *   A  where the screen's title lives once the phone's top bar is gone
 *   B  the Connected strip and the back arrow
 *   C  the board's collapsible search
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
  C: 1 | 2 | 3;
  D: 1 | 2 | 3;
  E: 0 | 1 | 2;
};

export const UI_OPTION_COUNT: Record<keyof UiOptions, number> = {
  A: 3,
  B: 3,
  C: 3,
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

/** `A2B1C3D1E2` → options; letters left out keep their defaults. */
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

// ---------------------------------------------------------------- shared bits

/** The open screen's name, said by the App and read by the phone's strip. */
let title = "";
export function setScreenTitle(next: string): void {
  if (next === title) return;
  title = next;
  emit();
}
export function useScreenTitle(): string {
  return useSyncExternalStore(
    subscribe,
    () => title,
    () => title,
  );
}

/** The link indicator's state, said by the phone's boot and drawn in the bar under B3. */
export type LinkInfo = {
  tone: "live" | "waiting" | "off" | "fault";
  label: string;
  detail: string[];
  actions: { label: string; onClick: () => void; destructive?: boolean }[];
};
let link: LinkInfo | null = null;
export function setLinkInfo(next: LinkInfo | null): void {
  link = next;
  emit();
}
export function useLinkInfo(): LinkInfo | null {
  return useSyncExternalStore(
    subscribe,
    () => link,
    () => link,
  );
}

/** The board's search shown open, by a tap or by the options picker. */
let searchOpen = false;
export function setSearchOpen(next: boolean): void {
  if (next === searchOpen) return;
  searchOpen = next;
  emit();
}
export function useSearchOpen(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => searchOpen,
    () => searchOpen,
  );
}

/**
 * SAMPLE notice counts: the per-level notice feed the bubbles would read is
 * not built, so the options build shows fixed numbers. A tap clears one, as
 * the real bubble would.
 */
export type SampleNotices = { board: number; terminals: number[] };
let notices: SampleNotices = { board: 3, terminals: [2, 1] };
export function sampleNotices(): SampleNotices {
  return notices;
}
export function clearBoardNotices(): void {
  notices = { ...notices, board: 0 };
  emit();
}
export function clearTerminalNotice(index: number): void {
  notices = {
    ...notices,
    terminals: notices.terminals.map((n, i) => (i === index ? 0 : n)),
  };
  emit();
}
export function resetSampleNotices(): void {
  notices = { board: 3, terminals: [2, 1] };
  emit();
}
export function useSampleNotices(): SampleNotices {
  return useSyncExternalStore(subscribe, sampleNotices, sampleNotices);
}
