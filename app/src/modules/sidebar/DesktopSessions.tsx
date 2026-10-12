import { onLinkStatus } from "@/lib/remote/linkStatus";
import { isLinkFailure } from "@/mobile/ipc/routes";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  type DesktopSessionInfo,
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
  const [listing, setListing] = useState<SessionListing>({ kind: "loading" });

  const asking = useRef(false);

  const refresh = useCallback(() => {
    // One ask at a time: a slow link must not queue an ask per tick behind it.
    if (!enabled || asking.current) return;
    asking.current = true;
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
      });
  }, [enabled]);

  // The computer says nothing when a terminal opens or closes there, so a list
  // left open is asked again while it is on screen: a list that shows last
  // minute's terminals is the same fault as a terminal showing last minute's
  // screen.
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
