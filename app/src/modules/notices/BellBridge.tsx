import { onLinkStatus } from "@/lib/remote/linkStatus";
import { BELL_CHANGED_EVENT } from "@/modules/agents/lib/bellApi";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";

let reading = false;
let again = false;

/**
 * Reads the list. A change heard while a read is under way asks for one more
 * read after it, never one per change: a burst of a hundred notices costs two
 * reads, not a hundred, which matters most over the phone's link.
 */
function load(): void {
  if (reading) {
    again = true;
    return;
  }
  reading = true;
  void useAgentStore
    .getState()
    .loadNotifications()
    .finally(() => {
      reading = false;
      if (again) {
        again = false;
        load();
      }
    });
}

/**
 * Keeps this page's bell showing the one list the desktop keeps in work.db:
 * read when the page starts, again whenever a page or phone changes it, and
 * again when the page comes back into view, as a phone does after its link
 * was away.
 */
export function BellBridge() {
  useEffect(() => {
    load();
    let alive = true;
    let unlisten: (() => void) | undefined;
    listen(BELL_CHANGED_EVENT, load)
      .then((u) => {
        if (alive) unlisten = u;
        else u();
      })
      .catch((e: unknown) =>
        console.error("[hylla] bell: listening for changes failed:", e),
      );
    const onShow = () => {
      if (document.visibilityState === "visible") load();
    };
    document.addEventListener("visibilitychange", onShow);
    // A phone's first read can run before its link is up, and a link that came
    // back may have missed changes: either way the list is read once it is live.
    const offLink = onLinkStatus((status) => {
      if (status === "live") load();
    });
    return () => {
      alive = false;
      unlisten?.();
      offLink();
      document.removeEventListener("visibilitychange", onShow);
    };
  }, []);
  return null;
}
