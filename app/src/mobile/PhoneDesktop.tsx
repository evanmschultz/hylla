import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { initLaunchDir } from "@/lib/launchDir";
import { ConnectionError } from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import { LinkDot, type LinkTone } from "@/lib/remote/LinkDot";
import type { PhoneLinkError } from "@/lib/remote/nativeLink";
import type { RpcClient } from "@/lib/remote/rpcClient";
import * as React from "react";
import { type DialOptions, dialDesktop, PhoneDialError } from "./desktopLink";
import { installRpcLink } from "./ipc/link";
import {
  type FaultKind,
  faultOf,
  faultOfPhone,
  faultText,
  faultTitle,
} from "./lastFault";
import { loadRetryDeclaration } from "./phoneStore";
import {
  answersWithin,
  type RetryDeclaration,
  refusedBy,
  retryDelay,
} from "./reconnect";

/**
 * Why the phone stopped dialling by itself: the desktop is not answering, its
 * owner paused or refused this phone, this phone cannot start a link at all, or
 * no reconnect bounds are declared.
 */
type Stopped = "unreachable" | "paused" | "refused" | "phone" | "undeclared";

type Link =
  | { kind: "held" }
  | { kind: "paused" }
  | { kind: "connecting" }
  | { kind: "live" }
  /** Down, with a redial already scheduled inside the declared bounds. */
  | { kind: "retrying"; reason: string }
  | { kind: "lost"; reason: string; stopped: Stopped };

type Props = {
  /** The pinned desktop; the native link dials it, this side only names it. */
  desktop: { host: string; fingerprint: string };
  onForget?: () => void;
  dialOptions?: DialOptions;
  /** The phone is locked: no dial starts, since the native gate would refuse it. */
  locked?: boolean;
  /** Test seam: the declared reconnect bounds, in place of the phone store. */
  loadRetry?: () => Promise<RetryDeclaration>;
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
  undeclared: "Lost the desktop",
};

/**
 * The phone's boot after pairing: every desktop command rides the paired link,
 * and the desktop's own App is what renders. It mounts once, on the first live
 * link, and stays mounted across drops so a reconnect keeps the phone's tabs.
 *
 * Open means connected. A drop redials by itself within the declared bounds;
 * the app coming back to the front, or the network coming back, dials at once
 * and checks that a link which looks up still answers. A button appears only
 * once the phone has stopped trying: the desktop never answered, or its owner
 * said no — and a refusal is never retried without a person asking.
 */
export function PhoneDesktop({
  desktop,
  onForget,
  dialOptions,
  locked = false,
  loadRetry = loadRetryDeclaration,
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

  const retryRef = React.useRef<Promise<RetryDeclaration> | null>(null);
  retryRef.current ??= loadRetry();
  const retry = retryRef.current;
  const [declared, setDeclared] = React.useState<RetryDeclaration | null>(null);
  React.useEffect(() => {
    let on = true;
    void retry.then((d) => {
      if (on) setDeclared(d);
    });
    return () => {
      on = false;
    };
  }, [retry]);

  // Why this phone's last connection failed, cleared the moment it proves
  // itself, as the desktop clears its own row for this device.
  const [fault, setFault] = React.useState<FaultKind | null>(null);
  const faultRef = React.useRef<FaultKind | null>(null);
  const noteFault = React.useCallback((kind: FaultKind | null) => {
    if (faultRef.current === kind) return;
    faultRef.current = kind;
    setFault(kind);
  }, []);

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
    setState({ kind: "connecting" });

    const down = (
      reason: string,
      close: CloseInfo | undefined,
      phone?: PhoneLinkError,
    ) => {
      if (!live) return;
      if (client.current === dialled) client.current = null;
      noteFault(phone ? faultOfPhone(phone.kind) : faultOf(close));
      // A phone that cannot start a link, and a desktop that answered no, have
      // both settled the question: redialling asks it again. Unlocking, pairing
      // or a person's tap is what changes the answer.
      if (phone !== undefined || refusedBy(close)) {
        setState({
          kind: "lost",
          reason,
          stopped:
            phone !== undefined
              ? "phone"
              : close?.kind === "desktop-paused"
                ? "paused"
                : "refused",
        });
        return;
      }
      failures.current += 1;
      const tries = failures.current;
      void retry.then((d) => {
        if (!live) return;
        if (!d.ok) {
          setState({ kind: "lost", reason, stopped: "undeclared" });
          return;
        }
        const wait = retryDelay(d.policy, tries);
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
        setState({ kind: "live" });
      }
    })().catch((e: unknown) =>
      e instanceof PhoneDialError
        ? down(message(e), e.close, e.phoneFault)
        : down(message(e), e instanceof ConnectionError ? e.close : undefined),
    );
    return () => {
      live = false;
      if (timer !== null) clearTimeout(timer);
      if (client.current === dialled) client.current = null;
      dialled?.close();
    };
  }, [desktop.host, desktop.fingerprint, generation, paused, noteFault]);

  // The unlock itself is the user's act: a link the lock held back, or one the
  // native lock closed, dials on it.
  const wasLocked = React.useRef(locked);
  React.useEffect(() => {
    const unlocked = wasLocked.current && !locked;
    wasLocked.current = locked;
    if (unlocked && stateRef.current.kind !== "live") dialNow();
  }, [locked, dialNow]);

  /** A link that looks up but no longer answers is redialled, not trusted. */
  const checkAlive = React.useCallback(() => {
    const link = client.current;
    if (link === null) return;
    void retry.then(async (d) => {
      // With no declared bound there is no bounded wait to spend, and an unbounded
      // one would hang silently. A redial settles the same question inside the
      // link's own handshake timeout, so a link this phone could not check is
      // never reported as connected.
      if (!d.ok) {
        if (client.current === link) dialNow();
        return;
      }
      const alive = await answersWithin(
        () => link.invoke("remote_sessions"),
        d.policy.aliveCheckMs,
      );
      if (!alive && client.current === link) dialNow();
    });
  }, [retry, dialNow]);

  // Opening the app, or the network coming back, is the whole request to be
  // connected: neither waits for a tap or for the next scheduled try.
  React.useEffect(() => {
    const wake = (byPerson: boolean) => () => {
      if (document.visibilityState === "hidden" || paused || locked) return;
      const now = stateRef.current;
      if (now.kind === "live") {
        checkAlive();
        return;
      }
      // A desktop that answered no, or a phone that cannot dial at all, is asked
      // again only by a person. Letting the network decide would redial a revoked
      // phone on every blip, which is exactly the asking a revocation exists to
      // stop — and no network event unlocks a phone or pairs it.
      const answered =
        now.kind === "lost" &&
        (now.stopped === "refused" ||
          now.stopped === "paused" ||
          now.stopped === "phone");
      if (answered && !byPerson) return;
      dialNow();
    };
    const front = wake(true);
    const back = wake(false);
    document.addEventListener("visibilitychange", front);
    // A HINT ONLY, which is all the platform promises: MDN states `navigator.onLine`
    // is "inherently unreliable" and that features must not be disabled on it
    // (developer.mozilla.org/en-US/docs/Web/API/Navigator/onLine). Nothing here
    // waits on it — the declared retries run regardless and the button is always
    // the certain route back, so a WKWebView that never fires it costs an early
    // dial and nothing else. Whether iOS fires it at all is still unmeasured.
    window.addEventListener("online", back);
    return () => {
      document.removeEventListener("visibilitychange", front);
      window.removeEventListener("online", back);
    };
  }, [paused, locked, checkAlive, dialNow]);

  // A first dial is "Connecting"; every later one is a link coming back.
  const everLive = React.useRef(false);
  if (state.kind === "live") everLive.current = true;
  // A phone pins ONE desktop, so the address answers a question nobody asked
  // and pushes the state itself — the only thing the dot exists to say — past
  // the truncation. It stays one tap away, in the detail below.
  const [linkState, tone]: [string, LinkTone] =
    state.kind === "live"
      ? ["Connected", "live"]
      : state.kind === "paused"
        ? ["Paused", "off"]
        : state.kind === "lost"
          ? ["Disconnected", "off"]
          : everLive.current
            ? ["Reconnecting", "waiting"]
            : ["Connecting", "waiting"];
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

  const undeclared = declared?.ok === false ? declared.problem : null;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div
        role="status"
        aria-label="Encrypted link"
        className="flex shrink-0 items-center justify-center px-3"
      >
        <LinkDot
          tone={tone}
          label={linkState}
          detail={[
            `Encrypted link to ${desktop.host}`,
            desktop.fingerprint,
            ...(why ? [why] : []),
            ...(reason ? [`The link said: ${reason}`] : []),
          ]}
          actions={actions}
        />
      </div>
      {state.kind === "lost" ? (
        <div
          role="alert"
          data-tone="error"
          className="flex shrink-0 items-center gap-2 bg-destructive/15 px-3 py-1 text-xs"
        >
          <span className="min-w-0 flex-1">
            {faultTitle(fault) ?? STOPPED_TITLE[state.stopped]}
          </span>
          <Button size="xs" onClick={dialNow}>
            Try again
          </Button>
          {!mounted && onForget ? (
            <Button size="xs" variant="outline" onClick={onForget}>
              Pair with a different desktop
            </Button>
          ) : null}
        </div>
      ) : null}
      {undeclared ? (
        <p
          role="alert"
          data-tone="error"
          className="shrink-0 bg-destructive/15 px-3 py-1 text-xs"
        >
          Auto-reconnect is off: {undeclared}.
        </p>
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
      ) : state.kind === "lost" ? null : (
        <p className="p-4 text-sm text-muted-foreground">
          Connecting to desktop...
        </p>
      )}
    </div>
  );
}
