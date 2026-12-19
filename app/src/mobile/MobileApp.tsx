import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { forgetPhoneMarkups } from "@/features/kanban/markup/phoneMarkup";
import { forgetAllSeen } from "@/features/kanban/seen";
import { forgetExpandedSubCards } from "@/features/kanban/subCardExpanded";
import { hasSavedBoard, keepBoardCopiesIn } from "@/lib/boardReader";
import {
  deviceDraftsEnded,
  NOT_DELETED_TITLE,
  reopenDeviceDrafts,
} from "@/lib/fieldDraft";
import {
  LEFT_KINDS,
  type LeftKind,
  onPairingEndLeft,
  sayPairingEndLeft,
} from "@/lib/pairingEndLeft";
import { endPairing } from "@/lib/remote/linkStatus";
import { useApplyZoom } from "@/lib/useZoom";
import { forgetKeptBellChanges } from "@/modules/agents/lib/bellKept";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useApplyFonts } from "@/modules/settings/useApplyFonts";
import { getName } from "@tauri-apps/api/app";
import { Channel, invoke } from "@tauri-apps/api/core";
import * as React from "react";
import { forgetBoards, phoneBoardCopyStore } from "./boardCache";
import { forgetKeptComputerName, loadKeptComputerName } from "./computerName";
import { RPC_PATH } from "./desktopLink";
import { ForgetComputerAsk } from "./ForgetComputerAsk";
import { LockScreen, PrivacyCover } from "./LockScreen";
import { localNetworkFix } from "./localNetwork";
import { useFollowSystemTheme } from "./mobileTheme";
import { PairScreen } from "./PairScreen";
import { PhoneDesktop } from "./PhoneDesktop";
import { phoneStore } from "./phoneStore";
import type { CameraOffer } from "./QuestionLinks";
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
    throw new Error("link_status answered neither a pinned desktop nor null");
  }
  return status;
}

type State =
  | { kind: "recovering"; unlock?: boolean }
  | { kind: "loading" }
  /**
   * `back`: the pairing this screen was opened from with Pair again. It is
   * still pinned, and its saved board still kept, until a new pairing succeeds,
   * so the screen offers the way back to it.
   */
  | { kind: "unpaired"; error: string | null; detail?: string; back?: Back }
  /** `removed`: this computer told the phone it was removed, on an earlier launch. */
  | { kind: "paired"; desktop: Paired; removed: boolean }
  /** `stuck`: the forget offered as the way out did not land either. */
  | { kind: "failed"; stuck: boolean };

/** The pairing Pair again left in place, and whether a board of it is saved here. */
type Back = { desktop: Paired; saved: boolean };

function recovering(e: unknown): boolean {
  return (
    typeof e === "object" &&
    e !== null &&
    "kind" in e &&
    e.kind === "recovering"
  );
}

/**
 * The stored pairing itself is what failed, so the fault text names internals
 * — byte counts of an unreadable pin — that no user can act on, and the only
 * act that clears it is forgetting the link. It goes to the console, where a
 * developer reads it, and never onto the screen.
 */
function failed(e: unknown, stuck = false): State {
  if (recovering(e)) return { kind: "recovering" };
  if (
    typeof e === "object" &&
    e !== null &&
    "kind" in e &&
    e.kind === "recovery-locked"
  )
    return { kind: "recovering", unlock: true };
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
export function pairFailure(
  e: unknown,
  app = "Hylla",
  camera = false,
): string | null {
  const { kind, code, hint } = (
    typeof e === "object" && e !== null ? e : {}
  ) as {
    kind?: unknown;
    code?: unknown;
    hint?: unknown;
  };
  if (kind === "cancelled") return null;
  if (kind === "approval-timeout")
    return camera
      ? "The computer did not answer. Open the code again."
      : "The computer did not answer. Scan again.";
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
  onPairAgain,
  cameraOffer,
  onDismissOffer,
}: {
  cameraOffer: CameraOffer | null;
  onDismissOffer?: (handle: string) => void;
  desktop: Paired;
  removed: boolean;
  onForget: () => void;
  onPairAgain: () => void;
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
  // The lock screen draws before anything that follows the device's mode.
  useFollowSystemTheme(!shown);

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
  return (
    <>
      {open && !covered && cameraOffer && (
        <AlreadyLinked
          key={cameraOffer.handle}
          desktop={desktop}
          dismiss={() => onDismissOffer?.(cameraOffer.handle)}
        />
      )}
      {shown ? (
        <div
          hidden={hideTerminal}
          inert={hideTerminal}
          className="flex min-h-0 flex-1 flex-col"
        >
          <PhoneDesktop
            desktop={desktop}
            onForget={onForget}
            onPairAgain={onPairAgain}
            locked={!open}
            removed={removed}
          />
        </div>
      ) : null}
      {covered ? (
        <PrivacyCover />
      ) : gate.kind === "locked" ? (
        <LockScreen
          error={gate.error}
          busy={gate.busy}
          removed={removed}
          onUnlock={() => void unlock()}
        />
      ) : gate.kind === "checking" ? (
        <BootWait words="Checking the lock…" />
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

/**
 * Forgets the pinned desktop and what this phone kept of it. Throws when the
 * native forget fails, which leaves the pairing in place. Each kind it
 * deletes says what stays, or that nothing does, through
 * `sayPairingEndLeft`; the unsent text says its own once its store answers.
 */
async function dropPairing(desktop: Paired | null): Promise<void> {
  await invoke("link_forget");
  await cleanOldComputer(desktop);
}

async function cleanOldComputer(desktop: Paired | null): Promise<void> {
  // After, never before: a forget that failed leaves the pairing, and the
  // typing it lost is still the reader's to see. Every store that holds the
  // computer's text forgets it on this signal; `forgetComputerFiles` does
  // the rest.
  endPairing();
  // The saved board was that desktop's; it goes with the pairing.
  keepBoardOf(null);
  const boards = await forgetBoards(desktop);
  sayPairingEndLeft("board", boards.stays);
  sayPairingEndLeft("boardUnsure", boards.mayStay);
  sayPairingEndLeft("files", await forgetComputerFiles());
}

/** A crash after promotion leaves the old public pin on the native journal.
 * Never offer Back to it: the replacement is already the live identity. */
async function finishReplacement(desktop: Paired): Promise<boolean> {
  if (!("previous" in desktop) || !isPaired(desktop.previous)) return false;
  await cleanOldComputer(desktop.previous);
  await deviceDraftsEnded();
  await invoke("link_pair_cleaned");
  return true;
}

/**
 * Deletes what this device keeps of the computer outside the stores that
 * forget it themselves as the pairing ends: here, because their own modules
 * load only with the board, and the sign-out may come before it. The bell's
 * changes and the cards seen say their own.
 *
 * @returns what of the rest stays, and why, or `null` when all of it went
 */
async function forgetComputerFiles(): Promise<string | null> {
  forgetKeptBellChanges();
  forgetAllSeen();
  const left = (await forgetPhoneMarkups()).map(
    (why) => `A file from a card: ${why}`,
  );
  const expanded = forgetExpandedSubCards();
  if (expanded !== null) left.push(`Which cards were expanded: ${expanded}`);
  // Its fingerprint and name: neither names a computer paired any more.
  for (const [what, forget] of [
    ["Its name", forgetKeptComputerName],
    ["That it removed this device", clearRemoved],
  ] as const) {
    await forget().catch((e: unknown) => {
      left.push(`${what}: ${message(e)}`);
    });
  }
  if (left.length === 0) return null;
  console.error("hylla: some of the computer's files stay:", left);
  return `Some of it stays on this device. ${left.join(" ")}`;
}

/** What a sign-out could not delete, by what it was, and why. */
type Left = Partial<Record<LeftKind, string>>;

const LEFT_TITLES: Record<LeftKind, string> = {
  drafts: NOT_DELETED_TITLE,
  files: "Hylla could not delete everything from that computer",
  board: "Hylla could not delete the saved board from that computer",
  boardUnsure: "A saved board may still be on this device",
  bell: "Hylla could not delete your notification changes",
  seen: "Hylla could not forget which cards you opened",
};

/**
 * Says on the screen a sign-out lands on what it could not delete. Each stays
 * until he dismisses it or a later deletion leaves nothing of its kind.
 */
function LeftOnDevice({
  left,
  onDismiss,
}: {
  left: Left;
  onDismiss: (what: LeftKind) => void;
}): React.ReactElement | null {
  const said = LEFT_KINDS.filter((what) => left[what] !== undefined);
  if (said.length === 0) return null;
  return (
    <>
      {said.map((what) => (
        <Alert
          key={what}
          variant="destructive"
          data-tone="error"
          data-testid={`left-${what}`}
        >
          <AlertTitle>{LEFT_TITLES[what]}</AlertTitle>
          <AlertDescription className="flex flex-col gap-3">
            <span>{left[what]}</span>
            <Button
              variant="outline"
              size="touch"
              className="self-start"
              onClick={() => onDismiss(what)}
            >
              Dismiss
            </Button>
          </AlertDescription>
        </Alert>
      ))}
    </>
  );
}

function focusNotice(node: HTMLHeadingElement | null) {
  node?.focus();
}

function AlreadyLinked({
  desktop,
  dismiss,
}: {
  desktop: Paired;
  dismiss: () => void;
}) {
  return (
    <aside className="flex flex-col gap-2 p-4 pt-[calc(var(--safe-top)+1rem)]">
      <h2 tabIndex={-1} ref={focusNotice}>
        This device is already linked to {desktop.host}. To link it to another
        computer, forget this one in Hylla first.
      </h2>
      <Button size="touch" variant="outline" onClick={dismiss}>
        Dismiss pairing link
      </Button>
    </aside>
  );
}

export function MobileApp({
  cameraOffer = null,
  clearCameraOffer,
}: {
  cameraOffer?: CameraOffer | null;
  clearCameraOffer?: (handle: string) => void;
} = {}): React.ReactElement {
  usePhoneZoom();
  const [state, setState] = React.useState<State>({ kind: "loading" });
  // Pairing and its failures draw with no app behind them to follow the mode.
  useFollowSystemTheme(state.kind !== "paired");
  /** What this phone shows while it waits; the computer lists it under the same code. */
  const [matchCode, setMatchCode] = React.useState<string | null>(null);
  /** Forget computer was tapped, and its ask is open. */
  const [asking, setAsking] = React.useState(false);
  /** A new pairing from Pair again waits on the same ask; this answers it. */
  const answerPairAsk = React.useRef<((yes: boolean) => void) | null>(null);
  const [askingPair, setAskingPair] = React.useState(false);
  const loading = state.kind === "loading";
  const [left, setLeft] = React.useState<Left>({});

  // Some stores answer after the screen has changed. Each deletion says what
  // of its kind it left, or that it left nothing, and that replaces what the
  // one before said.
  React.useEffect(
    () =>
      onPairingEndLeft((kind, why) =>
        setLeft((was) => ({ ...was, [kind]: why ?? undefined })),
      ),
    [],
  );

  React.useEffect(() => {
    if (!loading) return;
    let live = true;
    Promise.all([linkStatus(), dropLegacyPairing()]).then(
      async ([desktop]) => {
        if (!live) return;
        let replaced = false;
        try {
          replaced = desktop !== null && (await finishReplacement(desktop));
          if (replaced) reopenDeviceDrafts();
        } catch {
          if (live) setState({ kind: "recovering" });
          return;
        }
        // Before the board is first read: what the owner declared this phone
        // keeps of that desktop's board, so a saved one shows at once,
        // labelled as saved.
        keepBoardOf(desktop);
        // Before the first paint of the paired screen, so a removed phone
        // never shows "Connecting" on the way to saying so.
        const removed =
          desktop && !replaced ? await removedBy(desktop.fingerprint) : false;
        // Before the first paint too: the lock screen and the first screen
        // name the computer as it named itself.
        if (desktop) await loadKeptComputerName(desktop.fingerprint);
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
  }, [loading]);

  function dismissOffer(handle: string) {
    clearCameraOffer?.(handle);
    void invoke("link_pair_cancel", { handle }).catch(() => {
      console.warn("Could not dismiss the pairing link.");
    });
  }

  async function pair(
    link: string | { handle: string },
    label: string,
  ): Promise<void> {
    if (cameraOffer) {
      if (typeof link === "string") dismissOffer(cameraOffer.handle);
      else clearCameraOffer?.(cameraOffer.handle);
    }
    const back = state.kind === "unpaired" ? state.back : undefined;
    if (typeof link === "string" && isV1Link(link)) {
      setState({ kind: "unpaired", error: V1_LINK_MESSAGE, back });
      return;
    }
    // Only a confirmed scan can replace a pairing. Its removal mark still
    // belongs to the saved board until native promotion succeeds.
    if (back && typeof link !== "string") return;
    try {
      if (!back && typeof link === "string") await clearRemoved();
    } catch (e) {
      console.error("hylla: an old removal could not be cleared:", e);
      setState({
        kind: "unpaired",
        error: "Couldn't start pairing. Try again.",
        detail: `This device could not clear that its last computer removed it. ${message(e)}`,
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
        throw new Error("link_pair answered without a pinned desktop");
      }
      // The computer's owner allowed this phone: that is the check, so the
      // app opens straight away. What the old link lost was lost on another
      // pairing, and would read as this one's.
      try {
        if (!(await finishReplacement(desktop))) {
          endPairing();
        }
      } catch {
        setState({ kind: "recovering" });
        return;
      }
      // After the old pairing's end, before this one's screen: what is typed
      // from here is this pairing's, and kept.
      reopenDeviceDrafts();
      keepBoardOf(desktop);
      setState({ kind: "paired", desktop, removed: false });
    } catch (e) {
      if (recovering(e)) {
        setState({ kind: "recovering" });
        return;
      }
      setState({
        kind: "unpaired",
        back,
        error: pairFailure(e, await appName(), typeof link !== "string"),
      });
    } finally {
      setMatchCode(null);
    }
  }

  function cancelPair(): void {
    invoke("link_pair_cancel").catch((e: unknown) => {
      setState((was) =>
        was.kind === "unpaired"
          ? { ...was, error: `Couldn't cancel. ${message(e)}` }
          : was,
      );
    });
  }

  async function forget(): Promise<void> {
    if (cameraOffer) dismissOffer(cameraOffer.handle);
    try {
      await dropPairing(state.kind === "paired" ? state.desktop : null);
      setState({ kind: "unpaired", error: null });
    } catch (e) {
      setState(failed(e, true));
    }
  }

  /**
   * The new pairing forgets the computer Pair again left in place, and with
   * it the unsent text, so it asks as Forget computer does. A v1 link is
   * refused before anything is forgotten, so it asks nothing.
   */
  async function askBeforePair(link: string): Promise<boolean> {
    if (isV1Link(link)) return true;
    try {
      await invoke("link_pair_validate", { link });
    } catch (e) {
      const error = pairFailure(e, await appName());
      setState((was) => (was.kind === "unpaired" ? { ...was, error } : was));
      return false;
    }
    return new Promise((resolve) => {
      answerPairAsk.current = resolve;
      setAskingPair(true);
    });
  }

  function answerPair(yes: boolean): void {
    setAskingPair(false);
    // The confirm also closes the dialog, which reads as a cancel after it.
    const answer = answerPairAsk.current;
    answerPairAsk.current = null;
    answer?.(yes);
  }

  const notice = (
    <LeftOnDevice
      left={left}
      onDismiss={(what) => setLeft((was) => ({ ...was, [what]: undefined }))}
    />
  );

  /**
   * Pair again: the pair screen, with the way back to this pairing. Nothing
   * is forgotten until consent, approval and a durable replacement.
   */
  async function pairAgain(): Promise<void> {
    if (state.kind !== "paired") return;
    const desktop = state.desktop;
    const saved = await hasSavedBoard().catch(() => false);
    setState({ kind: "unpaired", error: null, back: { desktop, saved } });
  }

  async function goBack(back: Back): Promise<void> {
    // Read again rather than carried: a removal said after this pairing's
    // screen was mounted is in the mark, not in the state that opened it.
    const removed = await removedBy(back.desktop.fingerprint).catch(
      () => false,
    );
    setState({ kind: "paired", desktop: back.desktop, removed });
  }

  switch (state.kind) {
    case "recovering":
      return (
        <RecoverPairing
          unlock={state.unlock === true}
          onForget={forget}
          onRetry={() => setState({ kind: "loading" })}
        />
      );
    case "loading":
      return <BootWait words="Opening Hylla…" />;
    case "failed":
      return (
        <UnreadablePairing
          stuck={state.stuck}
          onForget={forget}
          notice={notice}
        />
      );
    case "unpaired":
      return (
        <>
          {state.back && cameraOffer && (
            <AlreadyLinked
              key={cameraOffer.handle}
              desktop={state.back.desktop}
              dismiss={() => dismissOffer(cameraOffer.handle)}
            />
          )}
          <PairScreen
            cameraOffer={state.back ? null : cameraOffer}
            onUseOffer={(offer, label) => pair({ handle: offer.handle }, label)}
            onDismissOffer={dismissOffer}
            onPair={pair}
            onCancel={cancelPair}
            error={state.error}
            errorDetail={state.detail}
            matchCode={matchCode}
            notice={notice}
            beforePair={state.back === undefined ? undefined : askBeforePair}
            back={
              state.back === undefined
                ? undefined
                : {
                    label: state.back.saved ? "Back to saved board" : "Back",
                    onBack: () => {
                      if (cameraOffer) dismissOffer(cameraOffer.handle);
                      if (state.back) void goBack(state.back);
                    },
                  }
            }
          />
          <ForgetComputerAsk
            open={askingPair}
            action="Forget computer"
            onCancel={() => answerPair(false)}
            onConfirm={() => answerPair(true)}
          />
        </>
      );
    case "paired":
      return (
        <>
          <PairedPhone
            onDismissOffer={dismissOffer}
            cameraOffer={cameraOffer}
            desktop={state.desktop}
            removed={state.removed}
            onForget={() => setAsking(true)}
            onPairAgain={() => void pairAgain()}
          />
          {/* What an earlier sign-out left stays said under the next pairing
              too, until he dismisses it or a later deletion takes it. */}
          {LEFT_KINDS.some((what) => left[what] !== undefined) ? (
            <div
              data-testid="left-over-paired"
              className="fixed inset-x-0 top-0 z-50 flex flex-col gap-2 p-3 pt-[calc(var(--safe-top)+0.75rem)]"
            >
              {notice}
            </div>
          ) : null}
          <ForgetComputerAsk
            open={asking}
            action="Forget computer"
            onCancel={() => setAsking(false)}
            onConfirm={() => {
              setAsking(false);
              void forget();
            }}
          />
        </>
      );
  }
}

/**
 * A wait before the app draws, said in words: an empty screen cannot be told
 * from a hung app (Rule Zero). The page says the same words before any script
 * runs (`mobile.html`), so the launch reads as one wait.
 */
function BootWait({ words }: { words: string }): React.ReactElement {
  return (
    <div
      role="status"
      className="flex flex-1 items-center justify-center p-6 text-body text-muted-foreground"
    >
      {words}
    </div>
  );
}

/**
 * The saved pin is what failed, so nothing else here can succeed until it is
 * cleared: the screen carries the one act that clears it, and says so when even
 * that did not land — a tap that repaints an identical screen is
 * indistinguishable from a tap the phone never received.
 */
const FORGET_DAMAGED = "Forget link and pair again";

function RecoverPairing({
  unlock,
  onRetry,
  onForget,
}: {
  unlock: boolean;
  onRetry: () => void;
  onForget: () => Promise<void>;
}): React.ReactElement {
  const [busy, setBusy] = React.useState(false);
  const [asking, setAsking] = React.useState(false);
  const [error, setError] = React.useState(false);
  async function retry() {
    setBusy(true);
    setError(false);
    try {
      if (unlock) await lockCommand("phone_unlock");
      onRetry();
    } catch {
      setBusy(false);
      setError(true);
    }
  }
  return (
    <main className="flex flex-1 flex-col justify-center gap-4 overflow-y-auto p-6">
      <p role="alert">
        {error
          ? "Hylla couldn't unlock the saved pairing. Try again or forget it to start over."
          : unlock
            ? "Unlock Hylla to finish saving the pairing."
            : "Hylla couldn't finish saving the pairing. Try again or forget it to start over."}
      </p>
      <Button size="touch" disabled={busy} onClick={() => void retry()}>
        {unlock ? "Unlock" : "Try again"}
      </Button>
      <Button
        size="touch"
        variant="outline"
        disabled={busy}
        onClick={() => setAsking(true)}
      >
        {FORGET_DAMAGED}
      </Button>
      <ForgetComputerAsk
        open={asking}
        action={FORGET_DAMAGED}
        onCancel={() => setAsking(false)}
        onConfirm={() => {
          setAsking(false);
          setBusy(true);
          void onForget().finally(() => setBusy(false));
        }}
      />
    </main>
  );
}

function UnreadablePairing({
  stuck,
  onForget,
  notice,
}: {
  stuck: boolean;
  onForget: () => Promise<void>;
  /** What a sign-out could not delete, said until dismissed. */
  notice?: React.ReactNode;
}): React.ReactElement {
  const [busy, setBusy] = React.useState(false);
  const [asking, setAsking] = React.useState(false);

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
      {notice}
      <Button disabled={busy} onClick={() => setAsking(true)}>
        {busy ? "Forgetting…" : FORGET_DAMAGED}
      </Button>
      <ForgetComputerAsk
        open={asking}
        damaged
        action={FORGET_DAMAGED}
        onCancel={() => setAsking(false)}
        onConfirm={() => {
          setAsking(false);
          setBusy(true);
          void onForget().finally(() => setBusy(false));
        }}
      />
    </main>
  );
}
