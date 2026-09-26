import { Button } from "@/components/ui/button";
import { LinkDot } from "@/lib/remote/LinkDot";
import { PhoneLinkDot } from "@/lib/remote/PhoneLinkDot";
import { REMOTE_FAULT_EVENT } from "@/lib/remote/PhoneLinkFault";
import {
  type PairingStatus,
  type PhoneLinkClient,
  tauriPhoneLinkClient,
  usePhoneLink,
} from "@/lib/remote/phoneLink";
import { SectionHeader } from "@/settings/components/SectionHeader";
import {
  type PhoneLinkSettingsClient,
  PhoneLinkSettingsForm,
  ProblemDetails,
  problemHeadline,
  tauriPhoneLinkSettingsClient,
} from "./PhoneLinkSettings";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useState } from "react";

/** `FaultKind::name` in `src-tauri/src/modules/remote/pairing.rs`. */
export type FaultKind = "wrongKey" | "desktopPaused";

/** `FaultView` in `src-tauri/src/lib.rs`; `atUnix` is unix seconds. */
export interface LastFault {
  kind: FaultKind;
  atUnix: number;
}

/** What is still true, then the one act that clears it. */
interface Reason {
  what: string;
  fix: string;
}

/**
 * Two short lines per reason. The backend sends a kind and never prose, so the
 * wording lives here, next to the screen it is read on.
 */
const FAULT: Record<FaultKind, Reason> = {
  wrongKey: {
    what: "Couldn't prove it was this phone.",
    fix: "Pair it again with the pairing link.",
  },
  desktopPaused: {
    what: "You had phones held off.",
    fix: "Open Hylla on the phone to reconnect.",
  },
};

/**
 * A hold still ON makes `desktopPaused`'s past tense false and its advice
 * useless: the desktop goes on refusing whatever the phone does. That is the
 * state this row is read in most often, so it gets its own wording.
 */
const HELD_OFF_NOW: Reason = {
  what: "Phones are held off right now.",
  fix: "Choose Resume to let this phone back on.",
};

/** `DeviceView` in `src-tauri/src/lib.rs`; both instants are unix seconds. */
export interface PairedDevice {
  id: string;
  label: string;
  enrolledAt: number;
  expiresAt: number;
  /** The fingerprint the phone shows for its own key. */
  fingerprint: string;
  /** Why its last attempt did not land; absent once it connects. */
  lastFault?: LastFault | null;
}

/** `AutoRevokedView` in `src-tauri/src/lib.rs`. */
export interface AutoRevoked {
  label: string;
  fingerprint: string;
  /** Failed authentications that reached the declared limit. */
  failures: number;
}

/** `PairingView` in `src-tauri/src/lib.rs`. */
export type PairingView =
  | {
      state: "on";
      /** The v2 link holding the one-time offer, the shape the phone pairs from. */
      link: string;
      /** `link` as a QR code, SVG markup. */
      qrSvg: string;
      expiresAtUnix: number;
      /** The desktop key's fingerprint, which a paired phone shows for it. */
      fingerprint: string;
      devices: PairedDevice[];
      /** Phones the desktop unpaired by itself. Empty is the ordinary case. */
      autoRevoked: AutoRevoked[];
    }
  | {
      /** The link is off in settings: a state, not a fault. */
      state: "off";
    };

export type { LiveConnection } from "@/lib/remote/phoneLink";

/** A fault the backend's expiry watcher saw, or `null` once it cleared. */
export type FaultListener = (fault: string | null) => void;

export interface PairingClient extends PhoneLinkClient {
  show(): Promise<PairingView>;
  /** Unpairs one phone; every other phone and the desktop key stay. */
  revokeDevice(id: string): Promise<PairingView>;
  /** A new desktop key: every phone must pair again. */
  rotate(): Promise<PairingView>;
  onFault(listener: FaultListener): Promise<() => void>;
}

const tauriPairingClient: PairingClient = {
  ...tauriPhoneLinkClient,
  show: () => invoke<PairingView>("remote_pairing_show"),
  revokeDevice: (id) => invoke<PairingView>("remote_device_revoke", { id }),
  rotate: () => invoke<PairingView>("remote_link_rotate"),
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

function when(unix: number): string {
  return new Date(unix * 1000).toLocaleString();
}

/** Beside the phone it belongs to, never once for the link: a reason on the
 * wrong row answers a question nobody asked about that phone. */
function DeviceFault({
  fault,
  paused,
}: {
  fault: LastFault;
  paused: boolean;
}): JSX.Element {
  const { what, fix } =
    paused && fault.kind === "desktopPaused" ? HELD_OFF_NOW : FAULT[fault.kind];
  return (
    <span
      role="alert"
      data-tone="error"
      data-testid="pairing-device-fault"
      className="mt-1 flex flex-col text-[12px] text-destructive"
    >
      <span>{what}</span>
      <span>{fix}</span>
      <span className="text-[11px] text-muted-foreground">
        Last tried {when(fault.atUnix)}
      </span>
    </span>
  );
}

export function PairingPanel({
  client = tauriPairingClient,
  settingsClient = tauriPhoneLinkSettingsClient,
}: {
  client?: PairingClient;
  settingsClient?: PhoneLinkSettingsClient;
}): JSX.Element {
  const [state, setState] = useState<State>({ kind: "loading" });
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  /** Kept apart from `state` so a failed action leaves the list to retry from. */
  const [actionError, setActionError] = useState<string | null>(null);
  /** Keyed by link so a fresh offer starts hidden again: the QR is the secret, readable from across a room. */
  const [revealedLink, setRevealedLink] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  /** Already shown under the switch; repeating it lower down is noise. */
  const [switchProblem, setSwitchProblem] = useState<string | null>(null);
  /** `null` until the row is read, so the dot never guesses. */
  const [pairing, setPairing] = useState<PairingStatus | null>(null);
  // Holding the link is the indicator's; this list only marks who is on it,
  // and reads the hold so a stale reason cannot claim a phone may reconnect.
  const { live, paused } = usePhoneLink(client);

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
      // A fault or its clearing can start or stop the listener.
      setRefresh((n) => n + 1);
      if (fault === null) void show();
      else setState({ kind: "error", message: fault });
    });
    return () => {
      live = false;
      void unlisten.then((stop) => stop());
    };
  }, [client]);

  const perform = async (run: () => Promise<PairingView>) => {
    setBusy(true);
    setActionError(null);
    try {
      setState({ kind: "ready", view: await run() });
    } catch (e) {
      setActionError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const reshow = () =>
    client.show().then(
      (view) => setState({ kind: "ready", view }),
      (e) => setState({ kind: "error", message: message(e) }),
    );

  const rotate = async () => {
    setConfirming(false);
    await perform(() => client.rotate());
  };

  const off = state.kind === "ready" && state.view.state === "off";
  const offerLink =
    state.kind === "ready" && state.view.state === "on"
      ? state.view.link
      : null;

  return (
    <div className="flex flex-col gap-5">
      <div className="flex items-start justify-between gap-3">
        <SectionHeader
          title="Pairing"
          description="Use this computer's terminals from your phone."
        />
        {pairing !== null && (
          <PhoneLinkDot client={client} always pairing={pairing} />
        )}
      </div>
      <PhoneLinkSettingsForm
        client={settingsClient}
        onSaved={() => {
          // A saved row supersedes whatever the last action failed on.
          setActionError(null);
          void reshow();
        }}
        refresh={refresh}
        onProblem={setSwitchProblem}
        onStatus={setPairing}
      />
      {state.kind === "loading" && (
        <div role="status" className="text-sm text-muted-foreground">
          Loading pairing code…
        </div>
      )}
      {state.kind === "error" && state.message !== switchProblem && (
        <div className="flex flex-col gap-1">
          <div
            role="alert"
            data-tone="error"
            className="text-[12px] text-destructive"
          >
            {problemHeadline(state.message)}
          </div>
          <ProblemDetails problem={state.message} />
        </div>
      )}
      {actionError !== null && actionError !== switchProblem && (
        <div className="flex flex-col gap-1">
          <div
            role="alert"
            data-tone="error"
            className="text-[12px] text-destructive"
          >
            {problemHeadline(actionError)}
          </div>
          <ProblemDetails problem={actionError} />
        </div>
      )}
      {state.kind === "ready" && state.view.state === "off" && (
        <div
          role="status"
          data-testid="pairing-off"
          className="text-[12px] text-muted-foreground"
        >
          Turn Pairing on to get a pairing code.
        </div>
      )}
      {state.kind === "ready" &&
        state.view.state === "on" &&
        state.view.autoRevoked.map((gone) => (
          <div
            key={gone.fingerprint}
            role="status"
            data-testid="pairing-auto-revoked"
            className="flex flex-col gap-1 rounded-md border border-destructive/50 px-3 py-2 text-[12px]"
          >
            <span className="font-medium">Hylla unpaired {gone.label}.</span>
            <span>
              Something failed {gone.failures} times to prove it was that phone.
            </span>
            <span>Pair it again with the code below.</span>
            <details className="text-[11px] text-muted-foreground">
              <summary className="cursor-pointer">Details</summary>
              <code
                data-testid="pairing-auto-revoked-fingerprint"
                className="select-text break-all font-mono"
              >
                {gone.fingerprint}
              </code>
            </details>
          </div>
        ))}
      {state.kind === "ready" && state.view.state === "on" && (
        <>
          <div className="flex flex-col gap-2">
            <code
              data-testid="pairing-code"
              className="select-text break-all rounded-md bg-muted px-3 py-2 font-mono text-[12px]"
            >
              {state.view.link}
            </code>
            <span className="text-[11px] text-muted-foreground">
              One phone can pair with this link. Expires{" "}
              {when(state.view.expiresAtUnix)}
            </span>
            <div
              data-testid="pairing-qr-block"
              className="flex flex-col items-start gap-2"
            >
              {revealedLink === state.view.link ? (
                <>
                  <img
                    src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(state.view.qrSvg)}`}
                    alt="QR code of the pairing link"
                    className="size-48 rounded-md bg-white p-2"
                  />
                  <span className="text-[11px] text-muted-foreground">
                    Scan with the Hylla app, not the Camera app
                  </span>
                </>
              ) : (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => setRevealedLink(offerLink)}
                >
                  Show QR code
                </Button>
              )}
              <span className="text-[11px] text-muted-foreground">
                This desktop:{" "}
                <code
                  data-testid="pairing-fingerprint"
                  className="select-text font-mono"
                >
                  {state.view.fingerprint}
                </code>
              </span>
            </div>
          </div>
          <div className="flex flex-col gap-2">
            <h3 className="text-[12px] font-medium">Paired phones</h3>
            {state.view.devices.length === 0 ? (
              <span
                data-testid="pairing-no-devices"
                className="text-[12px] text-muted-foreground"
              >
                No phone is paired.
              </span>
            ) : (
              <ul className="flex flex-col gap-2">
                {state.view.devices.map((device) => (
                  <li
                    key={device.id}
                    data-testid="pairing-device"
                    className="flex items-center justify-between gap-3 rounded-md border px-3 py-2"
                  >
                    <div className="flex min-w-0 flex-col text-[12px]">
                      <span className="flex items-center gap-2">
                        <span
                          data-testid="pairing-device-label"
                          className="font-medium"
                        >
                          {device.label}
                        </span>
                        {live.some((c) => c.deviceId === device.id) ? (
                          <span data-testid="pairing-device-live">
                            <LinkDot
                              tone="live"
                              label="Connected"
                              detail={[
                                `${device.label} is on the link now`,
                                device.fingerprint,
                              ]}
                              actions={[
                                {
                                  label: "Revoke",
                                  destructive: true,
                                  onClick: () =>
                                    void perform(() =>
                                      client.revokeDevice(device.id),
                                    ),
                                },
                              ]}
                            />
                          </span>
                        ) : null}
                      </span>
                      <code
                        data-testid="pairing-device-fingerprint"
                        className="select-text break-all font-mono text-[11px] text-muted-foreground"
                      >
                        {device.fingerprint}
                      </code>
                      <span className="text-[11px] text-muted-foreground">
                        Paired {when(device.enrolledAt)}; expires{" "}
                        {when(device.expiresAt)}
                      </span>
                      {device.lastFault ? (
                        <DeviceFault fault={device.lastFault} paused={paused} />
                      ) : null}
                    </div>
                    <Button
                      variant="outline"
                      size="sm"
                      aria-label={`Revoke ${device.label}`}
                      disabled={busy}
                      onClick={() =>
                        void perform(() => client.revokeDevice(device.id))
                      }
                    >
                      Revoke
                    </Button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}
      <div className="flex flex-col gap-2">
        {confirming ? (
          <div
            data-testid="pairing-rotate-confirm"
            className="flex flex-col gap-2 rounded-md border border-destructive/50 px-3 py-2 text-[12px]"
          >
            <span>
              Rotating the key unpairs every paired phone and ends their
              sessions. Each phone must pair again from a new link.
            </span>
            <div className="flex gap-2">
              <Button
                variant="destructive"
                size="sm"
                disabled={busy}
                onClick={() => void rotate()}
              >
                Rotate key
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => setConfirming(false)}
              >
                Cancel
              </Button>
            </div>
          </div>
        ) : (
          <div>
            <Button
              variant="destructive"
              size="sm"
              disabled={busy || state.kind === "loading" || off}
              onClick={() => setConfirming(true)}
            >
              Rotate key (unpair every phone)
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
