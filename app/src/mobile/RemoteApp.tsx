import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  type ConnectOptions,
  ConnectionError,
  connect,
  parsePairingLink,
  type RemoteConnection,
} from "@/lib/remote/connection";
import type { SessionInfo } from "@/lib/remote/frames";
import * as React from "react";
import { describeEnd } from "./endMessage";
import { openRemoteTerminal, type RemoteTerminal } from "./remoteTerminal";
import { Sessions } from "./Sessions";
import { TerminalScreen } from "./TerminalScreen";

type Phase =
  | { kind: "connecting" }
  | { kind: "sessions"; sessions: SessionInfo[] }
  | { kind: "terminal"; remote: RemoteTerminal }
  | {
      kind: "ended";
      title: string;
      detail: string;
    };

type Props = {
  link: string;
  /** Test seam: a socket factory in place of the browser WebSocket. */
  connectOptions?: ConnectOptions;
  /** Drops the stored pairing; absent where nothing persists it. */
  onForget?: () => void;
};

/** `host:port` only: the token in the fragment never reaches the screen. */
function desktopOf(link: string): string {
  try {
    return new URL(link).host;
  } catch {
    return "desktop";
  }
}

function ended(e: unknown): Phase {
  const err =
    e instanceof ConnectionError
      ? e
      : new ConnectionError(
          "state",
          e instanceof Error ? e.message : String(e),
        );
  return { kind: "ended", ...describeEnd(err.close ?? null, err) };
}

export function RemoteApp({
  link,
  connectOptions,
  onForget,
}: Props): React.ReactElement {
  const [phase, setPhase] = React.useState<Phase>({ kind: "connecting" });
  const [generation, setGeneration] = React.useState(0);
  // Every connection this build can open is plaintext; the transport says so.
  const [insecure, setInsecure] = React.useState(true);
  const conn = React.useRef<{ c: RemoteConnection; release: () => void }>(null);
  const options = React.useRef(connectOptions);
  options.current = connectOptions;

  // biome-ignore lint/correctness/useExhaustiveDependencies: generation is the reconnect trigger.
  React.useEffect(() => {
    let c: RemoteConnection;
    try {
      c = connect(parsePairingLink(link), options.current);
    } catch (e) {
      setPhase(ended(e));
      return;
    }
    setInsecure(c.transport.insecure);
    setPhase({ kind: "connecting" });
    let lastError: ConnectionError | null = null;
    const offs = [
      c.on("sessions", (sessions) => setPhase({ kind: "sessions", sessions })),
      c.on("error", (e) => {
        lastError = e;
      }),
      c.on("close", (info) =>
        setPhase({ kind: "ended", ...describeEnd(info, lastError) }),
      ),
    ];
    const release = () => {
      for (const off of offs) off();
    };
    conn.current = { c, release };
    return () => {
      release();
      conn.current = null;
      c.close();
    };
  }, [link, generation]);

  function open(sessionId: number): void {
    const held = conn.current;
    if (!held) return;
    // The bridge owns the connection from here and reports its end itself.
    held.release();
    try {
      setPhase({
        kind: "terminal",
        remote: openRemoteTerminal(held.c, sessionId),
      });
    } catch (e) {
      setPhase(ended(e));
    }
  }

  function reconnect(): void {
    if (phase.kind === "terminal") phase.remote.close();
    setGeneration((g) => g + 1);
  }

  return (
    <main className="flex min-h-0 flex-1 flex-col">
      {insecure ? (
        <p
          role="status"
          className="shrink-0 bg-destructive/80 px-3 py-0.5 text-center text-[11px] font-medium text-white"
        >
          Insecure: plaintext link over the local network
        </p>
      ) : null}
      {(() => {
        switch (phase.kind) {
          case "connecting":
            return (
              <p className="p-4 text-sm text-muted-foreground">
                Connecting to desktop...
              </p>
            );
          case "sessions":
            return (
              <Sessions
                sessions={phase.sessions}
                desktop={desktopOf(link)}
                onOpen={open}
                onRefresh={reconnect}
                onForget={onForget}
              />
            );
          case "terminal":
            return <TerminalScreen remote={phase.remote} onBack={reconnect} />;
          case "ended":
            return (
              <div className="flex flex-col gap-3 p-4">
                <Alert variant="destructive" data-tone="error">
                  <AlertTitle>{phase.title}</AlertTitle>
                  <AlertDescription>{phase.detail}</AlertDescription>
                </Alert>
                <Button onClick={reconnect}>Reconnect</Button>
                {onForget ? (
                  <Button variant="outline" onClick={onForget}>
                    Pair with a different desktop
                  </Button>
                ) : null}
              </div>
            );
        }
      })()}
    </main>
  );
}
