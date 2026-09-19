import { Button } from "@/components/ui/button";
import { useEffect, useState } from "react";
import type { TypingLease, TypingLeaseState } from "./lib/remote-bridge";

/**
 * Shown over an attached desktop session whenever this view cannot type:
 * names who holds the session and offers to move the lease here. Nothing is
 * shown while typing is open, which is the common case.
 */
export function TypingLockBar({ lease }: { lease: TypingLease }) {
  const [state, setState] = useState<TypingLeaseState>(() => lease.current());

  useEffect(() => {
    setState(lease.current());
    return lease.subscribe(setState);
  }, [lease]);

  if (state.kind === "open") return null;

  const text =
    state.kind === "held"
      ? `${state.holder} is typing in this session. Read-only here.`
      : state.kind === "lost"
        ? `${state.holder} took over typing. Read-only here.`
        : state.kind === "taking-over"
          ? "Taking over typing..."
          : `Could not take over typing: ${state.reason}`;

  return (
    <div
      role="status"
      aria-label="Typing lock"
      className="absolute inset-x-0 top-0 z-10 flex items-center gap-2 bg-muted/95 px-3 py-1 text-xs"
    >
      {state.kind === "failed" ? (
        <span
          role="alert"
          data-tone="error"
          className="min-w-0 flex-1 truncate text-destructive"
        >
          {text}
        </span>
      ) : (
        <span className="min-w-0 flex-1 truncate">{text}</span>
      )}
      <Button
        size="xs"
        disabled={state.kind === "taking-over"}
        onClick={() => void lease.takeOver()}
      >
        Take over
      </Button>
    </div>
  );
}
