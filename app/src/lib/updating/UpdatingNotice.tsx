import { Button } from "@/components/ui/button";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

/** `UPDATING_EVENT` in `src-tauri/src/update_now.rs`. */
export const UPDATING_EVENT = "hylla:updating";
/** `CALLED_OFF_EVENT` in `src-tauri/src/update_now.rs`. */
export const CALLED_OFF_EVENT = "hylla:update-called-off";

export interface UpdatingClient {
  /** Every update that asks to quit the app; the payload names who asked. */
  onUpdating(listener: (requester: string) => void): Promise<() => void>;
  /** An update this page heard of will not happen now; the payload says why. */
  onCalledOff(listener: (why: string) => void): Promise<() => void>;
  /** The notice is on screen and no file is unsaved: the quit goes on. */
  shown(): Promise<void>;
  /** Files are unsaved: the update waits while the person saves them. */
  hold(unsaved: number): Promise<void>;
  /** The person said not now: the update is called off. */
  decline(): Promise<void>;
}

const answer = (args: Record<string, unknown>) =>
  invoke<void>("app_update_answer", args);

export const tauriUpdatingClient: UpdatingClient = {
  onUpdating: (listener) =>
    listen<string>(UPDATING_EVENT, (event) => listener(event.payload)),
  onCalledOff: (listener) =>
    listen<string>(CALLED_OFF_EVENT, (event) => listener(event.payload)),
  shown: () => answer({ answer: "shown" }),
  hold: (unsaved) => answer({ answer: "held", unsaved }),
  decline: () => answer({ answer: "declined" }),
};

/** Resolves once the browser has painted what was rendered before it. */
function afterPaint(): Promise<void> {
  return new Promise((resolve) =>
    requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
  );
}

type Update = { requester: string; phase: "waiting" | "updating" };

function unsavedLine(n: number): string {
  return n === 1
    ? "1 file has unsaved changes."
    : `${n} files have unsaved changes.`;
}

/**
 * What the person sees when an update asks to quit Hylla, the only quit that
 * does not ask "Quit Hylla?". It is never silent: it names who asked. With
 * files unsaved it never quits: it says so, waits while the person saves
 * them, and lets them say not now. Once nothing is unsaved it covers the
 * window, says the terminals keep running, and tells the app it painted.
 */
export function UpdatingNotice({
  client = tauriUpdatingClient,
  dirtyEditors = 0,
}: {
  client?: UpdatingClient;
  /** Files open with unsaved changes, now. */
  dirtyEditors?: number;
}): JSX.Element | null {
  const [update, setUpdate] = useState<Update | null>(null);
  const dirty = useRef(dirtyEditors);
  dirty.current = dirtyEditors;
  const live = useRef(update);
  live.current = update;

  useEffect(() => {
    let mounted = true;
    const stopUpdating = client.onUpdating((requester) => {
      if (!mounted) return;
      const unsaved = dirty.current;
      if (unsaved > 0) {
        setUpdate({ requester, phase: "waiting" });
        client.hold(unsaved).catch((e) => {
          console.error("the update was not told files are unsaved:", e);
        });
      } else {
        setUpdate({ requester, phase: "updating" });
      }
    });
    const stopCalledOff = client.onCalledOff((why) => {
      if (!mounted || live.current === null) return;
      setUpdate(null);
      toast.info("Hylla did not update", { description: why });
    });
    return () => {
      mounted = false;
      for (const stop of [stopUpdating, stopCalledOff]) {
        stop.then(
          (unlisten) => unlisten(),
          () => {},
        );
      }
    };
  }, [client]);

  // Every file saved: the update goes on.
  useEffect(() => {
    if (update?.phase === "waiting" && dirtyEditors === 0) {
      setUpdate({ ...update, phase: "updating" });
    }
  }, [update, dirtyEditors]);

  useEffect(() => {
    if (update?.phase !== "updating") return;
    // The quit waits for this within its own bound; a failure here leaves
    // the app open, which the app tells every window.
    void afterPaint().then(() =>
      client.shown().catch((e) => {
        console.error("the update was not told the notice showed:", e);
      }),
    );
  }, [update?.phase, client]);

  if (update === null) return null;
  const askedBy = `Asked by ${update.requester}.`;
  if (update.phase === "waiting") {
    return (
      <section
        data-testid="update-waiting"
        aria-labelledby="update-waiting-title"
        className="fixed right-16 bottom-16 z-[1000] max-w-sm rounded-md border border-border bg-card px-5 py-4 text-card-foreground shadow-lg"
      >
        <h2 id="update-waiting-title" className="text-section font-bold">
          Hylla wants to update
        </h2>
        <div role="status" aria-live="polite" className="mt-2 text-body">
          <p>{askedBy}</p>
          <p>{unsavedLine(dirtyEditors)}</p>
          <p>Save them, and the update goes on.</p>
          <p className="text-muted-foreground">Your terminals keep running.</p>
        </div>
        <div className="mt-3 flex justify-end">
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              setUpdate(null);
              client.decline().catch((e) => {
                console.error("the update was not told not now:", e);
                toast.error("Hylla could not call off the update", {
                  description: String(e),
                });
              });
            }}
          >
            Not now
          </Button>
        </div>
      </section>
    );
  }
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
        <p className="mt-2 text-body text-muted-foreground">{askedBy}</p>
        <p className="text-body text-muted-foreground">
          Your terminals keep running.
        </p>
        <p className="text-body text-muted-foreground">
          Hylla opens again when the update is in.
        </p>
      </div>
    </div>
  );
}
