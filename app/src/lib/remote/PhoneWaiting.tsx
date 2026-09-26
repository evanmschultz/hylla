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

export const tauriPhoneWaitingClient: PhoneWaitingClient = {
  waiting: async () => (await invoke<unknown[]>("remote_pair_requests")).length,
  onChange: (listener) =>
    listen<unknown[]>(REMOTE_PAIR_REQUESTS_EVENT, (event) =>
      listener(event.payload.length),
    ),
};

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

  useEffect(() => {
    let live = true;
    // A host with no runtime behind the command answers nothing: none waiting.
    client.waiting().then(
      (now) => live && setCount(now),
      () => {},
    );
    const stop = client.onChange((next) => {
      if (live) setCount(next);
    });
    return () => {
      live = false;
      stop.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [client]);

  if (count === 0) return null;
  return (
    <button
      type="button"
      data-testid="phone-waiting"
      onClick={onOpen}
      className="inline-flex shrink-0 items-center gap-1.5 rounded-full px-1.5 py-0.5 text-[10px] font-medium text-amber-700 hover:bg-muted/60 dark:text-amber-400"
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
