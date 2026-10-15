import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { keepBoardCopiesIn } from "@/lib/boardReader";
import {
  endPairing,
  linkRemoved,
  onLinkRemoved,
} from "@/lib/remote/linkStatus";
import { useApplyZoom } from "@/lib/useZoom";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useApplyFonts } from "@/modules/settings/useApplyFonts";
import { getName } from "@tauri-apps/api/app";
import { Channel, invoke } from "@tauri-apps/api/core";
import * as React from "react";
import { forgetSavedBoard, phoneBoardCopyStore } from "./boardCache";
import { RPC_PATH } from "./desktopLink";
import { LockScreen, PrivacyCover } from "./LockScreen";
import { localNetworkFix } from "./localNetwork";
import { PairScreen } from "./PairScreen";
import { PhoneDesktop } from "./PhoneDesktop";
import { phoneStore } from "./phoneStore";
import { clearRemoved, removedBy } from "./removedMark";

/**
 * The pinned desktop as the phone's native link reports it (`Paired` in
 * `mobile/src-tauri/src/link_commands.rs`): an address and a fingerprint,
 * never a key or a secret. The pin itself lives in the Keychain.
 */
export type Paired = { host: string; fingerprint: string };

/** An older build kept the whole pairing link, token included, under this key. */
const LEGACY_PAIRING_KEY = "pairing";

export const V1_LINK_MESSAGE =
  "This pairing link is from an older Hylla. Update Hylla on the computer, then copy the new pairing link.";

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
  /** `removed`: this computer told the phone it was removed, on an earlier launch. */
  | { kind: "paired"; desktop: Paired; removed: boolean }
  /** `stuck`: the forget offered as the way out did not land either. */
  | { kind: "failed"; stuck: boolean };

/**
 * The stored pairing itself is what failed, so the fault text names internals
 * — byte counts of an unreadable pin — that no user can act on, and the only
 * act that clears it is forgetting the link. It goes to the console, where a
 * developer reads it, and never onto the screen.
 */
function failed(e: unknown, stuck = false): State {
  console.error(
    "hylla: this device's stored pairing is unreadable:",
    message(e),
  );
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

/** `PAIRING_DECLINED` in `crates/hylla-remote-link/src/record.rs`. */
const PAIRING_DECLINED = 4009;

/** This app as iOS Settings lists it; "Hylla" when the name can't be read. */
async function appName(): Promise<string> {
  try {
    return await getName();
  } catch {
    return "Hylla";
  }
}

/**
 * One line and its cause for a pairing that did not land; `null` when the
 * user cancelled, which is a choice rather than a fault. Reads the native
 * `{kind, code, hint}` rejection `link_pair` sends. `app` is this app's name
 * as Settings shows it.
 */
export function pairFailure(e: unknown, app = "Hylla"): string | null {
  const { kind, code, hint } = (
    typeof e === "object" && e !== null ? e : {}
  ) as {
    kind?: unknown;
    code?: unknown;
    hint?: unknown;
  };
  if (kind === "cancelled") return null;
  if (kind === "refused" && code === PAIRING_DECLINED) {
    return "Declined on the computer.";
  }
  if (kind === "refused") {
    return "That code no longer works. Show a new one on your computer.";
  }
  // iOS answers a LAN dial it blocks with "No route to host", and the first
  // dial after install is refused while its permission prompt is still up.
  if (kind === "unreachable" && hint === "local-network") {
    return `Can't reach your computer. ${localNetworkFix(app)} Then scan again.`;
  }
  if (kind === "unreachable") {
    return "Can't reach your computer. Check it's on Tailscale or the same Wi-Fi.";
  }
  if (kind === "bad-link") return "That isn't a Hylla pairing code.";
  return `Pairing failed. ${message(e)}`;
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
 * A paired phone behind its lock. The lock stands in front of the first unlock
 * of a launch and nothing after it: leaving the app is ordinary use, and the
 * phone's own screen lock is what guards it while away. Any lock-state failure
 * reads as locked.
 */
function PairedPhone({
  desktop,
  removed,
  onForget,
}: {
  desktop: Paired;
  removed: boolean;
  onForget: () => void;
}): React.ReactElement {
  const [gate, setGate] = React.useState<Gate>({ kind: "checking" });
  const [covered, setCovered] = React.useState(
    () => document.visibilityState === "hidden",
  );
  const [shown, setShown] = React.useState(false);
  const live = React.useRef(true);

  React.useEffect(() => {
    live.current = true;
    lockCommand("phone_lock_state").then(
      (state) => {
        if (live.current) setGate(gateOf(state));
      },
      (e: unknown) => {
        if (live.current) {
          setGate({ kind: "locked", error: message(e), busy: false });
        }
      },
    );
    // The app switcher's snapshot is all this guards: cover on the way out,
    // uncover on the way back. Nothing about the lock changes in between.
    const onVisibility = () =>
      setCovered(document.visibilityState === "hidden");
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      live.current = false;
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  const open = gate.kind === "open";
  React.useEffect(() => {
    if (open) setShown(true);
  }, [open]);

  async function unlock(): Promise<void> {
    setGate({ kind: "locked", error: null, busy: true });
    try {
      const state = await lockCommand("phone_unlock");
      if (live.current) setGate(gateOf(state));
    } catch (e) {
      if (live.current) {
        setGate({ kind: "locked", error: message(e), busy: false });
      }
    }
  }

  const hideTerminal = !open || covered;
  // Told on an earlier launch, or over the link since: either way the lock
  // must not offer to reach a computer that removed this device.
  const removedNow = React.useSyncExternalStore(onLinkRemoved, linkRemoved);
  return (
    <>
      {shown ? (
        <div
          hidden={hideTerminal}
          inert={hideTerminal}
          className="flex min-h-0 flex-1 flex-col"
        >
          <PhoneDesktop
            desktop={desktop}
            onForget={onForget}
            locked={!open}
            removed={removed}
          />
        </div>
      ) : null}
      {covered ? (
        <PrivacyCover />
      ) : gate.kind === "locked" ? (
        <LockScreen
          host={desktop.host}
          error={gate.error}
          busy={gate.busy}
          removed={removed || removedNow}
          onUnlock={() => void unlock()}
        />
      ) : gate.kind === "checking" ? (
        <div className="flex-1" role="status" aria-label="Checking lock" />
      ) : null}
    </>
  );
}

/**
 * The zoom setting sizes pairing, the lock and a broken link too, not only the
 * app behind them. The setting is the phone's own, so it reads with no desktop.
 */
function usePhoneZoom(): void {
  const init = usePreferencesStore((s) => s.init);
  React.useEffect(() => {
    init().catch((e: unknown) => {
      console.error("hylla: this device's settings could not be read:", e);
    });
  }, [init]);
  useApplyZoom();
  // The pair and lock screens draw before the app does, and follow it too.
  useApplyFonts();
}

/**
 * Points the app's board reader at where this phone keeps `desktop`'s board,
 * as its owner declares. A store that cannot be opened keeps nothing, and
 * says so: the board is still read from the desktop.
 */
function keepBoardOf(desktop: Paired | null): void {
  try {
    keepBoardCopiesIn(phoneBoardCopyStore(desktop));
  } catch (e) {
    console.error("hylla: the saved board could not be opened:", e);
    keepBoardCopiesIn(null);
  }
}

export function MobileApp(): React.ReactElement {
  usePhoneZoom();
  const [state, setState] = React.useState<State>({ kind: "loading" });
  /** What this phone shows while it waits; the computer lists it under the same code. */
  const [matchCode, setMatchCode] = React.useState<string | null>(null);

  React.useEffect(() => {
    let live = true;
    Promise.all([linkStatus(), dropLegacyPairing()]).then(
      async ([desktop]) => {
        // Before the board is first read: what the owner declared this phone
        // keeps of that desktop's board, so a saved one shows at once,
        // labelled as saved.
        keepBoardOf(desktop);
        // Before the first paint of the paired screen, so a removed phone
        // never shows "Connecting" on the way to saying so.
        const removed = desktop ? await removedBy(desktop.fingerprint) : false;
        if (!live) return;
        setState(
          desktop
            ? { kind: "paired", desktop, removed }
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
    // A removal an old pairing was told is not the next one's answer, even
    // from the same computer. Cleared before pairing, never after: a mark
    // that will not clear stops the pairing here, while nothing is paired,
    // rather than calling a new pairing removed on the next launch.
    try {
      await clearRemoved();
    } catch (e) {
      console.error("hylla: an old removal could not be cleared:", e);
      setState({
        kind: "unpaired",
        error: `Couldn't start pairing: this device could not clear that its last computer removed it. ${message(e)}`,
      });
      return;
    }
    const onCode = new Channel<string>();
    onCode.onmessage = setMatchCode;
    setMatchCode(null);
    try {
      const desktop = await invoke<unknown>("link_pair", {
        link,
        label,
        path: RPC_PATH,
        onCode,
      });
      if (!isPaired(desktop)) {
        throw new Error(
          `link_pair answered without a pinned desktop: ${JSON.stringify(desktop)}`,
        );
      }
      // The computer's owner allowed this phone: that is the check, so the
      // app opens straight away. What the old link lost was lost on another
      // pairing, and would read as this one's.
      endPairing();
      keepBoardOf(desktop);
      setState({ kind: "paired", desktop, removed: false });
    } catch (e) {
      setState({ kind: "unpaired", error: pairFailure(e, await appName()) });
    } finally {
      setMatchCode(null);
    }
  }

  function cancelPair(): void {
    invoke("link_pair_cancel").catch((e: unknown) => {
      setState({ kind: "unpaired", error: `Couldn't cancel. ${message(e)}` });
    });
  }

  async function forget(): Promise<void> {
    try {
      await invoke("link_forget");
      // After, never before: a forget that failed leaves the pairing, and the
      // typing it lost is still the reader's to see.
      endPairing();
      // The saved board was that desktop's; it goes with the pairing.
      keepBoardOf(null);
      if (state.kind === "paired") {
        await forgetSavedBoard(state.desktop).catch((e: unknown) => {
          console.error("hylla: the saved board could not be deleted:", e);
        });
      }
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
      return (
        <PairScreen
          onPair={pair}
          onCancel={cancelPair}
          error={state.error}
          matchCode={matchCode}
        />
      );
    case "paired":
      return (
        <PairedPhone
          desktop={state.desktop}
          removed={state.removed}
          onForget={forget}
        />
      );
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
        <AlertTitle>Hylla can't read this device's pairing</AlertTitle>
        <AlertDescription>
          The saved link to your computer is damaged. Forget it and pair again
          from the computer's pairing panel.
        </AlertDescription>
      </Alert>
      {stuck ? (
        <p role="alert" data-tone="error" className="text-body">
          Forgetting the link didn't work either. Close Hylla and open it again;
          if it still can't, delete Hylla from this device and install it again.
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
