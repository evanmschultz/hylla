import { Button } from "@/components/ui/button";
import * as React from "react";
import type { EndedNotice } from "./lib/reattach";
import {
  endedNotice,
  respawnSession,
  subscribeEndedNotices,
} from "./lib/useTerminalSession";
import { TerminalCover } from "./TerminalCover";

const WHY: Record<"restart" | "stopped", string> = {
  restart: "This terminal's shell ended when the computer restarted.",
  stopped: "This terminal's shell ended when the terminal service stopped.",
};

/**
 * Drawn over a saved terminal whose shell is not here and that nobody closed
 * (DL-661): it says why, and the one way on is a new shell the person asks
 * for. Nothing starts by itself, so the words say so too.
 */
export function ShellEndedCover({
  notice,
  onStart,
}: {
  notice: EndedNotice;
  onStart: () => void;
}): React.ReactElement {
  return (
    <TerminalCover
      testId="shell-ended"
      layer="z-20"
      wash="bg-background/60"
      attrs={{ "data-ended": notice.kind }}
      action={
        <Button variant="outline" onClick={onStart}>
          Start a new shell
        </Button>
      }
    >
      {/* One idea per line: what happened, what it means, the way on. */}
      {notice.kind === "ended" ? (
        <>
          <span className="text-body font-bold text-foreground">
            {WHY[notice.why]}
          </span>
          <span className="text-small text-muted-foreground">
            Nothing starts until you ask.
          </span>
        </>
      ) : (
        <>
          <span className="text-body font-bold text-foreground">
            Hylla could not read which shells are still running.
          </span>
          <span className="text-small text-muted-foreground">
            This tab is kept as it was.
          </span>
          <details className="text-small text-muted-foreground">
            <summary className="cursor-pointer">Show the detail</summary>
            <span className="select-text break-words">{notice.error}</span>
          </details>
        </>
      )}
    </TerminalCover>
  );
}

/** The cover for `leafId`, while its shell is not here. */
export function ShellEnded({
  leafId,
}: {
  leafId: number;
}): React.ReactElement | null {
  const notice = React.useSyncExternalStore(subscribeEndedNotices, () =>
    endedNotice(leafId),
  );
  if (notice === null) return null;
  return (
    <ShellEndedCover
      notice={notice}
      onStart={() => void respawnSession(leafId)}
    />
  );
}
