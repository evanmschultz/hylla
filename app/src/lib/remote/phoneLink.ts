/**
 * Who is on the phone link and whether the desktop is holding it. Enrolment
 * says who MAY connect and never who IS connected, so both apps read this and
 * not the paired list.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";

/** `REMOTE_CONNECTIONS_EVENT` in `src-tauri/src/lib.rs`. */
export const REMOTE_CONNECTIONS_EVENT = "hylla:remote-connections";
/** `REMOTE_PAUSED_EVENT` in `src-tauri/src/lib.rs`. */
export const REMOTE_PAUSED_EVENT = "hylla:remote-paused";

/** Where the Pairing switch stands: listening, off, or on but not listening. */
export type PairingStatus = "on" | "off" | "failed";

/** `LiveConnection` in `src-tauri/src/modules/remote/presence.rs`. */
export interface LiveConnection {
  connection: number;
  /** The enrolled device's id, which is what a paired row is matched on. */
  deviceId: string;
  label: string;
}

export interface PhoneLinkClient {
  connections(): Promise<LiveConnection[]>;
  onConnections(
    listener: (live: LiveConnection[]) => void,
  ): Promise<() => void>;
  /** Whether the desktop is holding every phone off right now. */
  paused(): Promise<boolean>;
  /**
   * Every hold that lands, wherever it was pressed. The desktop shows this dot
   * in more than one place, and a dot that read `paused` once at mount goes on
   * claiming phones can reach the machine after another surface held them off.
   */
  onPaused(listener: (paused: boolean) => void): Promise<() => void>;
  /** Answers the state that landed, which a server that is off never does. */
  setPaused(paused: boolean): Promise<boolean>;
}

export const tauriPhoneLinkClient: PhoneLinkClient = {
  connections: () => invoke<LiveConnection[]>("remote_connections"),
  onConnections: (listener) =>
    listen<LiveConnection[]>(REMOTE_CONNECTIONS_EVENT, (event) =>
      listener(event.payload),
    ),
  paused: () => invoke<boolean>("remote_paused"),
  onPaused: (listener) =>
    listen<boolean>(REMOTE_PAUSED_EVENT, (event) => listener(event.payload)),
  setPaused: (paused) => invoke<boolean>("remote_set_paused", { paused }),
};

export interface PhoneLink {
  live: LiveConnection[];
  paused: boolean;
  hold(paused: boolean): void;
  /** The last refusal, so a hold that did not land is never shown as one. */
  error: string | null;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * A host with no Tauri runtime behind the command answers nothing rather than
 * refusing, so the answer is read for its shape and never trusted for its type.
 * Nothing on the link is the truth there, and an indicator that throws takes
 * the whole shell down with it.
 */
function onLink(answer: unknown): LiveConnection[] {
  return Array.isArray(answer) ? (answer as LiveConnection[]) : [];
}

export function usePhoneLink(client: PhoneLinkClient): PhoneLink {
  const [live, setLive] = useState<LiveConnection[]>([]);
  const [paused, setPaused] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let watching = true;
    client.connections().then(
      (now) => watching && setLive(onLink(now)),
      () => {},
    );
    client.paused().then(
      (now) => watching && setPaused(now === true),
      () => {},
    );
    const stops = [
      client.onConnections((now) => {
        if (watching) setLive(onLink(now));
      }),
      client.onPaused((now) => {
        if (watching) setPaused(now === true);
      }),
    ];
    return () => {
      watching = false;
      for (const stopping of stops) {
        stopping.then(
          (stop) => stop(),
          () => {},
        );
      }
    };
  }, [client]);

  const hold = useCallback(
    (next: boolean) => {
      setError(null);
      client.setPaused(next).then(
        (landed) => setPaused(landed === true),
        (e: unknown) => setError(message(e)),
      );
    },
    [client],
  );

  return { live, paused, hold, error };
}
