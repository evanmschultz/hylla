import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { hasSavedBoard } from "@/lib/boardReader";
import { initLaunchDir } from "@/lib/launchDir";
import { ConnectionError, type LinkRoute } from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import { LinkDot, type LinkTone } from "@/lib/remote/LinkDot";
import {
  clearLinkInfos,
  clearLinkNotices,
  linkInfos,
  linkNotices,
  onLinkInfos,
  onLinkNotices,
  onRedialRequest,
  setLinkBandShown,
  setLinkPanel,
  setLinkRemoved,
  setLinkStatus,
} from "@/lib/remote/linkStatus";
import {
  type PhoneLinkError,
  setNativeCloseBound,
} from "@/lib/remote/nativeLink";
import { getName } from "@tauri-apps/api/app";
import * as React from "react";
import { learnComputerName, learnComputerNameWithin } from "./computerName";
import {
  type DesktopClient,
  type DialOptions,
  dialDesktop,
  LocalNetworkDialError,
  linkPath,
  PhoneDialError,
  refreshRoutes,
} from "./desktopLink";
import { installRpcLink } from "./ipc/link";
import {
  type FaultKind,
  faultOf,
  faultOfPhone,
  faultText,
  faultTitle,
} from "./lastFault";
import { localNetworkFix } from "./localNetwork";
import { useFollowSystemTheme } from "./mobileTheme";
import { loadLinkDeclaration, phoneStore } from "./phoneStore";
import { type PushNotice, registerPush } from "./push";
import {
  answersWithin,
  type LinkDeclaration,
  refusedBy,
  retryDelay,
} from "./reconnect";
import { markRemoved } from "./removedMark";

/**
 * Why the phone stopped dialling by itself: the desktop is not answering, its
 * owner paused or refused this phone, or unpaired it, this phone cannot start a
 * link at all, the cause could not be placed, or no reconnect bounds are declared.
 */
type Stopped =
  | "unreachable"
  | "paused"
  | "refused"
  | "removed"
  | "phone"
  | "unknown"
  | "undeclared";

type Link =
  | { kind: "held" }
  | { kind: "paused" }
  /**
   * The computer paused this link. A dial is always waiting on it, so its
   * Resume reaches this phone at once with nothing tapped here.
   */
  | { kind: "awaiting" }
  | { kind: "connecting"; admitted?: boolean }
  | { kind: "live"; route: LinkRoute | null }
  /** Down, with a redial already scheduled inside the declared bounds. */
  | { kind: "retrying"; reason: string }
  /**
   * Stopped trying by itself. `trying` marks a dial running on top of that: the
   * banner and its button stay on screen, since an attempt nobody asked for
   * must never take away the one certain route back while it runs. `asked`
   * marks that dial as the one a person asked for with Try again, which the
   * band then says is running.
   */
  | {
      kind: "lost";
      reason: string;
      stopped: Stopped;
      trying?: boolean;
      asked?: boolean;
    };

type Props = {
  /** The pinned desktop; the native link dials it, this side only names it. */
  desktop: { host: string; fingerprint: string };
  onForget?: () => void;
  /**
   * The band's Pair again: the pair screen, with a way back here. Without
   * it, Pair again forgets this computer first, as Forget does.
   */
  onPairAgain?: () => void;
  dialOptions?: DialOptions;
  /** The phone is locked: no dial starts, since the native gate would refuse it. */
  locked?: boolean;
  /**
   * This computer already told this phone it was removed, on an earlier
   * launch. No dial can change that answer, and the computer may listen
   * nowhere now, so the phone says so at once and dials nothing.
   */
  removed?: boolean;
  /** Test seam: the App mounted on the first live link, in place of the desktop's own. */
  loadApp?: () => Promise<React.ComponentType>;
  /**
   * Whether a board is saved on this device. With one, a first dial that
   * fails mounts the App anyway, so the saved board shows, said to be the
   * saved one, instead of a wait for a desktop that is not there.
   */
  savedBoard?: () => Promise<boolean>;
};

/** Also reads a native `{kind, message}` rejection, as every `link_*` command sends. */
function message(e: unknown): string {
  if (e instanceof Error) return e.message;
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

/** Seeded before the first paint, as the desktop entry does, so the first tab opens in the desktop's launch directory. */
async function loadDesktopApp(): Promise<React.ComponentType> {
  await initLaunchDir();
  return (await import("@/app/App")).default;
}

/** A desktop App that throws on the phone shows why, never a blank screen. */
class AppCrash extends React.Component<
  { children: React.ReactNode },
  { error: unknown }
> {
  override state: { error: unknown } = { error: null };

  static getDerivedStateFromError(error: unknown) {
    return { error };
  }

  override render() {
    if (this.state.error === null) return this.props.children;
    return (
      <div className="p-4">
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>The desktop app failed on this device</AlertTitle>
          <AlertDescription>{message(this.state.error)}</AlertDescription>
        </Alert>
      </div>
    );
  }
}

/**
 * The notification notice the person put away. Every link registers again, a
 * pairing again mounts a new screen, and every launch registers again, so a
 * notice kept only in the screen's state came back on each: the same words,
 * already answered. It is kept in the phone's own store; a different notice
 * is new news and shows.
 */
const PUSH_PUT_AWAY_KEY = "notifications.put_away";

/** This launch's copy of the stored one; `undefined` until it is read. */
let pushPutAway: string | null | undefined;

function pushKey(notice: PushNotice): string {
  return notice.kind === "denied" ? "denied" : `failed\n${notice.why}`;
}

async function putAwayPushKey(): Promise<string | null> {
  if (pushPutAway !== undefined) return pushPutAway;
  try {
    const held = await phoneStore().get<unknown>(PUSH_PUT_AWAY_KEY);
    pushPutAway = typeof held === "string" ? held : null;
  } catch (e) {
    // The notice then shows again, which says nothing false.
    console.error(
      "hylla: the dismissed notification notice could not be read:",
      e,
    );
    pushPutAway = null;
  }
  return pushPutAway;
}

/** Keeps `key` (or, with null, forgets the one kept) past this launch. */
async function keepPushPutAway(key: string | null): Promise<void> {
  if (pushPutAway === key) return;
  pushPutAway = key;
  try {
    const s = phoneStore();
    if (key === null) await s.delete(PUSH_PUT_AWAY_KEY);
    else await s.set(PUSH_PUT_AWAY_KEY, key);
    await s.save();
  } catch (e) {
    // It still stays away for this launch.
    console.error(
      "hylla: the dismissed notification notice could not be kept:",
      e,
    );
  }
}

/**
 * The notice to show for what registering said. A registration that works
 * forgets the one put away, so a later "no" is news again.
 */
async function pushToShow(
  notice: PushNotice | null,
): Promise<PushNotice | null> {
  if (notice === null) {
    await keepPushPutAway(null);
    return null;
  }
  return pushKey(notice) === (await putAwayPushKey()) ? null : notice;
}

/** Test seam: a fresh launch, which reads what was put away from the store. */
export function resetPushDismissal(): void {
  pushPutAway = undefined;
}

/** A run of failed dials: how many, and how many of them the desktop refused. */
type Run = { readonly tries: number; readonly refused: number };
const FRESH_RUN: Run = { tries: 0, refused: 0 };

const STOPPED_TITLE: Record<Stopped, string> = {
  // Not "will reconnect": a computer that removed this phone while it was
  // away listens nowhere, so this is also what a removed phone sees.
  unreachable: "Can't reach the computer",
  paused: "The computer paused this link",
  refused: "The computer refused this device; it may no longer be paired",
  removed: "This computer removed this device",
  phone: "This device can't start the link",
  unknown: "The link stopped",
  undeclared: "Lost the computer",
};

/** The stop a remembered removal starts on: nothing was said over a link this launch. */
const REMOVED: Link = { kind: "lost", reason: "", stopped: "removed" };

/**
 * The way out of a hold is the lock on this phone, so the line names the act
 * rather than offering a button that cannot perform it.
 */
const UNLOCK = "Unlock this device to connect.";

/** Said while the computer holds this link paused; nothing here needs doing. */
const AWAITING =
  "Your computer paused this link. It comes back by itself when you resume it there.";

/** The network a live link runs over, as the dot names it. */
const ROUTE_WORD: Record<LinkRoute, string | null> = {
  lan: "Wi-Fi",
  tailscale: "Tailscale",
  other: null,
};

/** The same, as a line in the link's detail. */
const ROUTE_LINE: Record<LinkRoute, string | null> = {
  lan: "On your home Wi-Fi.",
  tailscale: "Through Tailscale.",
  other: null,
};

/**
 * What the dot says and how it reads. A first dial is "Connecting"; every later
 * one is a link coming back, including one running behind a banner the phone
 * has not earned the right to take down yet. An open link with no bound to
 * check it inside is not plainly connected: only a round trip inside one tells
 * a live socket from a suspended one, so the dot says what the phone knows.
 * A held link names the lock: no socket and no timer is working towards a
 * connection, so a word about one coming would report work nothing is doing.
 */
function dotOf(
  state: Link,
  everLive: boolean,
  canCheck: boolean,
): [string, LinkTone] {
  if (state.kind === "live") {
    const via = state.route === null ? null : ROUTE_WORD[state.route];
    if (!canCheck) return ["Unverified", "waiting"];
    return [via === null ? "Connected" : `Connected · ${via}`, "live"];
  }
  if (state.kind === "held") return ["Locked", "off"];
  if (state.kind === "paused") return ["Paused", "off"];
  if (state.kind === "awaiting") return ["Paused on computer", "off"];
  // A removal is no dropped link: the sidebar's row names it, never a word
  // that says the link may come back by itself.
  if (state.kind === "lost" && state.stopped === "removed") {
    return ["Removed", "off"];
  }
  if (state.kind === "lost" && state.trying !== true) {
    return ["Disconnected", "off"];
  }
  return everLive ? ["Reconnecting", "waiting"] : ["Connecting", "waiting"];
}

/**
 * The screen under the dot until the desktop's own app is up. A stopped link
 * has its band above and needs no second line. A held or paused link has no
 * dial running and none scheduled, so the connecting line would promise one.
 */
function bodyOf(state: Link): string | null {
  switch (state.kind) {
    case "lost":
      return null;
    case "held":
      return UNLOCK;
    case "awaiting":
      return AWAITING;
    case "paused":
      return "The link is on hold. Resume it from the dot above.";
    default:
      return "Connecting to the computer…";
  }
}

/**
 * The phone's boot after pairing: every desktop command rides the paired link,
 * and the desktop's own App is what renders. It mounts once, on the first live
 * link, and stays mounted across drops so a reconnect keeps the phone's tabs.
 *
 * Open means connected. A drop redials by itself within the declared bounds.
 * The app coming back to the front and the network coming back are hints: each
 * may bring a dial forward, and each checks a link that looks up when a bound to
 * check inside was declared. With no bound an open link is labelled rather than
 * torn down, once the declaration has been read. A button dials on the user's
 * word wherever the phone will not: once it has stopped trying — the desktop
 * never answered, or kept saying no through every declared redial, or its owner
 * paused it, and none of these is retried again without a person asking — and
 * on an open link no declared bound can verify.
 */
export function PhoneDesktop({
  desktop,
  onForget,
  onPairAgain = onForget,
  dialOptions,
  locked = false,
  removed: removedBefore = false,
  loadApp = loadDesktopApp,
  savedBoard = hasSavedBoard,
}: Props): React.ReactElement {
  const [state, setState] = React.useState<Link>(
    removedBefore ? REMOVED : { kind: "connecting" },
  );
  // Once told, for the life of this pairing: every route to a dial — a hint,
  // an unlock, a tap — reads this first. Pairing again mounts a new screen.
  const removedRef = React.useRef(removedBefore);
  // The removal was not saved, so a relaunch will dial again: said, not hidden.
  const [markOff, setMarkOff] = React.useState<string | null>(null);
  const stateRef = React.useRef(state);
  stateRef.current = state;
  const lockedRef = React.useRef(locked);
  lockedRef.current = locked;
  // The user held the link from the indicator. Unlike a lock it survives the
  // foreground, so only another tap resumes it.
  const [paused, setPaused] = React.useState(false);
  const [App, setApp] = React.useState<React.ComponentType | null>(null);
  const [generation, setGeneration] = React.useState(0);
  const options = React.useRef(dialOptions);
  options.current = dialOptions;
  const appLoader = React.useRef(loadApp);
  appLoader.current = loadApp;
  const mounted = App !== null;
  // Until the app is up, its theme is not there to follow the device's mode.
  useFollowSystemTheme(!mounted);
  const mountedRef = React.useRef(mounted);
  mountedRef.current = mounted;

  const declRef = React.useRef<Promise<LinkDeclaration> | null>(null);
  declRef.current ??= loadLinkDeclaration();
  const decl = declRef.current;
  const [declared, setDeclared] = React.useState<LinkDeclaration | null>(null);
  // Read by listeners that must not re-subscribe when the declaration lands.
  const declaredRef = React.useRef(declared);
  declaredRef.current = declared;
  React.useEffect(() => {
    let on = true;
    void decl.then((d) => {
      if (!on) return;
      setDeclared(d);
      // A stuck close and an unanswered check both mean a link stopped answering,
      // so one declared bound times both. With none declared, neither is timed.
      setNativeCloseBound(d.alive.ok ? d.alive.ms : null);
    });
    return () => {
      on = false;
    };
  }, [decl]);

  // Why this phone's last connection failed, cleared the moment it proves
  // itself, as the desktop clears its own row for this device.
  const [fault, setFault] = React.useState<FaultKind | null>(
    removedBefore ? "removed" : null,
  );
  const faultRef = React.useRef<FaultKind | null>(
    removedBefore ? "removed" : null,
  );
  const noteFault = React.useCallback((kind: FaultKind | null) => {
    if (faultRef.current === kind) return;
    faultRef.current = kind;
    setFault(kind);
  }, []);

  // The last dial's LAN address got "No route to host", which is what iOS says
  // while this app's Local Network permission is off; `appLabel` is this app as
  // Settings lists it.
  const [blocked, setBlocked] = React.useState(false);
  // Why this phone gets no alerts, from the last link's registration; the
  // person may put it away, and the next registration replaces it.
  const [push, setPush] = React.useState<PushNotice | null>(null);
  const pushDenied = push?.kind === "denied";
  const putPushAway = React.useCallback(() => {
    if (push !== null) void keepPushPutAway(pushKey(push));
    setPush(null);
  }, [push]);
  const [appLabel, setAppLabel] = React.useState("Hylla");
  React.useEffect(() => {
    if (!blocked && !pushDenied) return;
    let live = true;
    getName().then(
      (name) => {
        if (live) setAppLabel(name);
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [blocked, pushDenied]);
  const blockedLine = blocked ? localNetworkFix(appLabel) : null;

  // Failed tries in a row, the drop that started them the first, and how many
  // of them the desktop refused. The stop is named for the whole run, so one
  // no after a string of drops still reads as a desktop out of reach.
  const run = React.useRef(FRESH_RUN);
  const client = React.useRef<DesktopClient | null>(null);
  const dialInFlight = React.useRef(false);
  const unlockedDuringDial = React.useRef(false);
  const reconnect = React.useCallback(() => {
    if (dialInFlight.current) return;
    dialInFlight.current = true;
    setGeneration((g) => g + 1);
  }, []);
  const dialNow = React.useCallback(() => {
    if (dialInFlight.current) return;
    run.current = FRESH_RUN;
    reconnect();
  }, [reconnect]);

  // A dial the band's Try again asked for is in flight. It is one try: the
  // phone already spent its declared redials, or was told to stop, and a tap
  // that quietly started minutes of them would take the band, and the way to
  // pair elsewhere, off the screen for all that time.
  const asked = React.useRef(false);
  // The screen lags the tap: the dial effect has started, yet the render that
  // marks it running is still queued. A second tap read from the screen would
  // dial again and drop the first half done, so the tap itself is the mark.
  const tryAgain = React.useCallback(() => {
    if (asked.current) return;
    asked.current = true;
    const now = stateRef.current;
    // A dial a hint started is already running: it becomes the asked one,
    // since restarting it would throw away a handshake half done.
    if (now.kind === "lost" && now.trying === true) {
      setState({ ...now, asked: true });
      return;
    }
    reconnect();
  }, [reconnect]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: generation is the reconnect trigger.
  React.useEffect(() => {
    if (removedRef.current || paused || lockedRef.current) {
      asked.current = false;
    }
    if (removedRef.current) {
      // No link exists, nor will one: what reads through it must not wait
      // for one, as it would on a phone that has not dialled yet.
      setLinkStatus("lost");
      setState((prev) =>
        prev.kind === "lost" && prev.stopped === "removed" ? prev : REMOVED,
      );
      return;
    }
    if (paused) {
      setState({ kind: "paused" });
      return;
    }
    if (lockedRef.current) {
      setState({ kind: "held" });
      return;
    }
    dialInFlight.current = true;
    // The in-flight mark is this effect's own only while its dial runs. Once
    // its link is up, a set mark is the replacement `reconnect` asked for, and
    // that link's drop landing before the replacement's effect must leave it:
    // the retry the drop arms would otherwise dial again beside it.
    let dialling = true;
    let live = true;
    let downHandled = false;
    let dialled: DesktopClient | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const dialStarted = Date.now();
    // A dial that starts on a link the phone already gave up on keeps that
    // state on screen. Replacing it with "connecting" unmounts the title, the
    // button and the way to pair elsewhere for the whole length of a dial,
    // which on a radio is seconds and on a flapping one is over and over.
    // A paused computer holds the dial that waits on it, so that dial runs for
    // nearly the whole pause: the screen goes on saying paused through it.
    setState((prev) =>
      prev.kind === "lost"
        ? { ...prev, trying: true, asked: asked.current }
        : prev.kind === "awaiting"
          ? prev
          : { kind: "connecting" },
    );

    const down = (
      reason: string,
      close: CloseInfo | undefined,
      phone?: PhoneLinkError,
    ) => {
      if (!live || downHandled) return;
      downHandled = true;
      if (dialling) dialInFlight.current = false;
      if (client.current === dialled) client.current = null;
      const unlocked = unlockedDuringDial.current;
      unlockedDuringDial.current = false;
      if (unlocked && phone?.kind === "locked" && !lockedRef.current) {
        dialNow();
        return;
      }
      // A Try again is spent by the one dial it asked for, whatever ends it.
      const once = asked.current;
      asked.current = false;
      const cause = phone ? faultOfPhone(phone.kind) : faultOf(close);
      // The desktop's no is uniform on the wire: a revoked phone, a busy
      // handshake gate, a handshake slower than the desktop's bound and a
      // listener going down all close with the same 4000. One refusal is no
      // evidence this phone was turned away, so it is redialled like a drop.
      // The stop says "refused" only when every failure in the run was one; a
      // run with any other failure in it stops as out of reach.
      const refused = refusedBy(close) && close?.kind !== "desktop-paused";
      if (!refused) noteFault(cause);
      // The computer unpaired this phone, and said so only because this phone
      // proved its key. No redial can change that answer, so none is made:
      // pairing again is the way back, and the band offers it.
      if (phone === undefined && close?.kind === "device-removed") {
        removedRef.current = true;
        setState({ kind: "lost", reason, stopped: "removed" });
        // Kept, so a relaunch says this at once instead of dialling a
        // computer that, with no paired device left, may listen nowhere.
        markRemoved(desktop.fingerprint).catch((e: unknown) => {
          console.error(
            "hylla: that this computer removed this device was not saved:",
            e,
          );
          if (live) {
            setMarkOff(
              `This device could not save that it was removed, so it will try to connect when Hylla opens again. Why: ${message(e)}`,
            );
          }
        });
        return;
      }
      // The computer's owner paused it. Its Resume must reach this phone with
      // nothing tapped here, so a dial goes back to wait on it: the desktop
      // holds a proven dial until it resumes, or tells it again it is paused.
      // Never sooner than the declared first wait from the last dial's start,
      // so a desktop that answers at once is not asked in a tight loop, and
      // never counted against the attempts: the desktop is answering.
      if (phone === undefined && close?.kind === "desktop-paused") {
        void decl.then(({ retry }) => {
          if (!live) return;
          if (!retry.ok) {
            setState({ kind: "lost", reason, stopped: "paused" });
            return;
          }
          run.current = FRESH_RUN;
          setState({ kind: "awaiting" });
          const wait = Math.max(
            0,
            retry.policy.firstMs - (Date.now() - dialStarted),
          );
          timer = setTimeout(() => {
            timer = null;
            if (live) reconnect();
          }, wait);
        });
        return;
      }
      // A phone that cannot start a link, and a desktop whose owner paused it,
      // have settled the question: redialling asks it again. Unlocking, pairing
      // or a person's tap is what changes the answer. A cause the native side
      // could not place stops the schedule too — a link that would not open is
      // not one a timer fixes — but it is named as unplaced rather than pinned
      // on this phone, and a real connectivity change may still dial it.
      if (phone !== undefined || close?.kind === "desktop-paused") {
        setState({
          kind: "lost",
          reason,
          stopped:
            cause === "unknown"
              ? "unknown"
              : phone !== undefined
                ? "phone"
                : "paused",
        });
        return;
      }
      const now = {
        tries: run.current.tries + 1,
        refused: run.current.refused + (refused ? 1 : 0),
      };
      run.current = now;
      const allRefused = now.refused === now.tries;
      void decl.then(({ retry }) => {
        if (!live) return;
        if (!retry.ok) {
          if (allRefused) noteFault(cause);
          setState({
            kind: "lost",
            reason,
            stopped: allRefused ? "refused" : "undeclared",
          });
          return;
        }
        // The person asked for one try, not for the declared redials again:
        // it failed, so the band comes back at once with its way out.
        const wait = once ? null : retryDelay(retry.policy, now.tries);
        if (wait === null) {
          if (allRefused) noteFault(cause);
          setState({
            kind: "lost",
            reason,
            stopped: allRefused ? "refused" : "unreachable",
          });
          return;
        }
        setState({ kind: "retrying", reason });
        timer = setTimeout(() => {
          timer = null;
          if (live) reconnect();
        }, wait);
      });
    };

    (async () => {
      dialled = await dialDesktop(options.current);
      if (!live) {
        dialled.close();
        return;
      }
      const link = dialled;
      setState((prev) =>
        prev.kind === "connecting" ? { ...prev, admitted: true } : prev,
      );
      installRpcLink(link);
      client.current = link;
      void registerPush(link)
        .then(pushToShow)
        .then((notice) => {
          if (live) setPush(notice);
        });
      link.onClose((reason) => down(reason.message, reason.close));
      // Before the app first draws: its first screen names the computer as
      // the computer names itself, never "your computer".
      // `learnComputerNameWithin` says how long that is waited for.
      if (!mountedRef.current) {
        const { alive } = await decl;
        if (!live) return;
        await learnComputerNameWithin(desktop.fingerprint, alive);
        // A link that dropped while the name was asked drew nothing yet: the
        // next dial asks again, and the phone keeps saying it is connecting.
        if (link.closed) return;
      }
      if (!live) return;
      if (!mountedRef.current) {
        const DesktopApp = await appLoader.current();
        if (!live) return;
        setApp(() => DesktopApp);
      }
      if (live && !link.closed) {
        dialling = false;
        dialInFlight.current = false;
        unlockedDuringDial.current = false;
        asked.current = false;
        run.current = FRESH_RUN;
        noteFault(null);
        setBlocked(false);
        setState({ kind: "live", route: link.route });
        // Where to dial next time, as the desktop lists it for this phone now:
        // a network added on the computer reaches the phone with no re-pairing.
        void refreshRoutes(link).catch((e: unknown) => {
          console.warn(
            "hylla: the desktop's addresses for this device were not updated:",
            message(e),
          );
        });
      }
    })().catch((e: unknown) => {
      // The dial itself failed, so there is no link: what reads through one
      // says so, as it does after a link drops.
      if (live && dialled === null) setLinkStatus("lost");
      if (live) setBlocked(e instanceof LocalNetworkDialError);
      if (e instanceof PhoneDialError) down(message(e), e.close, e.phoneFault);
      else down(message(e), e instanceof ConnectionError ? e.close : undefined);
      dialled?.close();
    });
    return () => {
      live = false;
      dialInFlight.current = false;
      unlockedDuringDial.current = false;
      if (timer !== null) clearTimeout(timer);
      if (client.current === dialled) client.current = null;
      dialled?.close();
    };
  }, [desktop.host, desktop.fingerprint, generation, paused, noteFault]);
  // A link up after the app drew, as after a cold start over the saved board,
  // keeps the name the computer says too.
  React.useEffect(() => {
    if (state.kind === "live") void learnComputerName(desktop.fingerprint);
  }, [state.kind, desktop.fingerprint]);

  // A cold start with the desktop away: once a dial has failed, the App
  // mounts over the board saved on this device, which says it is the saved
  // one and turns changes off. It stays mounted, and the next live link
  // brings it up to date, as after any drop.
  const savedLoader = React.useRef(savedBoard);
  savedLoader.current = savedBoard;
  const offlineAsked = React.useRef(false);
  const dialFailed = state.kind === "retrying" || state.kind === "lost";
  React.useEffect(() => {
    if (!dialFailed || mounted || offlineAsked.current) return;
    // Asked once per run of failed dials, and not called off when the next
    // redial starts: that is exactly while the saved board is wanted.
    offlineAsked.current = true;
    void (async () => {
      if (!(await savedLoader.current())) {
        offlineAsked.current = false;
        return;
      }
      const DesktopApp = await appLoader.current();
      if (!mountedRef.current) setApp(() => DesktopApp);
    })().catch((e: unknown) => {
      offlineAsked.current = false;
      console.error("hylla: the saved board could not be shown:", e);
    });
  }, [dialFailed, mounted]);

  // A terminal that says it is not live offers Reconnect: a person's word, as
  // the band's own button is. Never while locked: a dial does not get a phone
  // out of its lock, and asking would put "Locked" over what the screen says.
  // On a link the user holds it lifts the hold, as Resume does: the person
  // asking to reconnect is the one who held it.
  const pausedRef = React.useRef(paused);
  pausedRef.current = paused;
  React.useEffect(
    () =>
      onRedialRequest(() => {
        if (lockedRef.current) return;
        if (pausedRef.current) {
          run.current = FRESH_RUN;
          setPaused(false);
          return;
        }
        dialNow();
      }),
    [dialNow],
  );

  // The unlock itself is the user's act: a link the lock held back, or one the
  // native lock closed, dials on it.
  const wasLocked = React.useRef(locked);
  React.useEffect(() => {
    const unlocked = wasLocked.current && !locked;
    wasLocked.current = locked;
    if (unlocked && stateRef.current.kind !== "live") {
      if (dialInFlight.current) unlockedDuringDial.current = true;
      else dialNow();
    }
  }, [locked, dialNow]);

  // Per link, so a link replaced with its check still out never silences the
  // check of the link that replaced it.
  const checking = React.useRef(new WeakSet<DesktopClient>());

  /**
   * A link that looks up but misses the declared bound is redialled, not
   * trusted. With no bound there is nothing to miss: the link stands, labelled.
   * One question at a time per link: only the answer to the one out can say more.
   */
  const checkAlive = React.useCallback(() => {
    const link = client.current;
    if (link === null || checking.current.has(link)) return;
    checking.current.add(link);
    const check = decl.then(async ({ alive }) => {
      // No bound, no check, and no redial either. An unbounded ask never settles
      // on the very suspend this exists to catch — the socket stays up and
      // nothing answers — and a hung check is a silent failure, the worst kind.
      // Redialling instead destroys working links to escape unverifiable ones,
      // on a hint that fires every app switch, costing every mirrored session a
      // reattach; with no redial budget declared either it ends at Disconnected
      // with nothing dialling. The band says the phone cannot tell, and its
      // button is the route out for the whole time that lasts.
      if (!alive.ok) return;
      const answered = await answersWithin(
        () => link.invoke("remote_sessions"),
        alive.ms,
      );
      // A replaced link's check reads as a miss too, and that link still owes its
      // sealed close. The live one may be stuck, with the redial queued behind it,
      // so only the abandon can free the way.
      if (!answered && client.current === link) {
        link.abandon();
        reconnect();
      }
    });
    void check.finally(() => checking.current.delete(link));
  }, [decl, reconnect]);

  // The app coming back to the front and the network coming back both say a
  // dial may be worth trying now. Neither is the person asking: only the tap on
  // the banner's button is, and only it starts the declared attempts over.
  React.useEffect(() => {
    const wake = () => {
      if (document.visibilityState === "hidden" || paused || locked) return;
      const now = stateRef.current;
      if (now.kind === "live") {
        checkAlive();
        return;
      }
      // A dial already waits on the paused computer, or is about to.
      if (now.kind === "awaiting") return;
      // A desktop that answered no, and a phone that cannot dial at all, have
      // settled the question: letting a hint decide would redial a revoked
      // phone on every app switch, which is exactly the asking a revocation
      // exists to stop. So has a phone with no usable redial budget, and that
      // half is read from the DECLARATION rather than from `stopped`: a cause
      // the native side could not place lands on `unknown` whatever the user
      // declared, so a state test lets a hint dial under the very banner saying
      // auto-reconnect is off. A declaration not read yet counts as no budget —
      // the declared retries run regardless and the button is always there, so
      // waiting costs one early dial. No hint unlocks a phone, pairs it, or
      // declares a budget.
      const answered =
        declaredRef.current?.retry.ok !== true ||
        (now.kind === "lost" &&
          (now.stopped === "refused" ||
            now.stopped === "removed" ||
            now.stopped === "paused" ||
            now.stopped === "phone"));
      if (answered) return;
      // A hint landing on a dial that is still in flight must not restart it.
      // The abandoned dial is closed before it can fail, so it never reaches
      // the failure count, and a radio flapping faster than a handshake settles
      // buys redials the declared attempts never bounded. A hint costs at most
      // one dial and never resets the declared count, which is what keeps
      // `link.retry_attempts` meaningful.
      const dialling =
        now.kind === "connecting" ||
        (now.kind === "lost" && now.trying === true);
      if (dialling) return;
      reconnect();
    };
    // BOTH ARE HINTS, which is all either platform event promises. MDN states
    // `navigator.onLine` is "inherently unreliable" and that features must not
    // be disabled on it
    // (developer.mozilla.org/en-US/docs/Web/API/Navigator/onLine), and iOS
    // fires `visibilitychange` on every app switch, so reading it as a
    // deliberate open hands the phone a fresh budget per switch and leaves
    // `link.retry_attempts` bounding nothing. Nothing here waits on either —
    // the declared retries run regardless and the button is always the certain
    // route back, so an event that never fires costs an early dial and nothing
    // else.
    document.addEventListener("visibilitychange", wake);
    window.addEventListener("online", wake);
    return () => {
      document.removeEventListener("visibilitychange", wake);
      window.removeEventListener("online", wake);
    };
  }, [paused, locked, checkAlive, reconnect]);

  // Leaving Wi-Fi, coming home, Tailscale going up or down: each changes where
  // this phone would leave from to reach the desktop, and a fresh dial then
  // takes the fastest network that is there now, home Wi-Fi first. Watched
  // while a link is up or being redialled; a look reads the routing table only.
  const [pathOff, setPathOff] = React.useState<string | null>(null);
  const watching =
    (state.kind === "live" || state.kind === "retrying") && !paused && !locked;
  React.useEffect(() => {
    if (!watching) return;
    let on = true;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let baseline: string | null = null;
    void decl.then(({ path }) => {
      if (!on || !path.ok) return;
      const look = async (): Promise<void> => {
        if (!on) return;
        if (document.visibilityState !== "hidden") {
          let now: string;
          try {
            now = await linkPath();
          } catch (e) {
            if (on) setPathOff(message(e));
            return;
          }
          if (!on) return;
          if (baseline !== null && now !== baseline) {
            reconnect();
            return;
          }
          baseline = now;
        }
        timer = setTimeout(() => void look(), path.ms);
      };
      void look();
    });
    return () => {
      on = false;
      if (timer !== null) clearTimeout(timer);
    };
  }, [watching, decl, reconnect]);

  const everLive = React.useRef(false);
  if (state.kind === "live") everLive.current = true;
  // The dot and the band read this one value, so neither can say a thing the
  // other contradicts.
  const noCheck = declared?.alive.ok === false ? declared.alive.problem : null;
  // A phone pins ONE desktop, so the address answers a question nobody asked
  // and pushes the state itself — the only thing the dot exists to say — past
  // the truncation. It stays one tap away, in the detail below.
  const [linkState, tone] = dotOf(state, everLive.current, noCheck === null);
  const reason =
    state.kind === "lost" || state.kind === "retrying" ? state.reason : null;
  // Plain words first, the link's own wording under them: the detail panel is
  // the more-on-request surface, so it owes both and in that order.
  const why = faultText(fault);

  const actions = [
    state.kind === "paused"
      ? {
          label: "Resume",
          onClick: () => {
            run.current = FRESH_RUN;
            setPaused(false);
          },
        }
      : { label: "Pause", onClick: () => setPaused(true) },
    ...(onForget
      ? [{ label: "Forget computer", onClick: onForget, destructive: true }]
      : []),
  ];

  const retryOff = declared?.retry.ok === false ? declared.retry.problem : null;
  // A check is about a link there is, and only an open one is: elsewhere the
  // line is red about a socket that does not exist. This gates the band's
  // button too, and a lost link wants no second one — the band directly above
  // already offers the way back. A redial budget is read where a redial would
  // happen, so that half stands in every state.
  const aliveOff = state.kind === "live" ? noCheck : null;
  // One line per half that is off, so the user reads what stopped rather than
  // which key names it first — except where an unreadable store hands both
  // halves the same cause, and printing it twice is the wall of text a phone
  // banner can least afford.
  // Network switching is read where a switch would happen: on a link that is
  // up or being redialled.
  const switchOff = watching
    ? (pathOff ?? (declared?.path.ok === false ? declared.path.problem : null))
    : null;
  const off = [
    ...(retryOff !== null && retryOff === aliveOff
      ? ["Auto-reconnect and link checks are both off.", `Why: ${retryOff}.`]
      : [
          retryOff === null ? null : `Auto-reconnect is off: ${retryOff}.`,
          aliveOff === null ? null : `Link checks are off: ${aliveOff}.`,
        ]),
    switchOff === null || switchOff === retryOff
      ? null
      : `Switching between Wi-Fi and Tailscale is off: ${switchOff}.`,
  ].filter((line): line is string => line !== null);

  // The line and its way out are one thing: naming a link the phone cannot
  // verify without offering the redial that escapes it leaves the user red they
  // cannot act on.
  const offerReconnect = aliveOff !== null;
  const body = bodyOf(state);
  const waitingForComputer =
    !App &&
    ((state.kind === "connecting" && !state.admitted) ||
      state.kind === "retrying");
  const [slowReply, setSlowReply] = React.useState(false);
  React.useEffect(() => {
    if (!waitingForComputer) {
      setSlowReply(false);
      return;
    }
    const timer = window.setTimeout(() => setSlowReply(true), 3000);
    return () => window.clearTimeout(timer);
  }, [waitingForComputer]);
  const lost = React.useSyncExternalStore(onLinkNotices, linkNotices);
  const done = React.useSyncExternalStore(onLinkInfos, linkInfos);

  const routeLine =
    state.kind === "live" && state.route !== null
      ? ROUTE_LINE[state.route]
      : null;
  const detail = [
    `Encrypted link to ${desktop.host}`,
    ...(routeLine ? [routeLine] : []),
    desktop.fingerprint,
    ...(state.kind === "held" ? [UNLOCK] : []),
    ...(state.kind === "awaiting" ? [AWAITING] : []),
    ...(why ? [why] : []),
    ...(blockedLine ? [blockedLine] : []),
    ...(reason ? [`The link said: ${reason}`] : []),
  ];
  // The sidebar shows the link, its key, Pause and Forget.
  // The lines are compared as text, so a render that changes nothing tells
  // the sidebar nothing.
  const latest = React.useRef({ detail, actions });
  latest.current = { detail, actions };
  const detailKey = detail.join("\n");
  const pausedNow = state.kind === "paused";
  // biome-ignore lint/correctness/useExhaustiveDependencies: detailKey and pausedNow stand for the lines and the actions.
  React.useEffect(() => {
    setLinkPanel({
      tone,
      label: linkState,
      detail: latest.current.detail,
      actions: latest.current.actions,
    });
  }, [tone, linkState, detailKey, pausedNow]);
  React.useEffect(() => () => setLinkPanel(null), []);

  // A stopped link is said once, by its band, which carries the way back;
  // the dot's row and the terminal's own Reconnect stay quiet meanwhile.
  // Said in the band's own commit, before paint: a passive effect runs in a
  // later task, so a busy phone would paint the band and the terminal's
  // Reconnect together, saying the drop twice.
  const band = state.kind === "lost";
  React.useLayoutEffect(() => {
    setLinkBandShown(band);
    return () => setLinkBandShown(false);
  }, [band]);
  const removed = state.kind === "lost" && state.stopped === "removed";
  React.useLayoutEffect(() => {
    setLinkRemoved(removed);
    return () => setLinkRemoved(false);
  }, [removed]);
  // Nothing shows while the link is up: the app is the
  // proof. Every other state keeps its line until the app is up.
  const rowShown = !band && !(tone === "live" && App !== null);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {rowShown ? (
        <div
          role="status"
          aria-label="Encrypted link"
          data-link-row
          data-link-place
          data-link-tone={tone}
          className="flex shrink-0 items-center justify-center px-3"
        >
          <LinkDot
            tone={tone}
            label={linkState}
            detail={detail}
            actions={actions}
            touch
          />
        </div>
      ) : null}
      {band ? (
        <div
          role="alert"
          data-tone="error"
          data-link-band
          className="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-1.5 bg-destructive/15 px-4 py-1.5 text-body"
        >
          {/* One line with its way back where there is room; where there is
              not, as at a big text size or beside a second button, the
              buttons drop under the words rather than squeeze them. */}
          {/* The band carries the dot and says the drop once: its words are
              the dot's, and a tap on them opens the same detail, Pause and
              Forget, in place. */}
          <span
            data-link-place
            className="flex min-w-0 flex-1 basis-[12rem] flex-col items-start"
          >
            <LinkDot
              tone={tone}
              label={faultTitle(fault) ?? STOPPED_TITLE[state.stopped]}
              detail={detail}
              actions={actions}
              touch
              align="start"
              strong
            />
            {blockedLine ? <span className="px-1.5">{blockedLine}</span> : null}
            {markOff ? <span className="px-1.5">{markOff}</span> : null}
          </span>
          {/* Unpaired, a dial can only be told so again: pairing is the one way back. */}
          {state.stopped === "removed" ? (
            onPairAgain ? (
              <Button size="touch" onClick={onPairAgain}>
                Pair again
              </Button>
            ) : null
          ) : (
            // Kept mounted through its own try, so focus stays where the
            // person tapped, and said to be running so a second tap is not
            // wondered about. Its words say it is busy, so it keeps the full
            // fill: the default fade drops the label below AA.
            <Button
              size="touch"
              onClick={tryAgain}
              aria-disabled={state.asked === true ? true : undefined}
              className="aria-disabled:opacity-100"
            >
              {state.asked === true ? "Trying again…" : "Try again"}
            </Button>
          )}
          {/* A computer that removed this phone while it was away cannot say
              so, and this band's words then name pairing again as the way
              back: the button says the same. A saved board under the band is
              read-only, so the button is no wrong reach there; only tabs a
              live link brought up this launch keep it off. */}
          {(!everLive.current || state.stopped === "refused") &&
          onPairAgain &&
          state.stopped !== "removed" ? (
            <Button size="touch" variant="outline" onClick={onPairAgain}>
              Pair again
            </Button>
          ) : null}
        </div>
      ) : null}
      {/* Both bands share one tone, so without an edge between them a lost link
          and an unusable setting run together into one block. */}
      {off.length > 0 ? (
        <div
          role="alert"
          data-tone="error"
          className="flex shrink-0 items-center gap-2 border-destructive/40 border-t bg-destructive/15 px-3 py-1 text-body"
        >
          <div className="min-w-0 flex-1">
            {off.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </div>
          {offerReconnect ? (
            <Button size="touch" onClick={dialNow}>
              Reconnect
            </Button>
          ) : null}
        </div>
      ) : null}
      {/* Stays through the link coming back: that is when the reader looks for
          what they typed, so only they take it down. */}
      {lost.length > 0 ? (
        <div
          role="alert"
          data-tone="error"
          className="flex shrink-0 items-center gap-2 border-destructive/40 border-t bg-destructive/15 px-3 py-1 text-body"
        >
          <div className="min-w-0 flex-1">
            {lost.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </div>
          <Button variant="outline" size="touch" onClick={clearLinkNotices}>
            Dismiss
          </Button>
        </div>
      ) : null}
      {/* What the person did, reported: no fault, so not red and not under
          the errors' Dismiss. */}
      {done.length > 0 ? (
        <div
          role="status"
          data-tone="info"
          className="flex shrink-0 items-center gap-2 border-t bg-muted px-3 py-1 text-body"
        >
          <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            {done.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </div>
          <Button variant="outline" size="touch" onClick={clearLinkInfos}>
            Dismiss
          </Button>
        </div>
      ) : null}
      {/* The person's own no is their choice, so it is a hint, not an error. */}
      {push?.kind === "denied" ? (
        <div
          role="status"
          aria-label="Notifications"
          className="flex shrink-0 items-center gap-2 border-t bg-muted px-3 py-1 text-body"
        >
          <p className="min-w-0 flex-1">
            Notifications are off. Turn them on in Settings &gt; Notifications
            &gt; {appLabel}.
          </p>
          <Button variant="outline" size="touch" onClick={putPushAway}>
            Dismiss
          </Button>
        </div>
      ) : null}
      {push?.kind === "failed" ? (
        <div
          role="alert"
          aria-label="Notifications"
          data-tone="error"
          className="flex shrink-0 items-center gap-2 border-destructive/40 border-t bg-destructive/15 px-3 py-1 text-body"
        >
          <div className="min-w-0 flex-1">
            <p>
              Notifications are off: this device could not be set up for them.
            </p>
            <p>Why: {push.why}</p>
          </div>
          <Button variant="outline" size="touch" onClick={putPushAway}>
            Dismiss
          </Button>
        </div>
      ) : null}
      {App ? (
        <div
          data-phone-frame
          className="relative min-h-0 flex-1 overflow-hidden"
        >
          <AppCrash>
            <App />
          </AppCrash>
        </div>
      ) : body === null ? null : (
        <div className="space-y-2 p-4 text-body">
          <p className="text-muted-foreground">{body}</p>
          {slowReply && waitingForComputer ? (
            <p role="status">
              Waiting for your saved computer to answer. It may not be
              listening, or it may have removed this device. You can keep
              waiting, pair again, or forget this computer.
            </p>
          ) : null}
          {state.kind === "connecting" ||
          state.kind === "retrying" ||
          state.kind === "awaiting" ? (
            <div className="flex flex-wrap gap-2">
              {onPairAgain && (
                <Button size="touch" onClick={onPairAgain}>
                  Pair again
                </Button>
              )}
              {onForget && (
                <Button size="touch" variant="outline" onClick={onForget}>
                  Forget this computer
                </Button>
              )}
            </div>
          ) : null}
        </div>
      )}
    </div>
  );
}
