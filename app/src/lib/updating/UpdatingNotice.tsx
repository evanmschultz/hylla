import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useState } from "react";

/** `UPDATING_EVENT` in `src-tauri/src/update_now.rs`. */
export const UPDATING_EVENT = "hylla:updating";

export interface UpdatingClient {
  /** Every update that quits the app; the payload names who asked. */
  onUpdating(listener: (requester: string) => void): Promise<() => void>;
  /** Tells the app the notice is on screen, so its quit goes on. */
  shown(): Promise<void>;
}

export const tauriUpdatingClient: UpdatingClient = {
  onUpdating: (listener) =>
    listen<string>(UPDATING_EVENT, (event) => listener(event.payload)),
  shown: () => invoke<void>("app_updating_shown"),
};

/** Resolves once the browser has painted what was rendered before it. */
function afterPaint(): Promise<void> {
  return new Promise((resolve) =>
    requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
  );
}

/**
 * What the person sees when an update quits Hylla without asking: the only
 * quit that does not ask. It covers the window, says the terminals keep
 * running, and tells the app once it has painted.
 */
export function UpdatingNotice({
  client = tauriUpdatingClient,
}: {
  client?: UpdatingClient;
}): JSX.Element | null {
  const [updating, setUpdating] = useState(false);

  useEffect(() => {
    let live = true;
    const stop = client.onUpdating(() => {
      if (live) setUpdating(true);
    });
    return () => {
      live = false;
      stop.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [client]);

  useEffect(() => {
    if (!updating) return;
    // The quit waits for this within its own bound, so a failure here only
    // shortens how long the notice shows.
    void afterPaint().then(() => client.shown().catch(() => {}));
  }, [updating, client]);

  if (!updating) return null;
  return (
    <div
      data-testid="updating-notice"
      className="fixed inset-0 z-[1000] flex items-center justify-center bg-background/90"
    >
      <div
        role="status"
        aria-live="assertive"
        className="max-w-sm rounded-md border border-border bg-card px-6 py-5 text-card-foreground shadow-lg"
      >
        <p className="text-section font-bold">Updating Hylla…</p>
        <p className="mt-2 text-body text-muted-foreground">
          Your terminals keep running.
        </p>
        <p className="text-body text-muted-foreground">
          Hylla opens again when the update is in.
        </p>
      </div>
    </div>
  );
}
