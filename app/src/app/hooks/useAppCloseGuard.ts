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
  /** Quits, the person having said so. */
  quit(): Promise<void>;
  /**
   * The person said Cancel: the window they kept is theirs as it is now, so
   * the app forgets the frame it kept from before the question.
   */
  cancelled(): Promise<void>;
}

export const tauriQuitClient: QuitClient = {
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
      await flushWorkbench({ reportError: "caller" });
      if (!live.current || id !== attempt.current || !asking.current) return;
      await client.quit();
      if (!live.current || id !== attempt.current) return;
      asking.current = false;
      setPendingAppClose(null);
    } catch (e) {
      if (!live.current || id !== attempt.current) return;
      console.error("quit failed:", e);
      setAppCloseError(String(e));
    } finally {
      if (id === attempt.current) confirming.current = false;
    }
  }, [client]);

  const cancelAppClose = useCallback(() => {
    setPendingAppClose(null);
    setAppCloseError(null);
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

  return { pendingAppClose, appCloseError, confirmAppClose, cancelAppClose };
}
