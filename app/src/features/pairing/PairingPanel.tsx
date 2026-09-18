import { Button } from "@/components/ui/button";
import { SectionHeader } from "@/settings/components/SectionHeader";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useState } from "react";

/** `REMOTE_FAULT_EVENT` in `src-tauri/src/lib.rs`. */
const REMOTE_FAULT_EVENT = "hylla:remote-terminal-fault";

/** `PairingView` in `src-tauri/src/lib.rs`. */
export type PairingView =
  | {
      state: "on";
      /** `http://host:port/#t=<64 hex>`, the shape `parsePairingLink` reads. */
      link: string;
      expiresAtUnix: number;
    }
  | {
      /** Nothing declares a bind: a state to explain, not a fault. */
      state: "off";
      settingsFile: string;
      key: string;
      envVar: string;
    };

/** A fault the backend's expiry watcher saw, or `null` once it cleared. */
export type FaultListener = (fault: string | null) => void;

export interface PairingClient {
  show(): Promise<PairingView>;
  revoke(): Promise<PairingView>;
  onFault(listener: FaultListener): Promise<() => void>;
}

const tauriPairingClient: PairingClient = {
  show: () => invoke<PairingView>("remote_pairing_show"),
  revoke: () => invoke<PairingView>("remote_pairing_revoke"),
  onFault: (listener) =>
    listen<string | null>(REMOTE_FAULT_EVENT, (event) =>
      listener(event.payload),
    ),
};

type State =
  | { kind: "loading" }
  | { kind: "ready"; view: PairingView }
  | { kind: "error"; message: string };

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function PairingPanel({
  client = tauriPairingClient,
}: {
  client?: PairingClient;
}): JSX.Element {
  const [state, setState] = useState<State>({ kind: "loading" });
  const [revoking, setRevoking] = useState(false);

  useEffect(() => {
    let live = true;
    const show = () =>
      client.show().then(
        (view) => live && setState({ kind: "ready", view }),
        (e) => live && setState({ kind: "error", message: message(e) }),
      );
    void show();
    // The watcher reports only changes, so a cleared fault re-reads the code
    // the recovery minted rather than restoring a stale one.
    const unlisten = client.onFault((fault) => {
      if (!live) return;
      if (fault === null) void show();
      else setState({ kind: "error", message: fault });
    });
    return () => {
      live = false;
      void unlisten.then((stop) => stop());
    };
  }, [client]);

  const revoke = async () => {
    setRevoking(true);
    try {
      setState({ kind: "ready", view: await client.revoke() });
    } catch (e) {
      setState({ kind: "error", message: message(e) });
    } finally {
      setRevoking(false);
    }
  };

  return (
    <div className="flex flex-col gap-5">
      <SectionHeader
        title="Pair a phone"
        description="Paste this code into the phone app to reach this desktop's terminals."
      />
      <p
        data-testid="pairing-insecure"
        className="rounded-md border border-destructive/50 bg-destructive/10 px-3 py-2 text-[12px] text-destructive"
      >
        <strong>INSECURE</strong>: plaintext LAN link. Anyone on this network
        who can see the traffic can read and type into the terminal.
      </p>
      {state.kind === "loading" && (
        <div role="status" className="text-sm text-muted-foreground">
          Loading pairing code…
        </div>
      )}
      {state.kind === "error" && (
        <div
          role="alert"
          data-tone="error"
          className="text-[12px] text-destructive"
        >
          {state.message}
        </div>
      )}
      {state.kind === "ready" && state.view.state === "off" && (
        <div
          role="status"
          data-testid="pairing-off"
          className="flex flex-col gap-2 text-[12px] text-muted-foreground"
        >
          <span>
            The remote terminal is off: nothing declares{" "}
            <code className="font-mono">{state.view.key}</code>.
          </span>
          <span>
            Declare it in{" "}
            <code
              data-testid="pairing-settings-file"
              className="select-text break-all font-mono"
            >
              {state.view.settingsFile}
            </code>{" "}
            (or as <code className="font-mono">{state.view.envVar}</code> in the
            launch environment), then relaunch Hylla.
          </span>
        </div>
      )}
      {state.kind === "ready" && state.view.state === "on" && (
        <div className="flex flex-col gap-2">
          <code
            data-testid="pairing-code"
            className="select-text break-all rounded-md bg-muted px-3 py-2 font-mono text-[12px]"
          >
            {state.view.link}
          </code>
          <span className="text-[11px] text-muted-foreground">
            Expires {new Date(state.view.expiresAtUnix * 1000).toLocaleString()}
          </span>
        </div>
      )}
      <div>
        <Button
          variant="destructive"
          size="sm"
          disabled={
            revoking ||
            state.kind === "loading" ||
            (state.kind === "ready" && state.view.state === "off")
          }
          onClick={() => void revoke()}
        >
          Revoke
        </Button>
      </div>
    </div>
  );
}
