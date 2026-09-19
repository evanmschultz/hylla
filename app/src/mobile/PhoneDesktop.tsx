import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { initLaunchDir } from "@/lib/launchDir";
import type { RpcClient } from "@/lib/remote/rpcClient";
import { LockIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import * as React from "react";
import { type DialOptions, dialDesktop } from "./desktopLink";
import { installRpcLink } from "./ipc/link";

type Link =
  | { kind: "held" }
  | { kind: "connecting" }
  | { kind: "live" }
  | { kind: "lost"; reason: string };

type Props = {
  /** The pinned desktop; the native link dials it, this side only names it. */
  desktop: { host: string; fingerprint: string };
  onForget?: () => void;
  dialOptions?: DialOptions;
  /**
   * The phone is locked: no dial starts, since the native gate would refuse it.
   * A link already open is left to the native lock's declared `on_lock_link`.
   */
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
 * Reconnecting is the user's act or the return to foreground, never a timer.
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
  const [App, setApp] = React.useState<React.ComponentType | null>(null);
  const [generation, setGeneration] = React.useState(0);
  const options = React.useRef(dialOptions);
  options.current = dialOptions;
  const mounted = App !== null;
  const mountedRef = React.useRef(mounted);
  mountedRef.current = mounted;

  // biome-ignore lint/correctness/useExhaustiveDependencies: generation is the reconnect trigger.
  React.useEffect(() => {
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
  }, [desktop.host, desktop.fingerprint, generation]);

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

  const lost = state.kind === "lost";
  React.useEffect(() => {
    if (!lost) return;
    const onVisible = () => {
      if (document.visibilityState === "visible" && !lockedRef.current) {
        reconnect();
      }
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, [lost, reconnect]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <p
        role="status"
        aria-label="Encrypted link"
        title={`Encrypted link to ${desktop.host}`}
        className="flex shrink-0 items-center justify-center gap-1 px-3 text-[10px] text-muted-foreground"
      >
        <HugeiconsIcon icon={LockIcon} size={10} aria-hidden="true" />
        <span className="truncate font-mono">{desktop.fingerprint}</span>
      </p>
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
