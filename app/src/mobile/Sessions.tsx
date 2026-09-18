import { Button } from "@/components/ui/button";
import type { SessionInfo } from "@/lib/remote/frames";
import type * as React from "react";

type Props = {
  sessions: SessionInfo[];
  onOpen: (sessionId: number) => void;
};

export function Sessions({ sessions, onOpen }: Props): React.ReactElement {
  return (
    <section className="flex flex-col gap-3 p-4">
      <h1 className="text-lg font-semibold">Desktop terminals</h1>
      {sessions.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          No terminal on the desktop is shared. Open one in Hylla and reconnect.
        </p>
      ) : (
        <ul aria-label="Desktop sessions" className="flex flex-col gap-2">
          {sessions.map((s) => (
            <li key={s.id}>
              <Button
                variant="outline"
                className="h-auto w-full justify-between py-3"
                onClick={() => onOpen(s.id)}
              >
                <span>Session {s.id}</span>
                <span className="text-xs text-muted-foreground">
                  {s.cols}x{s.rows} · pid {s.shellPid}
                </span>
              </Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
