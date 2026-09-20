import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { invoke } from "@tauri-apps/api/core";
import { LazyStore } from "@tauri-apps/plugin-store";
import * as React from "react";
import { RPC_PATH } from "./desktopLink";
import { LockScreen, PrivacyCover } from "./LockScreen";
import { PairScreen } from "./PairScreen";
import { PhoneDesktop } from "./PhoneDesktop";

/**
 * The pinned desktop as the phone's native link reports it (`Paired` in
 * `mobile/src-tauri/src/link_commands.rs`): an address and a fingerprint,
 * never a key or a secret. The pin itself lives in the Keychain.
 */
export type Paired = { host: string; fingerprint: string };

/** An older build kept the whole pairing link, token included, under this key. */
const LEGACY_PAIRING_KEY = "pairing";

export const V1_LINK_MESSAGE =
  "This pairing link is from an older Hylla desktop. Update Hylla on the desktop, then copy the new pairing link.";

// Constructed on first use: the store plugin is the only IPC the mobile shell
// answers, and nothing may reach it before the app mounts.
let store: LazyStore | null = null;
function phoneStore(): LazyStore {
  store ??= new LazyStore("hylla-mobile.json", {
    defaults: {},
    autoSave: false,
  });
  return store;
}

/** Saved explicitly: autoSave is off, and a removed secret must not reappear on relaunch. */
async function dropLegacyPairing(): Promise<void> {
  const s = phoneStore();
  if (!(await s.has(LEGACY_PAIRING_KEY))) return;
  await s.delete(LEGACY_PAIRING_KEY);
  await s.save();
}

/** A v1 link carries its token as `t=`; the native parser would only say "pair again". */
export function isV1Link(link: string): boolean {
  const hash = link.indexOf("#");
  if (hash < 0) return false;
  return link
    .slice(hash + 1)
    .split("&")
    .some((entry) => entry === "t" || entry.startsWith("t="));
}

function isPaired(v: unknown): v is Paired {
  const p = v as Paired | null;
  return (
    typeof p === "object" &&
    p !== null &&
    typeof p.host === "string" &&
    typeof p.fingerprint === "string"
  );
}

async function linkStatus(): Promise<Paired | null> {
  const status = await invoke<unknown>("link_status");
  if (status === null) return null;
  if (!isPaired(status)) {
    throw new Error(
      `link_status answered neither a pinned desktop nor null: ${JSON.stringify(status)}`,
    );
  }
  return status;
}

type State =
  | { kind: "loading" }
  | { kind: "unpaired"; error: string | null }
  | { kind: "confirm"; desktop: Paired }
  | { kind: "paired"; desktop: Paired }
  /** `stuck`: the forget offered as the way out did not land either. */
  | { kind: "failed"; stuck: boolean };

/**
 * The stored pairing itself is what failed, so the fault text names internals
 * — byte counts of an unreadable pin — that no user can act on, and the only
 * act that clears it is forgetting the link. It goes to the console, where a
 * developer reads it, and never onto the screen.
 */
function failed(e: unknown, stuck = false): State {
  console.error("hylla: the phone's stored pairing is unreadable:", message(e));
  return { kind: "failed", stuck };
}

/** Also reads a native `{kind, message}` rejection, as `phone_unlock` sends. */
function message(e: unknown): string {
  if (
    typeof e === "object" &&
    e !== null &&
    "message" in e &&
    typeof e.message === "string"
  ) {
    return e.message;
  }
  return String(e);
}

/** `LockState` in `mobile/src-tauri/src/phone_lock.rs`. */
type LockState = { locked: boolean; enabled: boolean };

function isLockState(v: unknown): v is LockState {
  const s = v as LockState | null;
  return (
    typeof s === "object" &&
    s !== null &&
    typeof s.locked === "boolean" &&
    typeof s.enabled === "boolean"
  );
}

async function lockCommand(cmd: "phone_lock_state" | "phone_unlock") {
  const state = await invoke<unknown>(cmd);
  if (!isLockState(state)) {
    throw new Error(`${cmd} answered no lock state: ${JSON.stringify(state)}`);
  }
  return state;
}

type Gate =
  | { kind: "checking" }
  | { kind: "locked"; error: string | null; busy: boolean }
  | { kind: "open" };

function gateOf(state: LockState): Gate {
  return state.locked
    ? { kind: "locked", error: null, busy: false }
    : { kind: "open" };
}

/**
 * A paired phone behind its lock. The terminal mounts on the first unlock and
 * stays mounted, hidden, across later locks, so an unlock returns to the same
 * tabs. Any lock-state failure reads as locked.
 */
function PairedPhone({
  desktop,
  onForget,
}: {
  desktop: Paired;
  onForget: () => void;
}): React.ReactElement {
  const [gate, setGate] = React.useState<Gate>({ kind: "checking" });
  const [covered, setCovered] = React.useState(
    () => document.visibilityState === "hidden",
  );
  const [shown, setShown] = React.useState(false);
  const live = React.useRef(true);
  // The system prompt can background the webview; the unlock's own answer decides then.
  const unlocking = React.useRef(false);

  const check = React.useCallback(async () => {
    try {
      const state = await lockCommand("phone_lock_state");
      if (live.current && !unlocking.current) setGate(gateOf(state));
    } catch (e) {
      if (live.current && !unlocking.current) {
        setGate({ kind: "locked", error: message(e), busy: false });
      }
    }
  }, []);

  React.useEffect(() => {
    live.current = true;
    void check();
    // The native lock decides on resume; the cover stays until its answer is in.
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        setCovered(true);
        return;
      }
      void check().then(() => {
        if (live.current) setCovered(false);
      });
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      live.current = false;
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [check]);

  const open = gate.kind === "open";
  React.useEffect(() => {
    if (open) setShown(true);
  }, [open]);

  async function unlock(): Promise<void> {
    setGate({ kind: "locked", error: null, busy: true });
    unlocking.current = true;
    try {
      const state = await lockCommand("phone_unlock");
      if (live.current) setGate(gateOf(state));
    } catch (e) {
      if (live.current) {
        setGate({ kind: "locked", error: message(e), busy: false });
      }
    } finally {
      unlocking.current = false;
    }
  }

  const hideTerminal = !open || covered;
  return (
    <>
      {shown ? (
        <div
          hidden={hideTerminal}
          inert={hideTerminal}
          className="flex min-h-0 flex-1 flex-col"
        >
          <PhoneDesktop desktop={desktop} onForget={onForget} locked={!open} />
        </div>
      ) : null}
      {covered ? (
        <PrivacyCover />
      ) : gate.kind === "locked" ? (
        <LockScreen
          host={desktop.host}
          error={gate.error}
          busy={gate.busy}
          onUnlock={() => void unlock()}
        />
      ) : gate.kind === "checking" ? (
        <div className="flex-1" role="status" aria-label="Checking lock" />
      ) : null}
    </>
  );
}

export function MobileApp(): React.ReactElement {
  const [state, setState] = React.useState<State>({ kind: "loading" });

  React.useEffect(() => {
    let live = true;
    Promise.all([linkStatus(), dropLegacyPairing()]).then(
      ([desktop]) => {
        if (!live) return;
        setState(
          desktop
            ? { kind: "paired", desktop }
            : { kind: "unpaired", error: null },
        );
      },
      (e: unknown) => {
        if (live) setState(failed(e));
      },
    );
    return () => {
      live = false;
    };
  }, []);

  async function pair(link: string, label: string): Promise<void> {
    if (isV1Link(link)) {
      setState({ kind: "unpaired", error: V1_LINK_MESSAGE });
      return;
    }
    try {
      const desktop = await invoke<unknown>("link_pair", {
        link,
        label,
        path: RPC_PATH,
      });
      if (!isPaired(desktop)) {
        throw new Error(
          `link_pair answered without a pinned desktop: ${JSON.stringify(desktop)}`,
        );
      }
      setState({ kind: "confirm", desktop });
    } catch (e) {
      setState({ kind: "unpaired", error: message(e) });
    }
  }

  async function forget(): Promise<void> {
    try {
      await invoke("link_forget");
      setState({ kind: "unpaired", error: null });
    } catch (e) {
      setState(failed(e, true));
    }
  }

  switch (state.kind) {
    case "loading":
      return (
        <div className="flex-1" role="status" aria-label="Loading pairing" />
      );
    case "failed":
      return <UnreadablePairing stuck={state.stuck} onForget={forget} />;
    case "unpaired":
      return <PairScreen onPair={pair} error={state.error} />;
    case "confirm":
      return (
        <ConfirmDesktop
          desktop={state.desktop}
          onConfirm={() => setState({ kind: "paired", desktop: state.desktop })}
          onForget={forget}
        />
      );
    case "paired":
      return <PairedPhone desktop={state.desktop} onForget={forget} />;
  }
}

/**
 * The saved pin is what failed, so nothing else here can succeed until it is
 * cleared: the screen carries the one act that clears it, and says so when even
 * that did not land — a tap that repaints an identical screen is
 * indistinguishable from a tap the phone never received.
 */
function UnreadablePairing({
  stuck,
  onForget,
}: {
  stuck: boolean;
  onForget: () => Promise<void>;
}): React.ReactElement {
  const [busy, setBusy] = React.useState(false);

  return (
    <main className="flex flex-1 flex-col justify-center gap-4 p-6">
      <Alert variant="destructive" data-tone="error">
        <AlertTitle>Hylla can't read this phone's pairing</AlertTitle>
        <AlertDescription>
          The saved link to your desktop is damaged. Forget it and pair again
          from the desktop's pairing panel.
        </AlertDescription>
      </Alert>
      {stuck ? (
        <p role="alert" data-tone="error" className="text-sm">
          Forgetting the link didn't work either. Close Hylla and open it again;
          if it still can't, delete Hylla from this phone and install it again.
        </p>
      ) : null}
      <Button
        disabled={busy}
        onClick={() => {
          setBusy(true);
          void onForget().finally(() => setBusy(false));
        }}
      >
        {busy ? "Forgetting…" : "Forget link and pair again"}
      </Button>
    </main>
  );
}

/**
 * The fingerprint is the user's check that the link reached their own desktop
 * and not something answering on its address.
 */
function ConfirmDesktop({
  desktop,
  onConfirm,
  onForget,
}: {
  desktop: Paired;
  onConfirm: () => void;
  onForget: () => void;
}): React.ReactElement {
  return (
    <main className="flex flex-1 flex-col justify-center gap-6 overflow-y-auto p-6">
      <header className="flex flex-col gap-1">
        <h1 className="text-xl font-semibold">Check the desktop</h1>
        <p className="text-sm text-muted-foreground">
          Compare this fingerprint with the one on the desktop's pairing panel.
        </p>
      </header>
      <dl className="flex flex-col gap-2 text-sm">
        <dt className="text-muted-foreground">Desktop</dt>
        <dd className="font-mono">{desktop.host}</dd>
        <dt className="text-muted-foreground">Fingerprint</dt>
        <dd className="select-text break-all font-mono text-base">
          {desktop.fingerprint}
        </dd>
      </dl>
      <div className="flex flex-col gap-2">
        <Button onClick={onConfirm}>It matches</Button>
        <Button variant="outline" onClick={onForget}>
          Pair with a different desktop
        </Button>
      </div>
    </main>
  );
}
