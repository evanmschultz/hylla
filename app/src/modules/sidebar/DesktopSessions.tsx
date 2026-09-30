import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { ComputerDesk01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useCallback, useEffect, useState } from "react";
import {
  type DesktopSessionInfo,
  desktopSession,
  listDesktopSessions,
} from "./lib/desktopSession";

type Props = {
  device: string;
  onAttach: (target: RemoteTarget) => void;
};

type Listing =
  | { kind: "loading" }
  | { kind: "ready"; sessions: DesktopSessionInfo[] }
  | { kind: "failed"; reason: string };

/** The desktop's own terminals; a row mirrors that session in a new tab. */
export function DesktopSessions({ device, onAttach }: Props) {
  const [listing, setListing] = useState<Listing>({ kind: "loading" });

  const refresh = useCallback(() => {
    setListing({ kind: "loading" });
    listDesktopSessions().then(
      (sessions) => setListing({ kind: "ready", sessions }),
      (e: unknown) => setListing({ kind: "failed", reason: String(e) }),
    );
  }, []);

  useEffect(refresh, [refresh]);

  return (
    <section aria-label="Desktop sessions" className="flex flex-col gap-1">
      <div className="flex items-center justify-between px-1">
        <h2 className="text-[0.6875rem] font-medium uppercase tracking-wide text-muted-foreground">
          Desktop sessions
        </h2>
        <button
          type="button"
          onClick={refresh}
          className="rounded px-1.5 text-[0.6875rem] text-muted-foreground hover:text-foreground"
        >
          Refresh
        </button>
      </div>
      {listing.kind === "loading" ? (
        <p role="status" className="px-1 text-xs text-muted-foreground">
          Loading...
        </p>
      ) : listing.kind === "failed" ? (
        <p
          role="alert"
          data-tone="error"
          className="px-1 text-xs text-destructive"
        >
          Could not list desktop sessions: {listing.reason}
        </p>
      ) : listing.sessions.length === 0 ? (
        <p className="px-1 text-xs text-muted-foreground">
          No shared desktop sessions.
        </p>
      ) : (
        <ul className="flex flex-col">
          {listing.sessions.map((s) => (
            <li key={s.id}>
              <button
                type="button"
                onClick={() =>
                  onAttach({
                    ...desktopSession(device),
                    sessionId: s.id,
                    shellPid: s.shell_pid,
                  })
                }
                className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-left text-sm hover:bg-foreground/[0.06]"
              >
                <HugeiconsIcon icon={ComputerDesk01Icon} size={14} />
                <span className="flex-1">Session {s.id}</span>
                <span className="text-[0.6875rem] tabular-nums text-muted-foreground">
                  {s.cols}x{s.rows}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
