import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { LinkDot } from "@/lib/remote/LinkDot";
import { PhoneLinkDot } from "@/lib/remote/PhoneLinkDot";
import { REMOTE_FAULT_EVENT } from "@/lib/remote/PhoneLinkFault";
import { REMOTE_PAIR_REQUESTS_EVENT } from "@/lib/remote/PhoneWaiting";
import {
  type PairingStatus,
  type PhoneLinkClient,
  tauriPhoneLinkClient,
  usePhoneLink,
} from "@/lib/remote/phoneLink";
import { SectionHeader } from "@/settings/components/SectionHeader";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type JSX, useEffect, useId, useRef, useState } from "react";
import {
  type NetworkCheckClient,
  NetworkCheckSetting,
  tauriNetworkCheckClient,
} from "./NetworkCheck";
import {
  type PhoneLinkSettingsClient,
  PhoneLinkSettingsForm,
  ProblemDetails,
  problemHeadline,
  tauriPhoneLinkSettingsClient,
} from "./PhoneLinkSettings";
import { PhoneScopeAsk, startsNothing } from "./PhoneScope";
import {
  CHOICES,
  choiceOf,
  type PhoneLinkRoutes,
  type Route,
  RouteChoice,
  type RoutesClient,
  type RoutesView,
  tauriRoutesClient,
} from "./RouteChoice";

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
    what: "Couldn't prove it was this device.",
    fix: "Pair it again: scan the code.",
  },
  desktopPaused: {
    what: "You had devices held off.",
    fix: "It reconnects by itself once Hylla is open on it.",
  },
};

/**
 * A hold still ON makes `desktopPaused`'s past tense false and its advice
 * useless: the desktop goes on refusing whatever the phone does. That is the
 * state this row is read in most often, so it gets its own wording.
 */
const HELD_OFF_NOW: Reason = {
  what: "Devices are held off right now.",
  fix: "Choose Resume to let this device back on.",
};

/** `DeviceView` in `src-tauri/src/lib.rs`; both instants are unix seconds. */
export interface PairedDevice {
  hasResumed?: boolean | null;
  id: string;
  label: string;
  enrolledAt: number;
  expiresAt: number;
  /** The fingerprint the phone shows for its own key. */
  fingerprint: string;
  /** Why its last attempt did not land; absent once it connects. */
  lastFault?: LastFault | null;
  /** The networks it reaches this computer on, preferred first. */
  routes?: Route[];
}

/** `AutoRevokedView` in `src-tauri/src/lib.rs`. */
export interface AutoRevoked {
  label: string;
  fingerprint: string;
  /** Failed authentications that reached the declared limit. */
  failures: number;
}

/** `PairRequest` in `src-tauri/src/modules/remote/requests.rs`. */
export interface PairRequest {
  id: string;
  /** The name the phone gave itself. Anyone can send any name. */
  label: string;
  fingerprint: string;
  /** What that phone's screen shows while it waits. */
  code: string;
}

export { REMOTE_PAIR_REQUESTS_EVENT };

/** `PairingView` in `src-tauri/src/lib.rs`. */
export type PairingView =
  | {
      state: "on";
      /** The v2 link holding the one-time offer, the shape the phone pairs from. */
      link: string;
      /** `link` as a QR code, SVG markup. */
      qrSvg: string;
      camera: { kind: "ready"; svg: string } | { kind: "address" | "tooLong" };
      expiresAtUnix: number;
      /** The desktop key's fingerprint, which a paired phone shows for it. */
      fingerprint: string;
      devices: PairedDevice[];
      /** Phones the desktop unpaired by itself. Empty is the ordinary case. */
      autoRevoked: AutoRevoked[];
      /** Phones that scanned the code and wait for Allow or Deny. */
      requests: PairRequest[];
      /**
       * Why the record of removed devices failed, headline first; `null`
       * while it reads and saves.
       */
      removedProblem: string | null;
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
  /** Allow or Deny a phone that scanned the code. */
  decide(id: string, allow: boolean): Promise<PairingView>;
  onFault(listener: FaultListener): Promise<() => void>;
  /** Fires when a phone starts or stops waiting. */
  onRequests(listener: () => void): Promise<() => void>;
  /** This panel is mounted, or gone: while it is on screen a scan is asked
   * about here and nowhere else. */
  showing(shown: boolean): Promise<void>;
  /** The code is on screen here, or not: the computer listens on the next
   * pairing's networks only while some window shows it. */
  offering(shown: boolean): Promise<void>;
}

const tauriPairingClient: PairingClient = {
  ...tauriPhoneLinkClient,
  show: () => invoke<PairingView>("remote_pairing_show"),
  revokeDevice: (id) => invoke<PairingView>("remote_device_revoke", { id }),
  rotate: () => invoke<PairingView>("remote_link_rotate"),
  decide: (id, allow) =>
    invoke<PairingView>("remote_pairing_decide", { id, allow }),
  onFault: (listener) =>
    listen<string | null>(REMOTE_FAULT_EVENT, (event) =>
      listener(event.payload),
    ),
  onRequests: (listener) =>
    listen<PairRequest[]>(REMOTE_PAIR_REQUESTS_EVENT, () => listener()),
  showing: (shown) => invoke("remote_pairing_panel", { shown }),
  offering: (shown) => invoke("remote_pairing_offering", { shown }),
};

/** Puts the link on the clipboard without ever drawing it on screen. */
export type CopyText = (text: string) => Promise<void>;

const copyToClipboard: CopyText = (text) => navigator.clipboard.writeText(text);

type State =
  | { kind: "loading" }
  | { kind: "ready"; view: PairingView }
  | { kind: "error"; message: string };

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A refused save arrives as `{ errors: string[] }` (`SaveRefused`). */
function refusalText(e: unknown): string {
  if (
    typeof e === "object" &&
    e !== null &&
    Array.isArray((e as { errors?: unknown }).errors)
  ) {
    return (e as { errors: unknown[] }).errors.map(String).join("\n");
  }
  return message(e);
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
      className="mt-1 flex flex-col text-body text-destructive"
    >
      <span>{what}</span>
      <span>{fix}</span>
      <span className="text-small text-muted-foreground">
        Last tried {when(fault.atUnix)}
      </span>
    </span>
  );
}

function Problem({ text }: { text: string }): JSX.Element {
  return (
    <div className="flex flex-col gap-1">
      <div
        role="alert"
        data-tone="error"
        className="text-body text-destructive"
      >
        {problemHeadline(text)}
      </div>
      <ProblemDetails problem={text} />
    </div>
  );
}

/**
 * The code shows at once: scanning it only asks, and nothing pairs until
 * Allow here, so a photo of it is worth nothing.
 */
function ScanCode({
  qrSvg,
  camera,
  onCopy,
  copied,
}: {
  qrSvg: string;
  camera: Extract<PairingView, { state: "on" }>["camera"];
  onCopy: () => void;
  copied: boolean;
}): JSX.Element {
  const group = useId();
  const [useCamera, setUseCamera] = useState(false);
  const showingCamera = camera.kind === "ready" && useCamera;
  useEffect(() => {
    if (camera.kind !== "ready") setUseCamera(false);
  }, [camera.kind]);
  return (
    <div
      data-testid="pairing-qr-block"
      className="flex flex-col items-start gap-3"
    >
      {camera.kind === "ready" ? (
        <fieldset className="flex min-w-0 flex-col gap-1">
          <legend className="text-label">How will you scan the code?</legend>
          {[
            { value: false, label: "Scan in Hylla (including older versions)" },
            { value: true, label: "Scan with Camera (requires updated Hylla)" },
          ].map(({ value, label }) => (
            <label
              key={label}
              className="flex min-h-8 items-center gap-2 text-body"
            >
              <input
                type="radio"
                name={group}
                checked={useCamera === value}
                onChange={() => setUseCamera(value)}
                className="size-5 shrink-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
              />
              {label}
            </label>
          ))}
        </fieldset>
      ) : null}
      <img
        data-testid="pairing-qr"
        src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(showingCamera ? camera.svg : qrSvg)}`}
        alt={
          showingCamera
            ? "Pairing QR code for iPhone or iPad Camera"
            : "Pairing QR code for Hylla’s scanner"
        }
        className="size-56 rounded-lg bg-white p-3"
      />
      <p role="status" data-testid="scan-instructions" className="text-body">
        {camera.kind === "address" &&
          "Camera is unavailable because one or more addresses are outside the supported local and Tailscale networks. "}
        {camera.kind === "tooLong" &&
          "Camera is unavailable. There are too many addresses for a Camera code. "}
        {showingCamera
          ? "On your iPhone or iPad, open Camera, scan the code and tap Open in Hylla. Review the link before you pair."
          : "On your iPhone or iPad, open Hylla and tap Scan QR code."}
      </p>
      <p className="flex flex-wrap items-center gap-x-2 text-body text-muted-foreground">
        <span>No camera?</span>
        <Button
          variant="link"
          size="sm"
          className="h-auto p-0 text-label"
          onClick={onCopy}
        >
          Copy link
        </Button>
        <span role="status" data-testid="pairing-copied">
          {copied ? "Copied. Paste it in Hylla on your iPhone or iPad." : ""}
        </span>
      </p>
    </div>
  );
}

/** Deny's focus ring, drawn on programmatic focus too: the safe answer must be
 * seen to be the one Enter presses. */
export const DENY_FOCUS =
  "focus:border-ring focus:ring-3 focus:ring-ring focus-visible:ring-ring focus:ring-offset-2 focus:ring-offset-background";

/** The one question a scan raises. The question takes the code's place, so
 * the next action is never in doubt. The match code is the check: a name is
 * whatever the phone sent. Deny takes focus, so Enter never allows. */
function Ask({
  request,
  busy,
  first,
  onAnswer,
}: {
  request: PairRequest;
  busy: boolean;
  first: boolean;
  onAnswer: (allow: boolean) => void;
}): JSX.Element {
  const deny = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (first) deny.current?.focus();
  }, [first]);
  return (
    <div
      data-testid="pairing-request"
      className="flex flex-col gap-3 rounded-lg border border-primary/40 p-4"
    >
      {/* A question waiting on the person: bold, at its role's size. */}
      <p className="text-section font-bold">
        Allow “{request.label || "A device"}” to use this computer?
      </p>
      <div className="flex flex-col gap-1">
        <p className="text-body">Allow only if your device shows:</p>
        <p
          data-testid="pairing-request-code"
          className="font-mono text-page tracking-wider"
        >
          {request.code}
        </p>
      </div>
      <div className="flex gap-2">
        <Button size="sm" disabled={busy} onClick={() => onAnswer(true)}>
          Allow
        </Button>
        <Button
          ref={deny}
          size="sm"
          variant="outline"
          className={DENY_FOCUS}
          disabled={busy}
          onClick={() => onAnswer(false)}
        >
          Deny
        </Button>
      </div>
      <Fold
        title="Device fingerprint"
        className="text-small text-muted-foreground"
      >
        <code
          data-testid="pairing-request-fingerprint"
          className="select-text break-all font-mono"
        >
          {request.fingerprint}
        </code>
      </Fold>
    </div>
  );
}

/** A device's networks in a few words, for its row. */
function routesSaid(routes: Route[]): string {
  const choice = CHOICES.find((c) => c.id === choiceOf(routes));
  return choice?.label ?? "Networks set in settings";
}

export function PairingPanel({
  client = tauriPairingClient,
  settingsClient = tauriPhoneLinkSettingsClient,
  routesClient = tauriRoutesClient,
  networkCheckClient = tauriNetworkCheckClient,
  copy = copyToClipboard,
}: {
  client?: PairingClient;
  settingsClient?: PhoneLinkSettingsClient;
  routesClient?: RoutesClient;
  networkCheckClient?: NetworkCheckClient;
  copy?: CopyText;
}): JSX.Element {
  const [state, setState] = useState<State>({ kind: "loading" });
  /** Which networks pairing offers and each device uses; `null` until read. */
  const [routes, setRoutes] = useState<RoutesView | null>(null);
  const [routesError, setRoutesError] = useState<string | null>(null);
  const [routesBusy, setRoutesBusy] = useState(false);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  /** Kept apart from `state` so a failed action leaves the list to retry from. */
  const [actionError, setActionError] = useState<string | null>(null);
  /** The link last copied: a fresh offer is a new link, so "Copied." clears. */
  const [copiedLink, setCopiedLink] = useState<string | null>(null);
  /** With a phone on the link the code waits behind "Pair another phone". */
  const [another, setAnother] = useState(false);
  /** The phone that paired while this panel was open, named until it leaves. */
  const [justPaired, setJustPaired] = useState<PairedDevice | null>(null);
  const [denied, setDenied] = useState(false);
  const [refresh, setRefresh] = useState(0);
  /** The phone just allowed while the row lets it start nothing. */
  const [scopeFor, setScopeFor] = useState<string | null>(null);
  /** Bumped to open the list of what the phone may start. */
  const [showCommands, setShowCommands] = useState(0);
  /** Already shown under the switch; repeating it lower down is noise. */
  const [switchProblem, setSwitchProblem] = useState<string | null>(null);
  /** `null` until the row is read, so the dot never guesses. */
  const [pairing, setPairing] = useState<PairingStatus | null>(null);
  // Holding the link is the indicator's; this list only marks who is on it,
  // and reads the hold so a stale reason cannot claim a phone may reconnect.
  const { live, paused } = usePhoneLink(client);
  /** Every device id seen, so a new one is told apart from a reconnect. */
  const known = useRef<Set<string> | null>(null);

  const confirmed = useRef(new Set<string>());

  const adopt = (view: PairingView) => {
    if (view.state === "on") {
      const seen = known.current;
      const fresh = view.devices.filter(
        (d) => seen !== null && !seen.has(d.id),
      );
      if (fresh.length > 0) {
        setJustPaired(fresh[fresh.length - 1]);
        setAnother(false);
      }
      // A revoke, a rotation or an expiry takes the phone away, and its line with it.
      const ids = new Set(view.devices.map((d) => d.id));
      setJustPaired((was) => (was !== null && !ids.has(was.id) ? null : was));
      confirmed.current = new Set(
        view.devices.filter((d) => d.hasResumed).map((d) => d.id),
      );
      known.current = ids;
      // The next scan is a new question; the last Deny is not news any more.
      if (view.requests.length > 0) setDenied(false);
    } else {
      setJustPaired(null);
    }
    setState({ kind: "ready", view });
  };
  const adoptRef = useRef(adopt);
  adoptRef.current = adopt;

  useEffect(() => {
    let live = true;
    const show = () =>
      client.show().then(
        (view) => live && adoptRef.current(view),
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
    // A phone that scanned is asked about at once, and one that hung up is
    // no longer asked about.
    const unasked = client.onRequests(() => {
      if (live) void show();
    });
    return () => {
      live = false;
      void unlisten.then((stop) => stop());
      void unasked.then((stop) => stop());
    };
  }, [client]);

  // The main window's dialog would otherwise ask the same question a second
  // time, behind this always-on-top window.
  useEffect(() => {
    let live = true;
    client.showing(true).catch((e: unknown) => {
      if (live) setActionError(message(e));
    });
    return () => {
      live = false;
      client.showing(false).catch((e: unknown) => {
        // Unmounted, so no surface is left to show it in; a window that
        // closed is forgotten by the backend on its own.
        console.error(`Pairing panel could not say it closed: ${message(e)}`);
      });
    };
  }, [client]);

  const reshow = () =>
    client.show().then(
      (view) => adoptRef.current(view),
      (e) => setState({ kind: "error", message: message(e) }),
    );

  // biome-ignore lint/correctness/useExhaustiveDependencies: refresh is the re-read trigger, as for the settings form.
  useEffect(() => {
    let live = true;
    routesClient.show().then(
      (view) => {
        if (!live) return;
        setRoutes(view);
        setRoutesError(null);
      },
      (e) => live && setRoutesError(refusalText(e)),
    );
    return () => {
      live = false;
    };
  }, [routesClient, refresh]);

  /** Saves the whole row; the code then names the networks it now offers. */
  const saveRoutes = async (next: PhoneLinkRoutes) => {
    setRoutesBusy(true);
    setRoutesError(null);
    try {
      setRoutes(await routesClient.save(next));
      void reshow();
    } catch (e) {
      setRoutesError(refusalText(e));
    } finally {
      setRoutesBusy(false);
    }
  };
  const pickNext = (next: Route[]) => {
    if (routes === null) return;
    void saveRoutes({ ...routes.routes, next });
  };
  const pickFor = (id: string, picked: Route[]) => {
    if (routes === null) return;
    void saveRoutes({
      ...routes.routes,
      devices: { ...routes.routes.devices, [id]: picked },
    });
  };

  // A phone that just scanned joins the link before this panel knows it
  // enrolled; its arrival is the cue to read the list and a fresh code.
  const onLink = live.map((c) => c.deviceId).join(",");
  useEffect(() => {
    const seen = known.current;
    if (seen === null || onLink === "") return;
    if (!onLink.split(",").some((id) => !confirmed.current.has(id))) return;
    let live = true;
    client.show().then(
      (view) => live && adoptRef.current(view),
      (e) => live && setState({ kind: "error", message: message(e) }),
    );
    return () => {
      live = false;
    };
  }, [client, onLink]);

  /** `true` once the action landed. */
  const perform = async (run: () => Promise<PairingView>) => {
    setBusy(true);
    setActionError(null);
    setDenied(false);
    try {
      adopt(await run());
      return true;
    } catch (e) {
      setActionError(message(e));
      return false;
    } finally {
      setBusy(false);
    }
  };

  /** A Deny leaves nothing behind to show it worked, so it says so, and the
   * new code it minted is put in front even with a phone paired. */
  const answer = async (id: string, allow: boolean) => {
    const label = asking.find((r) => r.id === id)?.label ?? "";
    const landed = await perform(() => client.decide(id, allow));
    if (landed && !allow) {
      setAnother(true);
      setJustPaired(null);
      setDenied(true);
    }
    if (!landed || !allow) return;
    // Allowed while it may start nothing: asked now, never left silently empty.
    try {
      if (startsNothing(await settingsClient.settings())) setScopeFor(label);
    } catch (e) {
      setActionError(`Couldn't read what the device may start.\n${message(e)}`);
      setScopeFor(label);
    }
  };

  const rotate = async () => {
    setConfirming(false);
    await perform(() => client.rotate());
  };

  const view = state.kind === "ready" ? state.view : null;
  const on = view?.state === "on" ? view : null;
  const phoneOnLink =
    on?.devices.some((d) => live.some((c) => c.deviceId === d.id)) ?? false;
  const asking = on?.requests ?? [];
  // Once a phone is paired or on the link, the next phone is the exception.
  const showCode =
    on !== null && (another || (justPaired === null && !phoneOnLink));

  // The computer opens the next pairing's networks only while the code is on
  // screen; a question about a scan keeps them open until it is answered.
  const offering = showCode || asking.length > 0;
  useEffect(() => {
    if (!offering) return;
    let live = true;
    client.offering(true).catch((e: unknown) => {
      if (live) setActionError(message(e));
    });
    return () => {
      live = false;
      client.offering(false).catch((e: unknown) => {
        console.error(`Pairing code could not say it went: ${message(e)}`);
      });
    };
  }, [client, offering]);

  const onCopy = async () => {
    if (on === null) return;
    setActionError(null);
    try {
      await copy(on.link);
      setCopiedLink(on.link);
    } catch (e) {
      setActionError(`Couldn't copy the link.\n${message(e)}`);
    }
  };

  const more = (
    <div className="flex flex-col gap-4">
      <NetworkCheckSetting client={networkCheckClient} />
      {on !== null && (
        <div className="flex flex-col gap-1 text-body">
          <span>This computer's fingerprint</span>
          <code
            data-testid="pairing-fingerprint"
            className="select-text break-all font-mono text-small text-muted-foreground"
          >
            {on.fingerprint}
          </code>
        </div>
      )}
      {confirming ? (
        <div
          data-testid="pairing-rotate-confirm"
          className="flex flex-col gap-2 rounded-md border border-destructive/50 px-3 py-2 text-body"
        >
          <span>Every paired device is unpaired and must scan again.</span>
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
            variant="outline"
            size="sm"
            disabled={busy || on === null}
            onClick={() => setConfirming(true)}
          >
            Rotate key (unpair every device)
          </Button>
        </div>
      )}
    </div>
  );

  return (
    <div className="flex flex-col gap-5">
      <div className="flex items-start justify-between gap-3">
        <SectionHeader
          title="Pairing"
          description="Terminals on your iPhone or iPad."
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
        showCommands={showCommands}
        onProblem={setSwitchProblem}
        onStatus={setPairing}
        more={more}
      >
        {state.kind === "loading" && pairing === "on" && (
          <div role="status" className="text-body text-muted-foreground">
            Loading pairing code…
          </div>
        )}
        {state.kind === "error" && state.message !== switchProblem && (
          <Problem text={state.message} />
        )}
        {actionError !== null && actionError !== switchProblem && (
          <Problem text={actionError} />
        )}
        {pairing === "on" && routesError !== null && (
          <Problem text={routesError} />
        )}
        {on !== null && on.removedProblem !== null && (
          <Problem text={on.removedProblem} />
        )}
        {on?.autoRevoked.map((gone) => (
          <div
            key={gone.fingerprint}
            role="status"
            data-testid="pairing-auto-revoked"
            className="flex flex-col gap-1 rounded-md border border-destructive/50 px-3 py-2 text-body"
          >
            <span>Hylla unpaired {gone.label}.</span>
            <span>
              Something failed {gone.failures} times to prove it was that
              device.
            </span>
            <span>Scan the code again to pair it.</span>
            <Fold title="Details" className="text-small text-muted-foreground">
              <code
                data-testid="pairing-auto-revoked-fingerprint"
                className="select-text break-all font-mono"
              >
                {gone.fingerprint}
              </code>
            </Fold>
          </div>
        ))}
        {on !== null &&
          justPaired !== null &&
          !on.devices.some((d) => d.id === justPaired.id && d.hasResumed) && (
            <p
              role="status"
              data-testid="pairing-just-paired"
              className="text-body"
            >
              {justPaired.label}: Allowed, waiting for the device.
            </p>
          )}
        {scopeFor !== null && (
          <div className="rounded-lg border border-primary/40 p-4">
            <PhoneScopeAsk
              client={settingsClient}
              label={scopeFor}
              onDone={() => {
                setScopeFor(null);
                setRefresh((n) => n + 1);
              }}
              onChooseLess={() => {
                setScopeFor(null);
                setShowCommands((n) => n + 1);
              }}
            />
          </div>
        )}
        {on !== null && (
          <>
            <div aria-live="polite" className="flex flex-col gap-3">
              {asking.length > 1 && (
                <p
                  data-testid="pairing-request-count"
                  // Devices wait on the person: bold, at the body size.
                  className="text-body font-bold"
                >
                  {asking.length} devices are waiting. Allow only yours.
                </p>
              )}
              {asking.map((request, i) => (
                <Ask
                  key={request.id}
                  request={request}
                  busy={busy}
                  first={i === 0}
                  onAnswer={(allow) => void answer(request.id, allow)}
                />
              ))}
            </div>
            <p
              role="status"
              data-testid="pairing-code-status"
              className={
                denied && asking.length === 0 ? "text-body" : "sr-only"
              }
            >
              {asking.length === 0 &&
                showCode &&
                another &&
                (denied
                  ? "Denied. New code shown."
                  : "Pairing code shown for another device.")}
            </p>
            {asking.length > 0 ? null : showCode ? (
              <>
                {routes !== null ? (
                  <RouteChoice
                    legend="The device you pair next connects on"
                    testId="pairing-next-routes"
                    routes={routes.routes.next}
                    onThisComputer={routes.onThisComputer}
                    disabled={routesBusy}
                    onPick={pickNext}
                  />
                ) : null}
                <ScanCode
                  qrSvg={on.qrSvg}
                  camera={on.camera}
                  copied={copiedLink === on.link}
                  onCopy={() => void onCopy()}
                />
              </>
            ) : (
              <div>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => {
                    setAnother(true);
                    setJustPaired(null);
                  }}
                >
                  Pair another device
                </Button>
              </div>
            )}
          </>
        )}
        {on !== null && on.devices.length > 0 && (
          <div className="flex flex-col gap-2">
            <h2 className="text-section">Allowed devices</h2>
            <ul className="flex flex-col gap-2">
              {on.devices.map((device) => (
                <li
                  key={device.id}
                  data-testid="pairing-device"
                  className="flex items-start justify-between gap-3 rounded-md border px-3 py-2"
                >
                  <div className="flex min-w-0 flex-col text-body">
                    <span className="flex items-center gap-2">
                      <span data-testid="pairing-device-label">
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
                    <span role="status">
                      {device.hasResumed == null
                        ? "Allowed before this update. Open Hylla on the device to check the connection."
                        : device.hasResumed
                          ? "Linked"
                          : "Allowed, not connected yet."}
                    </span>
                    {device.hasResumed === false && (
                      <span>
                        If the device did not connect, revoke access and scan
                        again.
                      </span>
                    )}
                    {device.lastFault ? (
                      <DeviceFault fault={device.lastFault} paused={paused} />
                    ) : null}
                    {(() => {
                      const its =
                        routes?.routes.devices[device.id] ?? device.routes;
                      if (its === undefined || its.length === 0) return null;
                      return (
                        <Fold
                          title={`Connects on: ${routesSaid(its)}`}
                          testId="pairing-device-routes"
                          className="text-body"
                        >
                          {routes !== null ? (
                            <RouteChoice
                              legend={`Networks for ${device.label}`}
                              testId="pairing-device-route-choice"
                              routes={its}
                              onThisComputer={routes.onThisComputer}
                              disabled={routesBusy}
                              onPick={(picked) => pickFor(device.id, picked)}
                            />
                          ) : null}
                        </Fold>
                      );
                    })()}
                    <Fold
                      title="Details"
                      className="text-small text-muted-foreground"
                    >
                      <code
                        data-testid="pairing-device-fingerprint"
                        className="select-text break-all font-mono"
                      >
                        {device.fingerprint}
                      </code>
                      <span className="block">
                        Allowed {when(device.enrolledAt)}; expires{" "}
                        {when(device.expiresAt)}
                      </span>
                    </Fold>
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
          </div>
        )}
      </PhoneLinkSettingsForm>
    </div>
  );
}
