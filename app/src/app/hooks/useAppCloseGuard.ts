import type { UnsavedDraft } from "@/features/kanban/boardDraft";
import {
  draftSaveFailure,
  flushDrafts,
  unsavedDrafts,
} from "@/lib/flushDrafts";
import { flushWorkbench } from "@/modules/workbench/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef } from "react";

/** `ASK_EVENT` in `src-tauri/src/quit_guard.rs`. */
export const QUIT_ASK_EVENT = "hylla:quit-asked";

/** How the page reaches the app to save before a quit. */
export interface QuitClient {
  /** Closing the window; the close is held, never carried out here. */
  onCloseRequested(quit: () => void): Promise<() => void>;
  /**
   * Cmd-Q, the menu's Quit or the Dock's Quit, held by the app until this
   * page has saved. The Mac shutting down, restarting or logging out is
   * never held and never reaches this page.
   */
  onQuitAsked(quit: () => void): Promise<() => void>;
  /** Tells the app this page saves before a quit from now on. */
  ready(): Promise<void>;
  /** Saves the window layout now. */
  flushLayout(): Promise<void>;
  /**
   * Keeps a recovery copy of every unsaved file, saves board copies, then
   * device copies, and names every unsuccessful copy.
   */
  flushDrafts(): Promise<UnsavedDraft[]>;
  /** Unsuccessful board and device copies, including pending writes. */
  unsavedDrafts(): UnsavedDraft[];
  /** How long a quit waits for the layout and the drafts. */
  saveWithinMs: number;
  /**
   * Quits now. `notSaved` names what the quit could not save, for the app's
   * log: this page's console ends with the app.
   */
  quit(notSaved?: string): Promise<void>;
}

/**
 * How long a quit, or an update, waits for the window layout, the recovery
 * copies of unsaved files, and the comment and answer drafts. Past it the
 * quit stops waiting and logs what is not saved: a store that does not answer
 * must never keep the person in the app.
 */
export const SAVE_WITHIN_MS = 5000;

/** What a quit could not save. */
type NotSaved = {
  /** Why the window layout was not saved; `null` when it was. */
  layout: string | null;
  /** Each draft whose words are not kept. */
  drafts: UnsavedDraft[];
};

/** `null` once everything is saved; else what is not, each with why. */
function notSavedOf(left: NotSaved): NotSaved | null {
  return left.layout === null && left.drafts.length === 0 ? null : left;
}

/**
 * Saves the layout and every draft, waiting no longer than the bound, and
 * says what is not saved. Never throws: a failed save is told, so the quit
 * still goes on.
 */
export async function saveBeforeQuit(
  client: QuitClient,
): Promise<NotSaved | null> {
  let bound: ReturnType<typeof setTimeout> | undefined;
  const passed = new Promise<void>((resolve) => {
    bound = setTimeout(resolve, client.saveWithinMs);
  });
  const late = `No answer within ${client.saveWithinMs / 1000} s.`;
  try {
    const [layout, drafts] = await Promise.all([
      Promise.race([
        client.flushLayout().then(
          () => null,
          // The store's own words, without the error's class name.
          (e: unknown) => (e instanceof Error ? e.message : String(e)),
        ),
        passed.then(() => late),
      ]),
      Promise.race([
        client.flushDrafts().catch((e: unknown) => {
          console.error("quit: the drafts' save failed:", e);
          return draftSaveFailure(client.unsavedDrafts(), e);
        }),
        passed.then(() => client.unsavedDrafts()),
      ]),
    ]);
    return notSavedOf({ layout, drafts });
  } finally {
    clearTimeout(bound);
  }
}

export const tauriQuitClient: QuitClient = {
  flushLayout: () => flushWorkbench({ reportError: "caller" }),
  flushDrafts,
  unsavedDrafts,
  saveWithinMs: SAVE_WITHIN_MS,
  onCloseRequested: (quit) =>
    getCurrentWindow().onCloseRequested((event) => {
      event.preventDefault();
      quit();
    }),
  onQuitAsked: (quit) => listen<unknown>(QUIT_ASK_EVENT, () => quit()),
  ready: () => invoke<void>("app_quit_guard_ready"),
  quit: (notSaved) =>
    invoke<void>("app_quit", notSaved === undefined ? {} : { notSaved }),
};

/**
 * Saves before every quit a person starts, and asks nothing: closing the
 * window, Cmd-Q, the menu's Quit and the Dock's Quit. The app holds the quit
 * only while this page saves the layout, the drafts and a recovery copy of
 * every unsaved file; then the page quits. A save that fails or is too slow
 * is logged, and the quit goes on. The Mac shutting down, restarting or
 * logging out ends the app without this page: holding that quit would call
 * the shutdown off, so only what was saved before it is kept. Off where no
 * quit reaches the page.
 */
export function useAppCloseGuard({
  enabled = true,
  client = tauriQuitClient,
} = {}): void {
  /** A quit is saving or quitting; another asked meanwhile changes nothing. */
  const quitting = useRef(false);

  useEffect(() => {
    if (!enabled) return;
    let live = true;
    const quit = async () => {
      if (quitting.current) return;
      quitting.current = true;
      try {
        let notSaved: string | undefined;
        try {
          const left = await saveBeforeQuit(client);
          if (left !== null) notSaved = JSON.stringify(left);
        } catch (e) {
          notSaved = String(e);
        }
        if (notSaved !== undefined) {
          console.error("quit: not saved:", notSaved);
        }
        await client.quit(notSaved);
      } catch (e) {
        console.error("quit failed:", e);
      } finally {
        // A quit the app refused must not block the next one.
        quitting.current = false;
      }
    };
    const stops = [
      client.onCloseRequested(() => void quit()),
      client.onQuitAsked(() => void quit()),
    ];
    // Only once both listen does the app hold a quit for this page to save.
    void Promise.all(stops).then(
      async () => {
        if (!live) return;
        try {
          await client.ready();
          // Read by the real-app suite: a quit sent before this saves nothing.
          document.documentElement.dataset.quitGuard = "armed";
        } catch (e) {
          console.error("quit saves not armed:", e);
        }
      },
      (e) => console.error("quit saves not listening:", e),
    );
    return () => {
      live = false;
      delete document.documentElement.dataset.quitGuard;
      for (const stop of stops) {
        stop.then(
          (unlisten) => unlisten(),
          () => {},
        );
      }
    };
  }, [enabled, client]);
}
