import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useState } from "react";
import { LinkDot } from "./LinkDot";

/** `REMOTE_FAULT_EVENT` in `src-tauri/src/lib.rs`. */
export const REMOTE_FAULT_EVENT = "hylla:remote-terminal-fault";

export interface PhoneLinkFaultClient {
  /** The fault standing now, or `null`. */
  fault(): Promise<string | null>;
  /** Every change of fault; `null` once it clears. */
  onFault(listener: (fault: string | null) => void): Promise<() => void>;
}

export const tauriPhoneLinkFaultClient: PhoneLinkFaultClient = {
  fault: () => invoke<string | null>("remote_link_fault"),
  onFault: (listener) =>
    listen<string | null>(REMOTE_FAULT_EVENT, (event) =>
      listener(event.payload),
    ),
};

/**
 * A broken phone link, shown where it is seen without opening settings. The
 * launch's own fault is read on mount: it was announced before this mounted.
 * Absent while the link is fine.
 */
export function PhoneLinkFault({
  client = tauriPhoneLinkFaultClient,
  onOpenSettings,
}: {
  client?: PhoneLinkFaultClient;
  onOpenSettings: () => void;
}): JSX.Element | null {
  const [fault, setFault] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    // A host with no runtime behind the command answers nothing: no fault.
    client.fault().then(
      (now) => live && setFault(typeof now === "string" ? now : null),
      () => {},
    );
    const stop = client.onFault((next) => {
      if (live) setFault(next);
    });
    return () => {
      live = false;
      stop.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [client]);

  if (fault === null) return null;
  return (
    <span
      data-tone="error"
      data-testid="phone-link-fault"
      className="flex shrink-0 items-center"
    >
      {/* The dot shows a short label; a screen reader is owed the whole
          fault, and its fix, when it appears. */}
      <span role="alert" className="sr-only">
        {fault}
      </span>
      <LinkDot
        tone="fault"
        label="Phone link error"
        detail={[fault]}
        actions={[{ label: "Open settings", onClick: onOpenSettings }]}
      />
    </span>
  );
}
