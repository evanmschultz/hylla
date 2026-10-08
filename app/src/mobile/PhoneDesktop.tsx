import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { FoldedLink, useLinkFolded } from "@/devOptions/UiOptionParts";
import { setLinkInfo, useUiOptions } from "@/devOptions/uiOptions";
import { initLaunchDir } from "@/lib/launchDir";
import { ConnectionError } from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import { LinkDot, type LinkTone } from "@/lib/remote/LinkDot";
import {
  clearLinkNotices,
  linkNotices,
  onLinkNotices,
  onRedialRequest,
  setLinkBandShown,
} from "@/lib/remote/linkStatus";
import type { PhoneLinkError } from "@/lib/remote/nativeLink";
import type { RpcClient } from "@/lib/remote/rpcClient";
import { getName } from "@tauri-apps/api/app";
import * as React from "react";
import {
  type DialOptions,
  dialDesktop,
  LocalNetworkDialError,
  PhoneDialError,
} from "./desktopLink";
import { installRpcLink } from "./ipc/link";
import {
  type FaultKind,
  faultOf,
  faultOfPhone,
  faultText,
  faultTitle,
} from "./lastFault";
import { loadLinkDeclaration } from "./phoneStore";
import {
  answersWithin,
  type LinkDeclaration,
  refusedBy,
  retryDelay,
} from "./reconnect";

/**
 * Why the phone stopped dialling by itself: the desktop is not answering, its
 * owner paused or refused this phone, this phone cannot start a link at all, the
 * cause could not be placed, or no reconnect bounds are declared.
 */
type Stopped =
  | "unreachable"
  | "paused"
  | "refused"
  | "phone"
  | "unknown"
  | "undeclared";

type Link =
  | { kind: "held" }
  | { kind: "paused" }
  | { kind: "connecting" }
  | { kind: "live" }
  /** Down, with a redial already scheduled inside the declared bounds. */
  | { kind: "retrying"; reason: string }
  /**
   * Stopped trying by itself. `trying` marks a dial running on top of that: the
   * banner and its button stay on screen, since an attempt nobody asked for
   * must never take away the one certain route back while it runs.
   */
  | { kind: "lost"; reason: string; stopped: Stopped; trying?: boolean };

type Props = {
  /** The pinned desktop; the native link dials it, this side only names it. */
  desktop: { host: string; fingerprint: string };
  onForget?: () => void;
  dialOptions?: DialOptions;
  /** The phone is locked: no dial starts, since the native gate would refuse it. */
  locked?: boolean;
  /** Test seam: the declared link bounds, in place of the phone store. */
  loadDeclared?: () => Promise<LinkDeclaration>;
  /** Test seam: the App mounted on the first live link, in place of the desktop's own. */
  loadApp?: () => Promise<React.ComponentType>;
};

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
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
          <AlertTitle>The desktop app failed on the phone</AlertTitle>
          <AlertDescription>{message(this.state.error)}</AlertDescription>
        </Alert>
      </div>
    );
  }
}

const STOPPED_TITLE: Record<Stopped, string> = {
  unreachable: "Can't reach the desktop",
  paused: "The desktop paused this link",
  refused: "The desktop refused this phone",
  phone: "This phone can't start the link",
  unknown: "The link stopped",
  undeclared: "Lost the desktop",
};

/**
 * The way out of a hold is the lock on this phone, so the line names the act
 * rather than offering a button that cannot perform it.
 */
const UNLOCK = "Unlock this phone to connect.";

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
    return canCheck ? ["Connected", "live"] : ["Unverified", "waiting"];
  }
  if (state.kind === "held") return ["Locked", "off"];
  if (state.kind === "paused") return ["Paused", "off"];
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
    case "paused":
      return "The link is on hold. Resume it from the dot above.";
    default:
      return "Connecting to desktop...";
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
 * never answered, or its owner said no, and a refusal is never retried without
 * a person asking — and on an open link no declared bound can verify.
 */
export function PhoneDesktop({
  desktop,
  onForget,
  dialOptions,
  locked = false,
  loadDeclared = loadLinkDeclaration,
  loadApp = loadDesktopApp,
}: Props): React.ReactElement {
  const [state, setState] = React.useState<Link>({ kind: "connecting" });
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
  const mountedRef = React.useRef(mounted);
  mountedRef.current = mounted;

  const declRef = React.useRef<Promise<LinkDeclaration> | null>(null);
  declRef.current ??= loadDeclared();
  const decl = declRef.current;
  const [declared, setDeclared] = React.useState<LinkDeclaration | null>(null);
  // Read by listeners that must not re-subscribe when the declaration lands.
  const declaredRef = React.useRef(declared);
  declaredRef.current = declared;
  React.useEffect(() => {
    let on = true;
    void decl.then((d) => {
      if (on) setDeclared(d);
    });
    return () => {
      on = false;
    };
  }, [decl]);

  // Why this phone's last connection failed, cleared the moment it proves
  // itself, as the desktop clears its own row for this device.
  const [fault, setFault] = React.useState<FaultKind | null>(null);
  const faultRef = React.useRef<FaultKind | null>(null);
  const noteFault = React.useCallback((kind: FaultKind | null) => {
    if (faultRef.current === kind) return;
    faultRef.current = kind;
    setFault(kind);
  }, []);

  // The last dial's LAN address got "No route to host", which is what iOS says
  // while this app's Local Network permission is off; `appLabel` is this app as
  // Settings lists it.
  const [blocked, setBlocked] = React.useState(false);
  const [appLabel, setAppLabel] = React.useState("Hylla");
  React.useEffect(() => {
    if (!blocked) return;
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
  }, [blocked]);
  const blockedLine = blocked
    ? `Turn on Local Network for ${appLabel} in iPhone Settings.`
    : null;

  // Failed tries in a row; the drop that started them is the first.
  const failures = React.useRef(0);
  const client = React.useRef<RpcClient | null>(null);
  const reconnect = React.useCallback(() => setGeneration((g) => g + 1), []);
  const dialNow = React.useCallback(() => {
    failures.current = 0;
    reconnect();
  }, [reconnect]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: generation is the reconnect trigger.
  React.useEffect(() => {
    if (paused) {
      setState({ kind: "paused" });
      return;
    }
    if (lockedRef.current) {
      setState({ kind: "held" });
      return;
    }
    let live = true;
    let dialled: RpcClient | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    // A dial that starts on a link the phone already gave up on keeps that
    // state on screen. Replacing it with "connecting" unmounts the title, the
    // button and the way to pair elsewhere for the whole length of a dial,
    // which on a radio is seconds and on a flapping one is over and over.
    setState((prev) =>
      prev.kind === "lost" ? { ...prev, trying: true } : { kind: "connecting" },
    );

    const down = (
      reason: string,
      close: CloseInfo | undefined,
      phone?: PhoneLinkError,
    ) => {
      if (!live) return;
      if (client.current === dialled) client.current = null;
      const cause = phone ? faultOfPhone(phone.kind) : faultOf(close);
      noteFault(cause);
      // A phone that cannot start a link, and a desktop that answered no, have
      // both settled the question: redialling asks it again. Unlocking, pairing
      // or a person's tap is what changes the answer. A cause the native side
      // could not place stops the schedule too — a link that would not open is
      // not one a timer fixes — but it is named as unplaced rather than pinned
      // on this phone, and a real connectivity change may still dial it.
      if (phone !== undefined || refusedBy(close)) {
        setState({
          kind: "lost",
          reason,
          stopped:
            cause === "unknown"
              ? "unknown"
              : phone !== undefined
                ? "phone"
                : close?.kind === "desktop-paused"
                  ? "paused"
                  : "refused",
        });
        return;
      }
      failures.current += 1;
      const tries = failures.current;
      void decl.then(({ retry }) => {
        if (!live) return;
        if (!retry.ok) {
          setState({ kind: "lost", reason, stopped: "undeclared" });
          return;
        }
        const wait = retryDelay(retry.policy, tries);
        if (wait === null) {
          setState({ kind: "lost", reason, stopped: "unreachable" });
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
      installRpcLink(link);
      client.current = link;
      link.onClose((reason) => down(reason.message, reason.close));
      if (!mountedRef.current) {
        const DesktopApp = await appLoader.current();
        if (!live) return;
        setApp(() => DesktopApp);
      }
      if (live && !link.closed) {
        failures.current = 0;
        noteFault(null);
        setBlocked(false);
        setState({ kind: "live" });
      }
    })().catch((e: unknown) => {
      if (live) setBlocked(e instanceof LocalNetworkDialError);
      return e instanceof PhoneDialError
        ? down(message(e), e.close, e.phoneFault)
        : down(message(e), e instanceof ConnectionError ? e.close : undefined);
    });
    return () => {
      live = false;
      if (timer !== null) clearTimeout(timer);
      if (client.current === dialled) client.current = null;
      dialled?.close();
    };
  }, [desktop.host, desktop.fingerprint, generation, paused, noteFault]);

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
          failures.current = 0;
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
    if (unlocked && stateRef.current.kind !== "live") dialNow();
  }, [locked, dialNow]);

  /**
   * A link that looks up but misses the declared bound is redialled, not
   * trusted. With no bound there is nothing to miss: the link stands, labelled.
   */
  const checkAlive = React.useCallback(() => {
    const link = client.current;
    if (link === null) return;
    void decl.then(async ({ alive }) => {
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
      if (!answered && client.current === link) reconnect();
    });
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
            failures.current = 0;
            setPaused(false);
          },
        }
      : { label: "Pause", onClick: () => setPaused(true) },
    ...(onForget
      ? [{ label: "Forget desktop", onClick: onForget, destructive: true }]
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
  const off =
    retryOff !== null && retryOff === aliveOff
      ? ["Auto-reconnect and link checks are both off.", `Why: ${retryOff}.`]
      : [
          retryOff === null ? null : `Auto-reconnect is off: ${retryOff}.`,
          aliveOff === null ? null : `Link checks are off: ${aliveOff}.`,
        ].filter((line): line is string => line !== null);

  // The line and its way out are one thing: naming a link the phone cannot
  // verify without offering the redial that escapes it leaves the user red they
  // cannot act on.
  const offerReconnect = aliveOff !== null;
  const body = bodyOf(state);
  const lost = React.useSyncExternalStore(onLinkNotices, linkNotices);

  const detailLines = [
    `Encrypted link to ${desktop.host}`,
    desktop.fingerprint,
    ...(state.kind === "held" ? [UNLOCK] : []),
    ...(why ? [why] : []),
    ...(blockedLine ? [blockedLine] : []),
    ...(reason ? [`The link said: ${reason}`] : []),
  ];
  // THROWAWAY (dev options build): B picks how the Connected indicator shows.
  // B1 keeps today's strip; B2 folds it into the screen's header row; B3
  // shows it only while the link is not up. Its detail reads as words: the
  // key in groups that wrap between groups, never mid-string, and no raw
  // address (the phone pins one desktop, so naming it says nothing).
  const uiOpt = useUiOptions();
  const optionDetail = [
    "Encrypted link to your computer.",
    `Key: ${desktop.fingerprint.split(":").join(" ")}`,
    ...detailLines.slice(2),
  ];
  const latestLink = React.useRef({ optionDetail, actions });
  latestLink.current = { optionDetail, actions };
  const detailKey = optionDetail.join("\n");
  // biome-ignore lint/correctness/useExhaustiveDependencies: detailKey stands for the lines.
  React.useEffect(() => {
    if (uiOpt === null) return;
    setLinkInfo({
      tone,
      label: linkState,
      detail: latestLink.current.optionDetail,
      actions: latestLink.current.actions,
    });
  }, [uiOpt, tone, linkState, detailKey]);
  const folded = useLinkFolded();
  // A stopped link is said once, by the band: its words are the dot's words,
  // and the dot rides in it, so the row above would only say it again.
  const lostBand = state.kind === "lost";
  React.useEffect(() => {
    setLinkBandShown(lostBand);
    return () => setLinkBandShown(false);
  }, [lostBand]);
  const rowHidden =
    lostBand ||
    (uiOpt !== null &&
      App !== null &&
      ((uiOpt.B === 2 && folded) || (uiOpt.B === 3 && tone === "live")));
  const detail = uiOpt === null ? detailLines : optionDetail;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {uiOpt !== null && uiOpt.B === 2 && !lostBand ? <FoldedLink /> : null}
      <div
        role="status"
        aria-label="Encrypted link"
        data-link-row
        data-link-tone={tone}
        className={`${rowHidden ? "hidden" : "flex"} shrink-0 flex-col items-center px-3`}
      >
        <LinkDot
          tone={tone}
          label={linkState}
          detail={detail}
          actions={actions}
          touch
          inline="center"
        />
      </div>
      {state.kind === "lost" ? (
        <div
          role="alert"
          data-tone="error"
          data-link-tone={tone}
          className="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-1 bg-destructive/15 px-3 py-1 text-[0.8125rem]"
        >
          {/* The dot and its words, tappable for the detail, then the one
              way back. Wraps rather than squeezes: at a big text size the
              button drops under the words. */}
          <span className="flex min-w-0 flex-1 basis-[12rem] flex-col items-start">
            <LinkDot
              tone={tone}
              label={faultTitle(fault) ?? STOPPED_TITLE[state.stopped]}
              detail={detail}
              actions={actions}
              touch
              inline="start"
              strong
            />
            {blockedLine ? <span className="px-1.5">{blockedLine}</span> : null}
          </span>
          <Button size="touch" onClick={dialNow}>
            Try again
          </Button>
          {!mounted && onForget ? (
            <Button size="touch" variant="outline" onClick={onForget}>
              Pair with a different desktop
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
          className="flex shrink-0 items-center gap-2 border-destructive/40 border-t bg-destructive/15 px-3 py-1 text-xs"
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
          className="flex shrink-0 items-center gap-2 border-destructive/40 border-t bg-destructive/15 px-3 py-1 text-xs"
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
        <p className="p-4 text-sm text-muted-foreground">{body}</p>
      )}
    </div>
  );
}
