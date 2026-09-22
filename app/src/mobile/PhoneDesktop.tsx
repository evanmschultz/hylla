import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { initLaunchDir } from "@/lib/launchDir";
import { LinkDot, type LinkTone } from "@/lib/remote/LinkDot";
import type { RpcClient } from "@/lib/remote/rpcClient";
import * as React from "react";
import { type DialOptions, dialDesktop } from "./desktopLink";
import { installRpcLink } from "./ipc/link";

type Link =
  | { kind: "held" }
  | { kind: "paused" }
  | { kind: "connecting" }
  | { kind: "live" }
  | { kind: "lost"; reason: string };

type Props = {
  /** The pinned desktop; the native link dials it, this side only names it. */
  desktop: { host: string; fingerprint: string };
  onForget?: () => void;
  dialOptions?: DialOptions;
  /** The phone is locked: no dial starts, since the native gate would refuse it. */
  locked?: boolean;
};

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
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

/**
 * The phone's boot after pairing: every desktop command rides the paired link,
 * and the desktop's own App is what renders. It mounts once, on the first live
 * link, and stays mounted across drops so a reconnect keeps the phone's tabs.
 * Open means connected: the return to the foreground dials by itself, and the
 * Reconnect button is only for a dial that failed with the app already in front.
 */
export function PhoneDesktop({
  desktop,
  onForget,
  dialOptions,
  locked = false,
}: Props): React.ReactElement {
  const [state, setState] = React.useState<Link>({ kind: "connecting" });
  const lockedRef = React.useRef(locked);
  lockedRef.current = locked;
  // The user held the link from the indicator. Unlike a lock it survives the
  // foreground, so only another tap resumes it.
  const [paused, setPaused] = React.useState(false);
  const [App, setApp] = React.useState<React.ComponentType | null>(null);
  const [generation, setGeneration] = React.useState(0);
  const options = React.useRef(dialOptions);
  options.current = dialOptions;
  const mounted = App !== null;
  const mountedRef = React.useRef(mounted);
  mountedRef.current = mounted;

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
    let client: RpcClient | null = null;
    setState({ kind: "connecting" });
    (async () => {
      client = await dialDesktop(options.current);
      if (!live) {
        client.close();
        return;
      }
      installRpcLink(client);
      client.onClose((reason) => {
        if (live) setState({ kind: "lost", reason: reason.message });
      });
      if (!mountedRef.current) {
        // Seeded before the first paint, as the desktop entry does, so the
        // first tab opens in the desktop's launch directory.
        await initLaunchDir();
        const { default: DesktopApp } = await import("@/app/App");
        if (!live) return;
        setApp(() => DesktopApp);
      }
      if (live && !client.closed) setState({ kind: "live" });
    })().catch((e: unknown) => {
      if (live) setState({ kind: "lost", reason: message(e) });
    });
    return () => {
      live = false;
      client?.close();
    };
  }, [desktop.host, desktop.fingerprint, generation, paused]);

  const reconnect = React.useCallback(() => setGeneration((g) => g + 1), []);

  // The unlock itself is the user's act: a link the lock held back, or one the
  // native lock closed, dials on it.
  const waiting = state.kind === "held" || state.kind === "lost";
  const waitingRef = React.useRef(waiting);
  waitingRef.current = waiting;
  const wasLocked = React.useRef(locked);
  React.useEffect(() => {
    const unlocked = wasLocked.current && !locked;
    wasLocked.current = locked;
    if (unlocked && waitingRef.current) reconnect();
  }, [locked, reconnect]);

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

  const actions = [
    state.kind === "paused"
      ? { label: "Resume", onClick: () => setPaused(false) }
      : { label: "Pause", onClick: () => setPaused(true) },
    ...(onForget
      ? [{ label: "Forget desktop", onClick: onForget, destructive: true }]
      : []),
  ];

  // Opening the app is the whole request to be connected.
  const away = React.useRef(false);
  React.useEffect(() => {
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        away.current = true;
        return;
      }
      if (state.kind !== "live" && !paused && !locked) {
        away.current = false;
        reconnect();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, [state.kind, paused, locked, reconnect]);

  // iOS freezes the process, so a link lost while suspended is reported only
  // once the app is back in front. The return is still what asks for it back,
  // and clearing the flag stops a desktop that is simply off from spinning.
  React.useEffect(() => {
    if (state.kind === "live") {
      away.current = false;
      return;
    }
    if (state.kind !== "lost" || !away.current) return;
    away.current = false;
    reconnect();
  }, [state.kind, reconnect]);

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
          detail={[`Encrypted link to ${desktop.host}`, desktop.fingerprint]}
          actions={actions}
        />
      </div>
      {state.kind === "lost" ? (
        <div
          role="alert"
          data-tone="error"
          className="flex shrink-0 items-center gap-2 bg-destructive/15 px-3 py-1 text-xs"
        >
          <span className="min-w-0 flex-1 truncate">
            Lost {desktop.host}: {state.reason}
          </span>
          <Button size="xs" onClick={reconnect}>
            Reconnect
          </Button>
          {!mounted && onForget ? (
            <Button size="xs" variant="outline" onClick={onForget}>
              Pair with a different desktop
            </Button>
          ) : null}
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
      ) : state.kind === "connecting" || state.kind === "held" ? (
        <p className="p-4 text-sm text-muted-foreground">
          Connecting to desktop...
        </p>
      ) : (
        <div className="p-4">
          <Alert variant="destructive" data-tone="error">
            <AlertTitle>Desktop not reachable</AlertTitle>
            <AlertDescription>
              The phone could not reach {desktop.host}.
            </AlertDescription>
          </Alert>
        </div>
      )}
    </div>
  );
}
