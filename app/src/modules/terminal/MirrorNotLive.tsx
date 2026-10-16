import { Button } from "@/components/ui/button";
import type { RemoteConnection } from "@/lib/remote/connection";
import {
  type LinkStatus,
  linkBandShown,
  linkRemoved,
  linkStatus,
  onLinkBand,
  onLinkRemoved,
  onLinkStatus,
  requestRedial,
} from "@/lib/remote/linkStatus";
import * as React from "react";
import { useDesktopName } from "./lib/desktopName";
import { TYPING_NOT_SENT } from "./lib/linkAwayWords";
import { TerminalCover } from "./TerminalCover";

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
    // A view not attached yet is waiting for its stream too: its tab draws
    // this before the attach, and an attach that never answers says nothing
    // more, so the wait starts here rather than at a change that may not come.
    const read = (streaming: boolean) => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      if (streaming || connection.state === "closed") {
        setLive(true);
        return;
      }
      timer = setTimeout(() => {
        timer = null;
        if (connection.state !== "closed" && connection.streaming === false) {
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
  // Its writes go over the link and fail while it is away: nothing holds them.
  return live ? children : <MirrorNotLive typing={TYPING_NOT_SENT} />;
}

/**
 * A mirrored desktop terminal holds what is typed until the link is back,
 * under the desktop's declared wait (`desktopSession`).
 */
const TYPING_HELD = "Typing waits until it is back.";

/**
 * Drawn over a terminal whose stream is away. The screen under it is the last
 * one the computer sent: it must never read as the terminal now, and what
 * typing does depends on the terminal beneath, so it says both and offers the
 * way back.
 */
export function MirrorNotLive({
  typing = TYPING_HELD,
}: {
  typing?: string;
} = {}): React.ReactElement {
  const computer = useDesktopName();
  // While the phone's band says the link stopped, it carries the one way
  // back; a second button here would be the same act under another name.
  const band = React.useSyncExternalStore(onLinkBand, linkBandShown);
  const removed = React.useSyncExternalStore(onLinkRemoved, linkRemoved);
  if (removed) {
    // No dial brings it back, so nothing here says it will or offers one.
    // The band says why, once, beside Pair again: this says only what the
    // reader is looking at.
    return (
      <TerminalCover
        testId="mirror-not-live"
        layer="z-20"
        wash="bg-background/60"
        attrs={{ "data-removed": "true" }}
      >
        <span className="text-body font-bold text-foreground">Not live.</span>
        <span className="text-small text-muted-foreground">
          This is the last screen from {computer ?? "the computer"}.
        </span>
      </TerminalCover>
    );
  }
  return (
    // What is typed goes to the terminal beneath, held or refused by it.
    <TerminalCover
      testId="mirror-not-live"
      layer="z-20"
      wash="bg-background/60"
      action={
        band ? undefined : (
          <Button variant="outline" size="touch" onClick={requestRedial}>
            Reconnect
          </Button>
        )
      }
    >
      {/* One idea per line: what this is, what typing does, the way out. */}
      {/* What the reader must notice: bold, at the body size (DL-598). */}
      <span className="text-body font-bold text-foreground">Not live.</span>
      <span className="text-small text-muted-foreground">
        This is the last screen from {computer ?? "the computer"}.
      </span>
      <span className="text-small text-muted-foreground">{typing}</span>
    </TerminalCover>
  );
}
