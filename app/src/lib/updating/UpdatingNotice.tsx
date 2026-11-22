import { SAVE_WITHIN_MS } from "@/app/hooks/useAppCloseGuard";
import { Button } from "@/components/ui/button";
import type { UnsavedDraft } from "@/features/kanban/boardDraft";
import {
  draftSaveFailure,
  flushDrafts,
  unsavedDrafts,
} from "@/lib/flushDrafts";
import { flushWorkbench } from "@/modules/workbench/store";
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
  /** The notice is on screen and everything is kept: the quit goes on. */
  shown(): Promise<void>;
  /** Copies could not be kept: the update waits for the person's choice. */
  hold(unsaved: number): Promise<void>;
  /** The person said not now: the update is called off. */
  decline(): Promise<void>;
  /**
   * Keeps a recovery copy of every unsaved file, saves board copies, then
   * device copies, and names every unsuccessful copy.
   */
  flushDrafts(): Promise<UnsavedDraft[]>;
  /** Unsuccessful board and device copies, including pending writes. */
  unsavedDrafts(): UnsavedDraft[];
  /** How long the update waits for `flushDrafts`. */
  saveWithinMs: number;
}

/**
 * Board and device copies must finish before an update ends the page.
 * The deadline reports pending copies without promising device recovery.
 */
async function draftsLeft(client: UpdatingClient): Promise<UnsavedDraft[]> {
  let bound: ReturnType<typeof setTimeout> | undefined;
  const passed = new Promise<UnsavedDraft[]>((resolve) => {
    bound = setTimeout(
      () => resolve(client.unsavedDrafts()),
      client.saveWithinMs,
    );
  });
  try {
    return await Promise.race([
      client.flushDrafts().catch((e: unknown) => {
        console.error("update: the drafts' save failed:", e);
        return draftSaveFailure(client.unsavedDrafts(), e);
      }),
      passed,
    ]);
  } finally {
    clearTimeout(bound);
  }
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
  flushDrafts,
  unsavedDrafts,
  saveWithinMs: SAVE_WITHIN_MS,
};

/** How long an update waits for the notice's paint before going on unseen. */
const PAINT_WITHIN_MS = 250;

/**
 * Resolves once the browser has painted what was rendered before it, or
 * after `PAINT_WITHIN_MS`: a window that is covered, minimised or on another
 * workspace runs no animation frame, and an update nobody is looking at must
 * still go on.
 */
function afterPaint(): Promise<void> {
  return new Promise((resolve) => {
    const unseen = setTimeout(resolve, PAINT_WITHIN_MS);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        clearTimeout(unseen);
        resolve();
      }),
    );
  });
}

type Update = {
  requester: string;
  phase: "updating" | "confirming" | "continuing" | "failed";
  error?: string;
};

/**
 * What the person sees when an update asks to quit Hylla. It is never
 * silent: it names who asked. It covers the window, says the terminals keep
 * running, keeps the layout, the drafts and a recovery copy of every unsaved
 * file, and tells the app it painted. Only a copy that could not be kept
 * holds it, for the person to continue or say not now.
 */
export function UpdatingNotice({
  client = tauriUpdatingClient,
}: {
  client?: UpdatingClient;
}): JSX.Element | null {
  const [update, setUpdate] = useState<Update | null>(null);
  // Apart from `update`, so saying it never restarts the update's own steps.
  const [notSaved, setNotSaved] = useState<UnsavedDraft[]>([]);
  const live = useRef(update);
  live.current = update;

  useEffect(() => {
    let mounted = true;
    const stopUpdating = client.onUpdating((requester) => {
      if (!mounted || live.current !== null) return;
      const next: Update = { requester, phase: "updating" };
      live.current = next;
      setUpdate(next);
      setNotSaved((was) => (was.length === 0 ? was : []));
    });
    const stopCalledOff = client.onCalledOff((why) => {
      if (!mounted || live.current === null) return;
      live.current = null;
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

  useEffect(() => {
    if (update?.phase !== "updating" && update?.phase !== "continuing") return;
    let cancelled = false;
    const current = update;
    void (async () => {
      try {
        await afterPaint();
        if (cancelled || live.current !== current) return;
        if (current.phase === "updating") {
          const [, left] = await Promise.all([
            flushWorkbench({ reportError: "caller" }),
            draftsLeft(client),
          ]);
          if (cancelled || live.current !== current) return;
          if (left.length > 0) {
            // An update must wait for a loss decision, not just a warning paint.
            console.error("update: drafts not saved:", left);
            setNotSaved(left);
            await client.hold(left.length);
            if (cancelled || live.current !== current) return;
            const next: Update = { ...current, phase: "confirming" };
            live.current = next;
            setUpdate(next);
            return;
          }
        }
        await client.shown();
      } catch (e) {
        if (cancelled || live.current !== current) return;
        console.error("the update could not proceed:", e);
        const next: Update = { ...current, phase: "failed", error: String(e) };
        live.current = next;
        setUpdate(next);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [update, client]);

  const decline = () => {
    if (live.current === null) return;
    live.current = null;
    setUpdate(null);
    client.decline().catch((e) => {
      console.error("the update was not told not now:", e);
      toast.error("Hylla could not call off the update", {
        description: String(e),
      });
    });
  };

  if (update === null) return null;
  const askedBy = `Asked by ${update.requester}.`;
  if (update.phase === "failed") {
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
          <p role="alert">The update could not proceed. {update.error}</p>
          <p className="text-muted-foreground">Your terminals keep running.</p>
        </div>
        <div className="mt-3 flex justify-end gap-2">
          <Button
            type="button"
            onClick={() => {
              if (live.current?.phase !== "failed") return;
              const next: Update = {
                requester: update.requester,
                phase: "updating",
              };
              live.current = next;
              setUpdate(next);
            }}
          >
            Retry
          </Button>
          <Button type="button" variant="outline" onClick={decline}>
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
      <div className="flex max-h-[calc(100dvh-2rem)] w-[min(24rem,calc(100%-2rem))] min-w-0 flex-col rounded-md border border-border bg-card px-6 py-5 text-card-foreground shadow-lg">
        <div role="status" aria-live="assertive" className="shrink-0">
          <p className="text-section font-bold">Updating Hylla…</p>
          <p className="mt-2 text-body text-muted-foreground">{askedBy}</p>
          <p className="text-body text-muted-foreground">
            Your terminals keep running.
          </p>
          <p className="text-body text-muted-foreground">
            Hylla opens again when the update is in.
          </p>
        </div>
        {notSaved.length > 0 && (
          // A why can carry a file path with no space in it: it breaks
          // anywhere, so it never runs under the buttons. A long list scrolls
          // in its own box, so Continue and Not now stay on screen; the box
          // takes focus, so a keyboard can scroll it too.
          <div
            role="alert"
            data-testid="update-drafts-not-saved"
            // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
            tabIndex={0}
            className="mt-3 flex min-h-0 min-w-0 flex-col gap-2 overflow-y-auto rounded-md text-body outline-none [overflow-wrap:anywhere] focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
          >
            <p>Not saved:</p>
            <ul className="flex list-disc flex-col gap-2 pl-5">
              {notSaved.map((d) => (
                <li key={d.id}>
                  <span className="block font-bold">{d.what}.</span>{" "}
                  <span className="block">{d.why}</span>
                </li>
              ))}
            </ul>
            <p>
              These words may be lost if you continue. Choose Not now to stay
              here and copy them before updating.
            </p>
          </div>
        )}
        <div className="mt-3 flex shrink-0 flex-wrap justify-end gap-2">
          {update.phase === "confirming" && (
            <Button
              type="button"
              onClick={() => {
                if (live.current !== update) return;
                const next: Update = { ...update, phase: "continuing" };
                live.current = next;
                setUpdate(next);
              }}
            >
              Continue
            </Button>
          )}
          <Button type="button" variant="outline" onClick={decline}>
            Not now
          </Button>
        </div>
      </div>
    </div>
  );
}
