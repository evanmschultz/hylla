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
import { computerWord, useDesktopName } from "./lib/desktopName";
import { leafHasScreen, subscribeLeafScreen } from "./lib/leafScreen";
import { TYPING_NOT_SENT } from "./lib/linkAwayWords";
import { TerminalCover } from "./TerminalCover";

/**
 * How long a view may go without its stream before it says so. Opening a
 * terminal and a link changing hands both pass through a moment with no
 * stream, and a screen that is a moment old is not a stale one.
 */
export const NOT_LIVE_AFTER_MS = 800;

/**
 * What a mirrored terminal's screen is. `live`: the terminal as it is now.
 * `connecting`: no screen has come yet and the link is up or dialling, so the
 * view is still on its way. `reconnecting`: a last screen remains while the
 * link dials or its attach waits. `away`: a screen came and the link is gone,
 * so the grid holds the last one. `unreached`: no screen came and the link is
 * gone. Each holds only after {@link NOT_LIVE_AFTER_MS} without a stream; a
 * view that ended is `live` here, because its end is said in the grid.
 */
export type MirrorShown =
  | "live"
  | "connecting"
  | "reconnecting"
  | "away"
  | "unreached";

/** What a view not live is, from whether a screen came and where the link is. */
function notLive(came: boolean): MirrorShown {
  if (came) return linkStatus() === "lost" ? "away" : "reconnecting";
  return linkStatus() === "lost" ? "unreached" : "connecting";
}

/**
 * No screen has come to a view that is still open over a link up or dialling.
 * Its grid is empty, so nothing on it can be stale and there is no moment to
 * wait out: it is on its way.
 */
function onItsWay(
  came: boolean,
  connection?: Pick<RemoteConnection, "state">,
): boolean {
  return !came && connection?.state !== "closed" && linkStatus() !== "lost";
}

/**
 * What a mirrored terminal's screen is, and whether the desktop has answered
 * its attach. The answer declares how long the desktop holds typing, so only
 * an answered view holds what is typed while the link is away.
 */
export function useMirrorShown(
  connection: RemoteConnection,
  leafId?: number,
): {
  shown: MirrorShown;
  answered: boolean;
} {
  // A leaf's grid says when a screen is on it; a frame only says one is on
  // its way, a frame before the grid draws it. With no leaf, the frame.
  const drawnNow = () =>
    leafId === undefined ? connection.drawn === true : leafHasScreen(leafId);
  // Said from the first paint: an empty grid is not a screen a moment old,
  // and the wait would be a blank pane with nothing said over it.
  const [shown, setShown] = React.useState<MirrorShown>(() =>
    onItsWay(drawnNow(), connection) ? "connecting" : "live",
  );
  const [answered, setAnswered] = React.useState(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `drawnNow` reads only `connection` and `leafId`
  React.useEffect(() => {
    if (connection.onStreaming === undefined) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    // Whether a screen has been drawn in this view. An answered attach is not
    // one: until a frame comes the grid is empty, and nothing may call it a
    // last screen, nor call it live.
    let came = drawnNow();
    let waited = false;
    const away = (): MirrorShown => notLive(came);
    // Live only once the stream is up AND a screen is in the grid: a shell
    // just started answers its attach before it draws anything.
    const isLive = () => connection.streaming === true && came;
    const sawScreen = () => {
      if (came) return;
      came = true;
      read(connection.streaming === true);
    };
    const offFrame =
      leafId === undefined
        ? connection.on("frame", (frame) => {
            if (frame.kind === "output" && frame.data.length > 0) sawScreen();
          })
        : subscribeLeafScreen(() => {
            if (leafHasScreen(leafId)) sawScreen();
          });
    // A view not attached yet is waiting for its stream too: its tab draws
    // this before the attach, and an attach that never answers says nothing
    // more, so the wait starts here rather than at a change that may not come.
    const read = (streaming: boolean) => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      if (streaming) setAnswered(true);
      if ((streaming && came) || connection.state === "closed") {
        waited = false;
        setShown("live");
        return;
      }
      if (onItsWay(came, connection)) {
        waited = true;
        setShown("connecting");
        return;
      }
      if (waited) {
        setShown(away());
        return;
      }
      timer = setTimeout(() => {
        timer = null;
        if (connection.state !== "closed" && !isLive()) {
          waited = true;
          setShown(away());
        }
      }, NOT_LIVE_AFTER_MS);
    };
    const offStream = connection.onStreaming(read);
    // An end is the grid's to say; the cover comes off so its words show.
    const offClose = connection.on("close", () => read(false));
    // A cover already up follows the link at once: the wait is for a stream
    // that may be a moment away, not for words that are already untrue.
    const offLink = onLinkStatus(() => {
      if (waited) setShown(away());
    });
    read(connection.streaming === true);
    return () => {
      if (timer !== null) clearTimeout(timer);
      offFrame();
      offStream();
      offClose();
      offLink();
    };
  }, [connection, leafId]);
  return { shown, answered };
}

/**
 * One cover for every state of a screen that is not live, so a change of
 * words keeps the computer's name rather than asking for it again.
 * `typing` is what typing does while the link is away; `waiting`, what it does
 * before the first screen comes.
 */
function NotLiveCover({
  shown,
  typing,
  waiting,
}: {
  shown: Exclude<MirrorShown, "live">;
  typing: string;
  waiting?: string;
}): React.ReactElement {
  return (
    <MirrorNotLive
      connecting={shown === "connecting" || shown === "reconnecting"}
      nothingCame={shown === "connecting" || shown === "unreached"}
      typing={typing}
      waiting={waiting}
    />
  );
}

/**
 * The cover for one mirrored terminal, drawn only while it is not live.
 * `children` is what the terminal draws over itself while it IS live — who has
 * control — and is left out under the cover: a screen that is not the terminal
 * now has no control to take, and two notices over one grid read as neither.
 */
export function MirrorLiveCover({
  connection,
  leafId,
  children,
}: {
  connection: RemoteConnection;
  /** The leaf whose grid draws it: the cover stays until that grid has. */
  leafId?: number;
  children?: React.ReactNode;
}): React.ReactNode {
  const { shown, answered } = useMirrorShown(connection, leafId);
  if (shown === "live") return children;
  return (
    <NotLiveCover
      shown={shown}
      // Typing before the first answer is dropped when the link goes, and the
      // band says so: nothing holds it.
      typing={answered ? TYPING_HELD : TYPING_NOT_SENT}
      // Answered, typing already goes in; only the screen is still to come.
      waiting={answered ? FIRST_SCREEN_ON_ITS_WAY : undefined}
    />
  );
}

/** An answered view whose terminal has not drawn its first screen yet. */
const FIRST_SCREEN_ON_ITS_WAY = "Its first screen is on its way.";

/**
 * The cover for a terminal this phone started, which has no stream of its own
 * to lose: its output rides the link, so it is live exactly while the link is.
 */
export function LinkLiveCover({
  leafId,
  children,
}: {
  leafId: number;
  children?: React.ReactNode;
}): React.ReactNode {
  const [shown, setShown] = React.useState<MirrorShown>(() =>
    onItsWay(leafHasScreen(leafId)) ? "connecting" : "live",
  );
  const status = React.useSyncExternalStore(onLinkStatus, linkStatus);
  React.useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null;
    // A live link is not a screen: a terminal just opened has an empty grid
    // until its first bytes come.
    let came = leafHasScreen(leafId);
    let waited = false;
    const read = (status: LinkStatus) => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      if (onItsWay(came)) {
        waited = true;
        setShown("connecting");
        return;
      }
      if (status === "live") {
        waited = false;
        setShown("live");
        return;
      }
      // A cover already up follows the link at once; only the first moment
      // without it waits.
      if (waited) {
        setShown(notLive(came));
        return;
      }
      timer = setTimeout(() => {
        timer = null;
        if (linkStatus() !== "live") {
          waited = true;
          setShown(notLive(came));
        }
      }, NOT_LIVE_AFTER_MS);
    };
    const off = onLinkStatus(read);
    const offScreen = subscribeLeafScreen(() => {
      const now = leafHasScreen(leafId);
      if (now === came) return;
      came = now;
      read(linkStatus());
    });
    read(linkStatus());
    return () => {
      if (timer !== null) clearTimeout(timer);
      off();
      offScreen();
    };
  }, [leafId]);
  if (shown === "live") return children;
  // Its writes go over the link and fail while it is away: nothing holds them.
  return (
    <NotLiveCover
      shown={shown}
      typing={TYPING_NOT_SENT}
      // Over a live link only the screen is still to come.
      waiting={
        status === "live" ? FIRST_SCREEN_ON_ITS_WAY : TYPING_NOT_SENT_YET
      }
    />
  );
}

/** A terminal this phone started sends nothing until its link first connects. */
const TYPING_NOT_SENT_YET = "Typing is not sent until it connects.";

/**
 * A mirrored desktop terminal holds what is typed until the link is back,
 * under the desktop's declared wait (`desktopSession`).
 */
const TYPING_HELD = "Typing waits until it is back.";

/**
 * Drawn over a terminal whose stream is away. The screen under it is the last
 * one the computer sent: it must never read as the terminal now, and what
 * typing does depends on the terminal beneath, so it says both and offers the
 * way back. A view whose first screen has not come, over a link that is up or
 * dialling, is on its way rather than stale, and says that instead.
 */
export function MirrorNotLive({
  typing = TYPING_HELD,
  waiting = "Typing waits until it connects.",
  nothingCame = false,
  connecting = false,
}: {
  typing?: string;
  /**
   * What typing does while connecting, before the first screen came. A
   * mirrored view holds it for the first answer; a link lost first drops it,
   * and the band says so.
   */
  waiting?: string;
  /** No screen ever reached this view, so its grid is empty, not a last screen. */
  nothingCame?: boolean;
  /** The link is dialling or the view still awaits its stream. */
  connecting?: boolean;
} = {}): React.ReactElement {
  const computer = computerWord(false, useDesktopName());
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
          {nothingCame
            ? `Nothing came from ${computer}.`
            : `This is the last screen from ${computer}.`}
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
      attrs={connecting ? { "data-connecting": "true" } : undefined}
      action={
        band ? undefined : (
          // An attach that never answers has this way out too: a fresh link
          // attaches again.
          <Button variant="outline" size="touch" onClick={requestRedial}>
            Reconnect
          </Button>
        )
      }
    >
      {/* One idea per line: what this is, what typing does, the way out. */}
      {/* What the reader must notice: bold, at the body size (DL-598). */}
      {connecting && nothingCame ? (
        <>
          <span className="text-body font-bold text-foreground">
            Connecting to {computer}…
          </span>
          <span className="text-small text-muted-foreground">{waiting}</span>
        </>
      ) : (
        <>
          <span className="text-body font-bold text-foreground">Not live.</span>
          <span className="text-small text-muted-foreground">
            {nothingCame
              ? `Nothing has come from ${computer} yet.`
              : `This is the last screen from ${computer}.`}
          </span>
          <span className="text-small text-muted-foreground">{typing}</span>
          {connecting && (
            <span className="text-body font-bold text-foreground">
              Connecting to {computer}…
            </span>
          )}
        </>
      )}
    </TerminalCover>
  );
}
