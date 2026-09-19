import { Button } from "@/components/ui/button";
import type { SessionInfo } from "@/lib/remote/frames";
import type * as React from "react";

type Props = {
  sessions: SessionInfo[];
  /** `host:port` of the paired desktop, so the reader knows what they are looking at. */
  desktop: string;
  onOpen: (sessionId: number) => void;
  onRefresh: () => void;
  onForget?: () => void;
};

export function Sessions({
  sessions,
  desktop,
  onOpen,
  onRefresh,
  onForget,
}: Props): React.ReactElement {
  return (
    <section className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4">
      <header className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-col">
          <h1 className="text-xl font-semibold">Desktop terminals</h1>
          <p className="truncate text-sm text-muted-foreground">
            Connected to {desktop}
          </p>
        </div>
        <Button variant="outline" className="min-h-11" onClick={onRefresh}>
          Refresh
        </Button>
      </header>
      {sessions.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          No terminal is open in Hylla on the desktop. Open one there, then
          tap Refresh.
        </p>
      ) : (
        <>
          <p className="text-sm text-muted-foreground">
            Tap a terminal to view it and type into it. It keeps the desktop's
            size, so long lines wrap as they do there.
          </p>
          <ul aria-label="Desktop sessions" className="flex flex-col gap-2">
            {sessions.map((s) => (
              <li key={s.id}>
                <Button
                  variant="outline"
                  className="h-auto min-h-14 w-full justify-between px-4 py-3 text-base"
                  onClick={() => onOpen(s.id)}
                >
                  <span>Session {s.id}</span>
                  <span className="text-sm text-muted-foreground">
                    {s.cols} cols × {s.rows} rows ›
                  </span>
                </Button>
              </li>
            ))}
          </ul>
        </>
      )}
      {onForget ? (
        <Button
          variant="ghost"
          className="mt-auto min-h-11 self-center text-muted-foreground"
          onClick={onForget}
        >
          Pair with a different desktop
        </Button>
      ) : null}
    </section>
  );
}
