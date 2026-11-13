import { linkRemoved, onLinkStatus } from "@/lib/remote/linkStatus";
import { isLinkFailure } from "@/mobile/ipc/routes";
import { SESSIONS_EVENT } from "@/modules/terminal/lib/terminalNames";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  type DesktopSessionInfo,
  heldDesktopListing,
  listDesktopSessions,
} from "./lib/desktopSession";

/** How often an open list asks the computer again. */
export const LIST_REFRESH_MS = 3000;

export type SessionListing =
  | { kind: "loading" }
  | { kind: "ready"; sessions: DesktopSessionInfo[] }
  /** The link is away or coming back; the list is read once it is live. */
  | { kind: "waiting" }
  /** The desktop failed; its own words are in the console log, never shown. */
  | { kind: "failed" };

/**
 * The terminals running on the paired computer, read over the link. Read again
 * whenever `changed` moves and each time the link comes back: the computer may
 * have opened or closed one while nobody was looking. `enabled` false is a
 * phone with no computer paired, which has nothing to ask.
 */
export function useDesktopSessions(
  enabled: boolean,
  changed: unknown,
): { listing: SessionListing; refresh: () => void } {
  // Opens on the list the phone last read, so the rows show in the first
  // frame; the read below brings them up to date. A removed device runs no
  // terminal there, so it opens on none.
  const [listing, setListing] = useState<SessionListing>(() => {
    const held = enabled && !linkRemoved() ? heldDesktopListing() : null;
    return held === null
      ? { kind: "loading" }
      : { kind: "ready", sessions: held };
  });

  const asking = useRef(false);
  const again = useRef(false);

  // Set below, so a read can ask once more after itself.
  const askAgain = useRef<() => void>(() => {});

  const refresh = useCallback(() => {
    if (!enabled) return;
    // One ask at a time: a slow link must not queue an ask per tick behind it.
    // One asked meanwhile is asked once more after it, so a terminal opened
    // during a read is not missed.
    if (asking.current) {
      again.current = true;
      return;
    }
    asking.current = true;
    again.current = false;
    // The rows already shown, or the line saying the link is away, stay while
    // the new answer is on its way.
    setListing((now) =>
      now.kind === "ready" || now.kind === "waiting"
        ? now
        : { kind: "loading" },
    );
    listDesktopSessions()
      .then(
        (sessions) => setListing({ kind: "ready", sessions }),
        (e: unknown) => {
          if (!isLinkFailure(e)) {
            console.error("[hylla] terminals could not be listed:", String(e));
            setListing({ kind: "failed" });
            return;
          }
          // The banner says the link is away; the rows shown stay.
          console.warn(
            "[hylla] terminals not listed; listed again when the link is back:",
            String(e),
          );
          setListing((now) =>
            now.kind === "ready" ? now : { kind: "waiting" },
          );
        },
      )
      .finally(() => {
        asking.current = false;
        if (again.current) askAgain.current();
      });
  }, [enabled]);
  askAgain.current = refresh;

  // The computer tells every phone when a terminal opens or closes there, so
  // the list shows it at once.
  useEffect(() => {
    if (!enabled) return;
    let stop: (() => void) | null = null;
    let gone = false;
    listen(SESSIONS_EVENT, refresh).then(
      (unlisten) => {
        if (gone) unlisten();
        else stop = unlisten;
      },
      (e: unknown) => {
        console.error(
          "[hylla] terminals opened on the computer show only on the next read:",
          String(e),
        );
      },
    );
    return () => {
      gone = true;
      stop?.();
    };
  }, [enabled, refresh]);

  // A telling missed while the link was away is caught by asking again while
  // the list is on screen.
  useEffect(() => {
    if (!enabled) return;
    const timer = setInterval(refresh, LIST_REFRESH_MS);
    return () => clearInterval(timer);
  }, [enabled, refresh]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `changed` is the caller's signal that the computer's terminals may have moved.
  useEffect(refresh, [refresh, changed]);

  useEffect(
    () =>
      onLinkStatus((status) => {
        if (status === "live") refresh();
      }),
    [refresh],
  );

  return { listing, refresh };
}
