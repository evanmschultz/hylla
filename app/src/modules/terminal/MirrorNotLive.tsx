import { Button } from "@/components/ui/button";
import type { RemoteConnection } from "@/lib/remote/connection";
import {
  type LinkStatus,
  linkStatus,
  onLinkStatus,
  requestRedial,
} from "@/lib/remote/linkStatus";
import * as React from "react";
import { useDesktopName } from "./lib/desktopName";

/**
 * How long a view may go without its stream before it says so. Opening a
 * terminal and a link changing hands both pass through a moment with no
 * stream, and a screen that is a moment old is not a stale one.
 */
export const NOT_LIVE_AFTER_MS = 800;

/**
 * Whether a mirrored terminal's screen is the terminal as it is now. False
 * once its stream has been away for {@link NOT_LIVE_AFTER_MS}, and true again
 * the moment it is back. A view that ended is not "not live": it says its own
 * end in the grid.
 */
export function useMirrorLive(connection: RemoteConnection): boolean {
  const [live, setLive] = React.useState(true);
  React.useEffect(() => {
    if (connection.onStreaming === undefined) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const read = (streaming: boolean) => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      if (streaming || connection.state !== "attached") {
        setLive(true);
        return;
      }
      timer = setTimeout(() => {
        timer = null;
        if (connection.state === "attached" && connection.streaming === false) {
          setLive(false);
        }
      }, NOT_LIVE_AFTER_MS);
    };
    const offStream = connection.onStreaming(read);
    // An end is the grid's to say; the cover comes off so its words show.
    const offClose = connection.on("close", () => read(false));
    read(connection.streaming === true);
    return () => {
      if (timer !== null) clearTimeout(timer);
      offStream();
      offClose();
    };
  }, [connection]);
  return live;
}

/**
 * The cover for one mirrored terminal, drawn only while it is not live.
 * `children` is what the terminal draws over itself while it IS live — who has
 * control — and is left out under the cover: a screen that is not the terminal
 * now has no control to take, and two notices over one grid read as neither.
 */
export function MirrorLiveCover({
  connection,
  children,
}: {
  connection: RemoteConnection;
  children?: React.ReactNode;
}): React.ReactNode {
  return useMirrorLive(connection) ? children : <MirrorNotLive />;
}

/**
 * The cover for a terminal this phone started, which has no stream of its own
 * to lose: its output rides the link, so it is live exactly while the link is.
 */
export function LinkLiveCover({
  children,
}: {
  children?: React.ReactNode;
}): React.ReactNode {
  const [live, setLive] = React.useState(true);
  React.useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null;
    const read = (status: LinkStatus) => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      if (status === "live") {
        setLive(true);
        return;
      }
      timer = setTimeout(() => {
        timer = null;
        if (linkStatus() !== "live") setLive(false);
      }, NOT_LIVE_AFTER_MS);
    };
    const off = onLinkStatus(read);
    read(linkStatus());
    return () => {
      if (timer !== null) clearTimeout(timer);
      off();
    };
  }, []);
  return live ? children : <MirrorNotLive />;
}

/**
 * Drawn over a mirrored terminal whose stream is away. The screen under it is
 * the last one the computer sent: it must never read as the terminal now, and
 * what is typed into it is held rather than sent, so it says both and offers
 * the way back.
 */
export function MirrorNotLive(): React.ReactElement {
  const computer = useDesktopName();
  return (
    <div
      data-testid="mirror-not-live"
      role="status"
      aria-live="polite"
      // The keyboard stays with the terminal beneath: what is typed is held
      // for the link, and a focus change here would drop the keyboard.
      onMouseDown={(e) => e.preventDefault()}
      className="absolute inset-0 z-20 flex select-none flex-col items-center justify-center gap-1.5 bg-background/60 px-4 text-center backdrop-blur-[2px]"
    >
      {/* One idea per line: what this is, what typing does, the way out. */}
      <span className="text-sm font-medium text-foreground">Not live.</span>
      <span className="text-xs text-muted-foreground">
        This is the last screen from {computer ?? "the computer"}.
      </span>
      <span className="text-xs text-muted-foreground">
        Typing waits until it is back.
      </span>
      {/* 44 pt: the smallest target a finger hits reliably. */}
      <Button
        variant="outline"
        className="mt-1 h-11 min-w-11"
        onClick={requestRedial}
      >
        Reconnect
      </Button>
    </div>
  );
}
