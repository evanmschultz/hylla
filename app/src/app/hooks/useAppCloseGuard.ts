import type { UnsavedDraft } from "@/features/kanban/boardDraft";
import {
  draftSaveFailure,
  flushDrafts,
  unsavedDrafts,
} from "@/lib/flushDrafts";
import type { Tab } from "@/modules/tabs";
import { flushWorkbench } from "@/modules/workbench/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type RefObject,
  useCallback,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";

/** `ASK_EVENT` in `src-tauri/src/quit_guard.rs`. */
export const QUIT_ASK_EVENT = "hylla:quit-asked";

/**
 * Why the app is quitting, as `Reason::word` in `src-tauri/src/quit_guard.rs`
 * says it: a person's own quit, or the Mac shutting down, restarting or
 * logging out, where macOS ends the terminals too.
 */
export const QUIT_REASONS = ["quit", "shutdown", "restart", "logout"] as const;
export type QuitReason = (typeof QUIT_REASONS)[number];

/**
 * The reason a quit-asked event carries. One with none is a person's quit.
 * An unknown word is a mismatch with the app; it is logged and read as the
 * person's quit, so the question still shows.
 */
export function quitReasonOf(payload: unknown): QuitReason {
  if (payload === null || payload === undefined) return "quit";
  const known = QUIT_REASONS.find((r) => r === payload);
  if (known) return known;
  console.error("quit question: the app named an unknown reason:", payload);
  return "quit";
}

/** What "Quit Hylla?" tells the person. */
export type AppCloseBlocker = {
  reason: QuitReason;
  dirtyEditors: number;
  /** Terminals the quit ends; `null` when the app could not say. */
  endingTerminals: number | null;
  /** Why the app could not say, when it could not. */
  countError?: string;
};

/** How the page reaches the app to ask before a quit. */
export interface QuitClient {
  /** Closing the window; the close is held, never carried out here. */
  onCloseRequested(ask: () => void): Promise<() => void>;
  /**
   * Cmd-Q, the menu's Quit, the Dock's Quit, or the Mac shutting down,
   * restarting or logging out, held by the app, with its reason.
   */
  onQuitAsked(ask: (reason: QuitReason) => void): Promise<() => void>;
  /** Tells the app this page asks from now on. */
  ready(): Promise<void>;
  /** How many terminals a quit now would end. */
  endingTerminals(): Promise<number>;
  /** Saves the window layout now. */
  flushLayout(): Promise<void>;
  /**
   * Saves board copies, then device copies, and names every unsuccessful copy.
   */
  flushDrafts(): Promise<UnsavedDraft[]>;
  /** Unsuccessful board and device copies, including pending writes. */
  unsavedDrafts(): UnsavedDraft[];
  /** How long a quit waits for the layout and the drafts. */
  saveWithinMs: number;
  /** Quits, the person having said so. */
  quit(): Promise<void>;
  /**
   * The person said Cancel: the window they kept is theirs as it is now, so
   * the app forgets the frame it kept from before the question.
   */
  cancelled(): Promise<void>;
}

/**
 * How long an answered quit, or an update's, waits for the window layout and
 * for comment and answer drafts to reach the board. Past it the quit stops
 * waiting and says what is not saved: a store that does not answer must
 * never keep the person in the app.
 */
export const SAVE_WITHIN_MS = 5000;

/** What a quit could not save, said to the person before it goes on. */
export type NotSaved = {
  /** Why the window layout was not saved; `null` when it was. */
  layout: string | null;
  /** Each draft whose words the board does not hold. */
  drafts: UnsavedDraft[];
};

/** `null` once everything is saved; else what is not, each with why. */
function notSavedOf(left: NotSaved): NotSaved | null {
  return left.layout === null && left.drafts.length === 0 ? null : left;
}

/**
 * Saves the layout and every draft's board copy, waiting no longer than the
 * bound, and says what is not saved. Never throws: a failed save is told, so
 * the person can still quit.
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
  onCloseRequested: (ask) =>
    getCurrentWindow().onCloseRequested((event) => {
      event.preventDefault();
      ask();
    }),
  onQuitAsked: (ask) =>
    listen<unknown>(QUIT_ASK_EVENT, (e) => ask(quitReasonOf(e.payload))),
  ready: () => invoke<void>("app_quit_guard_ready"),
  endingTerminals: () => invoke<number>("pty_quit_ends"),
  quit: () => invoke<void>("app_quit"),
  cancelled: () => invoke<void>("app_quit_cancelled"),
};

/**
 * Asks before every quit a person starts: closing the window, Cmd-Q, the
 * menu's Quit, the Dock's Quit. Off where there is no quit to ask about.
 */
export function useAppCloseGuard(
  tabsRef: RefObject<Tab[]>,
  { enabled = true, client = tauriQuitClient } = {},
) {
  const [pendingAppClose, setPendingAppClose] =
    useState<AppCloseBlocker | null>(null);
  const [appCloseError, setAppCloseError] = useState<string | null>(null);
  /** Quit was pressed and the app is saving, within the bound. */
  const [appCloseSaving, setAppCloseSaving] = useState(false);
  /**
   * What the last Quit could not save. While it is shown, Quit quits at
   * once: the person has read what stays behind.
   */
  const [appCloseNotSaved, setNotSaved] = useState<NotSaved | null>(null);
  const told = useRef(false);
  const live = useRef(true);
  /** A question is open and unanswered. */
  const asking = useRef(false);
  const confirming = useRef(false);
  const attempt = useRef(0);

  // Tab inputs change what the question says, not the listener's lifetime.
  const ask = useEffectEvent(async (reason: QuitReason) => {
    let endingTerminals: number | null = null;
    let countError: string | undefined;
    try {
      endingTerminals = await client.endingTerminals();
    } catch (e) {
      countError = String(e);
    }
    // Counted after the await so edits made during it are seen.
    const dirtyEditors = tabsRef.current.filter(
      (t) => t.kind === "editor" && t.dirty,
    ).length;
    if (live.current) {
      asking.current = true;
      setAppCloseError(null);
      told.current = false;
      setNotSaved(null);
      setPendingAppClose({
        reason,
        dirtyEditors,
        endingTerminals,
        countError,
      });
    }
  });

  useEffect(() => {
    if (!enabled) return;
    live.current = true;
    const stops = [
      // Closing the window is the person's own quit.
      client.onCloseRequested(() => void ask("quit")),
      client.onQuitAsked((reason) => void ask(reason)),
    ];
    // Only once both listen does the app hold a quit for this page to ask.
    void Promise.all(stops).then(
      async () => {
        if (!live.current) return;
        try {
          await client.ready();
          // Read by the real-app suite: a quit sent before this goes through.
          document.documentElement.dataset.quitGuard = "armed";
        } catch (e) {
          console.error("quit question not armed:", e);
          toast.error("Quitting will not ask first", {
            description: String(e),
          });
        }
      },
      (e) => console.error("quit question not listening:", e),
    );
    return () => {
      live.current = false;
      attempt.current += 1;
      confirming.current = false;
      delete document.documentElement.dataset.quitGuard;
      for (const stop of stops) {
        stop.then(
          (unlisten) => unlisten(),
          () => {},
        );
      }
    };
  }, [enabled, client]);

  const confirmAppClose = useCallback(async () => {
    if (!live.current || !asking.current || confirming.current) return;
    confirming.current = true;
    setAppCloseError(null);
    const id = ++attempt.current;
    try {
      // Told what stays behind, the person's Quit quits: no second wait.
      if (!told.current) {
        setAppCloseSaving(true);
        const left = await saveBeforeQuit(client);
        if (!live.current || id !== attempt.current || !asking.current) return;
        if (left !== null) {
          console.error("quit: not saved:", JSON.stringify(left));
          told.current = true;
          setNotSaved(left);
          return;
        }
      }
      await client.quit();
      if (!live.current || id !== attempt.current) return;
      asking.current = false;
      setPendingAppClose(null);
    } catch (e) {
      if (!live.current || id !== attempt.current) return;
      console.error("quit failed:", e);
      setAppCloseError(String(e));
    } finally {
      if (id === attempt.current) {
        confirming.current = false;
        setAppCloseSaving(false);
      }
    }
  }, [client]);

  const cancelAppClose = useCallback(() => {
    setPendingAppClose(null);
    setAppCloseError(null);
    // The attempt it ends no longer clears its own saving state.
    setAppCloseSaving(false);
    setNotSaved(null);
    // The dialog closing after Quit, or a second close of one Cancel, is no
    // Cancel: only a question still open is answered here.
    if (!asking.current) return;
    attempt.current += 1;
    confirming.current = false;
    asking.current = false;
    client.cancelled().catch((e) => {
      console.error("quit cancel not told:", e);
      toast.error("Hylla may open at an old window size", {
        description: String(e),
      });
    });
  }, [client]);

  return {
    pendingAppClose,
    appCloseError,
    appCloseSaving,
    appCloseNotSaved,
    confirmAppClose,
    cancelAppClose,
  };
}
