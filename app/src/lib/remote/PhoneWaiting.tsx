import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useState } from "react";

/** `REMOTE_PAIR_REQUESTS_EVENT` in `src-tauri/src/lib.rs`. */
export const REMOTE_PAIR_REQUESTS_EVENT = "hylla:remote-pair-requests";

export interface PhoneWaitingClient {
  /** How many phones wait for Allow or Deny now. */
  waiting(): Promise<number>;
  /** Every change, with the new count. */
  onChange(listener: (count: number) => void): Promise<() => void>;
}

/** A host with no runtime behind the command answers nothing: none waiting.
 * A refusal is not nothing, and is shown. */
function count(answer: unknown): number {
  return Array.isArray(answer) ? answer.length : 0;
}

export const tauriPhoneWaitingClient: PhoneWaitingClient = {
  waiting: async () => count(await invoke<unknown>("remote_pair_requests")),
  onChange: (listener) =>
    listen<unknown>(REMOTE_PAIR_REQUESTS_EVENT, (event) =>
      listener(count(event.payload)),
    ),
};

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * A phone that scanned the code waits on an answer only the Pairing page can
 * give. An owner who closed Settings after Copy link would otherwise never
 * learn it is waiting. Absent while nothing waits.
 */
export function PhoneWaiting({
  client = tauriPhoneWaitingClient,
  onOpen,
}: {
  client?: PhoneWaitingClient;
  onOpen: () => void;
}): JSX.Element | null {
  const [count, setCount] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    /** An event is newer than the first read, whichever lands last. */
    let heard = false;
    client.waiting().then(
      (now) => {
        if (live && !heard) setCount(now);
      },
      (e: unknown) => {
        if (live && !heard) setError(message(e));
      },
    );
    const stop = client.onChange((next) => {
      if (!live) return;
      heard = true;
      setError(null);
      setCount(next);
    });
    stop.catch((e: unknown) => {
      if (live) setError(message(e));
    });
    return () => {
      live = false;
      stop.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [client]);

  if (error !== null) {
    return (
      <button
        type="button"
        data-testid="phone-waiting-error"
        data-tone="error"
        title={error}
        onClick={onOpen}
        className="inline-flex shrink-0 items-center gap-1.5 rounded-full px-1.5 py-0.5 text-[0.625rem] font-medium text-destructive hover:bg-muted/60"
      >
        <span
          aria-hidden="true"
          className="size-1.5 shrink-0 rounded-full bg-destructive"
        />
        <span role="alert">Can't check for waiting phones</span>
      </button>
    );
  }
  if (count === 0) return null;
  return (
    <button
      type="button"
      data-testid="phone-waiting"
      onClick={onOpen}
      className="inline-flex shrink-0 items-center gap-1.5 rounded-full px-1.5 py-0.5 text-[0.625rem] font-medium text-amber-700 hover:bg-muted/60 dark:text-amber-400"
    >
      <span
        aria-hidden="true"
        className="size-1.5 shrink-0 rounded-full bg-amber-500"
      />
      <span role="status">
        {count === 1 ? "Phone waiting" : `${count} phones waiting`} — open
        Pairing
      </span>
    </button>
  );
}
