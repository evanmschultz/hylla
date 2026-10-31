import { Button } from "@/components/ui/button";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import * as React from "react";
import { askShellsAgain, type EndedNotice } from "./lib/reattach";
import { focusSlotOnShow } from "./lib/rendererPool";
import {
  endedNotice,
  readKeptAgain,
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
  onTryAgain,
  reading = false,
}: {
  notice: EndedNotice;
  onStart: () => void;
  /**
   * Reads the shells again. Offered in place of a new shell where they could
   * not be read: the old shell may still be running, and a new one would
   * take its place.
   */
  onTryAgain: () => void;
  /** A read asked for here is under way. */
  reading?: boolean;
}): React.ReactElement {
  const readAgain = notice.kind === "unread";
  return (
    <TerminalCover
      testId="shell-ended"
      layer="z-20"
      wash="bg-background/60"
      attrs={{ "data-ended": notice.kind }}
      action={
        readAgain ? (
          <Button variant="outline" onClick={onTryAgain} disabled={reading}>
            {reading ? "Reading…" : "Try again"}
          </Button>
        ) : (
          <Button variant="outline" onClick={onStart}>
            Start a new shell
          </Button>
        )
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
          {notice.running ? (
            <>
              <span className="text-body font-bold text-foreground">
                Hylla could not connect to this terminal's shell.
              </span>
              <span className="text-small text-muted-foreground">
                It is still running.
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
            </>
          )}
          <details className="text-small text-muted-foreground">
            <summary className="cursor-pointer">Show the detail</summary>
            <span className="select-text break-words">{notice.error}</span>
          </details>
        </>
      )}
    </TerminalCover>
  );
}

/** Whether `leafId` is a pane with no shell, under the cover that says so. */
export function useShellEnded(leafId: number): boolean {
  return React.useSyncExternalStore(
    subscribeEndedNotices,
    () => endedNotice(leafId) !== null,
  );
}

/**
 * `children` only while `leafId` has a shell: a pane with none is neither
 * connecting nor anyone's to control, and words saying so would contradict
 * the cover that says its shell ended.
 */
export function UnlessEnded({
  leafId,
  children,
}: {
  leafId: number;
  children: React.ReactNode;
}): React.ReactNode {
  return useShellEnded(leafId) ? null : children;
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
  const [reading, setReading] = React.useState(false);
  // The keyboard was on the cover: once it goes, the person types on into
  // the terminal it gave back, never into the page's body. The mark stands
  // while the cover is taken away with the keyboard on it; the keyboard
  // leaving a cover still shown, for anywhere or nowhere, clears it.
  const keyboardOnCover = React.useRef(false);
  const coverRef = React.useRef<HTMLDivElement>(null);
  const covered = notice !== null;
  React.useEffect(() => {
    const moved = (e: FocusEvent) => {
      keyboardOnCover.current = !!coverRef.current?.contains(e.target as Node);
    };
    const left = (e: FocusEvent) => {
      if (!coverRef.current?.contains(e.target as Node)) return;
      // Once the leaving is done: a cover taken away has dropped its ref.
      queueMicrotask(() => {
        const cover = coverRef.current;
        if (cover?.isConnected && !cover.contains(document.activeElement))
          keyboardOnCover.current = false;
      });
    };
    document.addEventListener("focusin", moved);
    document.addEventListener("focusout", left);
    return () => {
      document.removeEventListener("focusin", moved);
      document.removeEventListener("focusout", left);
    };
  }, []);
  React.useEffect(() => {
    // The focus it hands over lands outside the cover, which clears the mark.
    if (!covered && keyboardOnCover.current) focusSlotOnShow(leafId);
  }, [covered, leafId]);
  if (notice === null) return null;
  return (
    <div ref={coverRef} className="contents">
      <ShellEndedCover
        notice={notice}
        onStart={() => void respawnSession(leafId)}
        // Only the computer can read its own shells: the phone asks it to,
        // through the link.
        onTryAgain={() => {
          setReading(true);
          const read = isPhoneBuild() ? readKeptAgain() : askShellsAgain();
          void read.finally(() => setReading(false));
        }}
        reading={reading}
      />
    </div>
  );
}
