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
  /**
   * Whether a session already has a tab on this phone. Such a session is
   * listed with the phone's own terminals, so it is left out here: one shell
   * gets one row.
   */
  isOpenHere?: (session: DesktopSessionInfo) => boolean;
};

type Listing =
  | { kind: "loading" }
  | { kind: "ready"; sessions: DesktopSessionInfo[] }
  | { kind: "failed"; reason: string };

/** The desktop's terminals not yet open here; a row mirrors that session in a tab. */
export function DesktopSessions({ device, onAttach, isOpenHere }: Props) {
  const [listing, setListing] = useState<Listing>({ kind: "loading" });

  const refresh = useCallback(() => {
    setListing({ kind: "loading" });
    listDesktopSessions().then(
      (sessions) => setListing({ kind: "ready", sessions }),
      (e: unknown) => setListing({ kind: "failed", reason: String(e) }),
    );
  }, []);

  useEffect(refresh, [refresh]);

  const elsewhere =
    listing.kind === "ready"
      ? listing.sessions.filter((s) => !isOpenHere?.(s))
      : [];

  return (
    <section
      aria-labelledby="terminals-computer"
      className="flex flex-col gap-1"
    >
      <div className="flex items-center justify-between pl-2">
        <h2
          id="terminals-computer"
          className="text-sm font-medium text-muted-foreground"
        >
          On your computer
        </h2>
        {/* 44 pt: the smallest target a finger hits reliably. */}
        <button
          type="button"
          onClick={refresh}
          className="min-h-11 rounded-md px-3 text-sm text-muted-foreground hover:text-foreground"
        >
          Refresh
        </button>
      </div>
      {listing.kind === "loading" ? (
        <p role="status" className="px-2 text-sm text-muted-foreground">
          Loading...
        </p>
      ) : listing.kind === "failed" ? (
        <p
          role="alert"
          data-tone="error"
          className="px-2 text-sm text-destructive"
        >
          Could not list the computer's terminals: {listing.reason}
        </p>
      ) : listing.sessions.length === 0 ? (
        <p className="px-2 text-sm text-muted-foreground">
          No terminals shared from the computer.
        </p>
      ) : elsewhere.length === 0 ? (
        <p className="px-2 text-sm text-muted-foreground">
          All of them are open on this phone.
        </p>
      ) : (
        <ul className="flex flex-col">
          {elsewhere.map((s) => (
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
                className="flex min-h-11 w-full items-center gap-2 rounded-md px-2 py-2 text-left text-base hover:bg-foreground/[0.06]"
              >
                <HugeiconsIcon
                  icon={ComputerDesk01Icon}
                  size={16}
                  aria-hidden="true"
                />
                {/* The name its tab carries once open here, so one shell
                    goes by one name in both lists. */}
                <span className="flex-1">desktop {s.id}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
