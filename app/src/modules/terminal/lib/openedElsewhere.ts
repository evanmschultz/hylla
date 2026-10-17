import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** `OPENED_EVENT` in `src-tauri/src/modules/pty/mod.rs`. */
export const OPENED_EVENT = "hylla:pty-opened";

/**
 * The one window that gives such a terminal a tab. Every window hears the
 * event, and a second window binding the terminal would take the first's
 * output, so exactly one may adopt it. `quit_guard::MAIN` in `src-tauri`.
 */
const ADOPTING_WINDOW = "main";

/**
 * A terminal the desktop opened that no window asked for, and its shell.
 * `replaces`: the kept tab a phone started it in place of (DL-661).
 */
export type OpenedElsewhere = {
  id: number;
  shellPid: number;
  replaces?: number;
};

const heard: OpenedElsewhere[] = [];
const takers = new Set<(opened: OpenedElsewhere) => void>();
let hearing = false;

/**
 * Starts hearing of terminals no window asked for, as one a phone starts.
 * Started before the page restores its tabs, so one that opens while they
 * are restored is kept until a taker comes, never missed. Resolves once
 * hearing; a failure is logged, and such terminals get a tab only at the next
 * launch. Any window but the adopting one never hears them.
 */
export async function hearOpenedElsewhere(): Promise<void> {
  if (hearing || typeof window === "undefined") return;
  hearing = true;
  try {
    if (getCurrentWindow().label !== ADOPTING_WINDOW) return;
    await listen<OpenedElsewhere>(OPENED_EVENT, (e) => {
      if (takers.size === 0) {
        heard.push(e.payload);
        return;
      }
      for (const take of takers) take(e.payload);
    });
  } catch (err) {
    hearing = false;
    console.error(
      "[hylla] a terminal started from another device gets no tab until Hylla next starts:",
      err,
    );
  }
}

/**
 * Hands `take` every terminal opened elsewhere: those heard before it came,
 * then each as it opens. Every such terminal is a desktop terminal like any
 * other (DL-653 item 1), so the page gives it a tab.
 */
export function takeOpenedElsewhere(
  take: (opened: OpenedElsewhere) => void,
): () => void {
  takers.add(take);
  for (const opened of heard.splice(0)) take(opened);
  return () => {
    takers.delete(take);
  };
}
