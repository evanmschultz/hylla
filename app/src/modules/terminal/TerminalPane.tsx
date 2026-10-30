import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTheme } from "@/modules/theme";
import type { SearchAddon } from "@xterm/addon-search";
import {
  forwardRef,
  memo,
  type ReactElement,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { BlockOverlay } from "./block/BlockOverlay";
import { BlockWatermark } from "./block/BlockWatermark";
import { TerminalClipboardMenu } from "./components/TerminalClipboardMenu";
import { HistoryTopNote, useCoverClearsNote } from "./HistoryTopNote";
import {
  drawnRowHeight,
  HELD_GRID_HEIGHT,
  ROW_CUT_VAR,
  useMirrorFit,
} from "./lib/mirrorFit";
import type { RemoteTarget } from "./lib/remote-bridge";
import { getLiveSlotForLeaf } from "./lib/rendererPool";
import { selectionHandleNear } from "./lib/textLayer";
import { trackTouchScroll } from "./lib/touchScroll";
import { useHistoryView } from "./lib/useHistoryTop";
import {
  focusLeafInput,
  submitToLeaf,
  useTerminalSession,
} from "./lib/useTerminalSession";
import { LinkLiveCover, MirrorLiveCover } from "./MirrorNotLive";
import { ShellEnded, UnlessEnded, useShellEnded } from "./ShellEnded";
import { CoverOnTouch, type CoverTouch } from "./TerminalCover";
import { LeafOwnerCursor, TerminalOwnerCursor } from "./TerminalOwnerCursor";

/** Room in the scroll for the rows a cover's bar stands over. */
function BarClearance({ height }: { height: number }): ReactElement {
  return (
    <div
      aria-hidden="true"
      data-testid="cover-bar-clearance"
      className="w-full"
      style={{ height: `${height}px` }}
    />
  );
}

/**
 * A desktop pane with no shell has an empty grid, and its cursor box read as a
 * place to type under the words saying the shell ended. Unseen rather than
 * hidden, so the grid keeps its focus and Enter still starts a new shell.
 */
const NO_SHELL_GRID = { opacity: 0 } as const;

export type TerminalPaneHandle = {
  write: (data: string) => void;
  focus: () => void;
  getBuffer: (maxLines?: number) => string | null;
  getSelection: () => string | null;
};

type Props = {
  /** Stable identifier for this leaf (passed back through callbacks). */
  leafId: number;
  /** Tab containing this pane is on screen. */
  visible: boolean;
  /** This leaf is the active pane within its tab — receives auto-focus. */
  focused?: boolean;
  initialCwd?: string;
  /** Enable command-block decorations (OSC 133) for this terminal. */
  blocks?: boolean;
  /** A desktop session this pane mirrors instead of spawning a shell. */
  remote?: RemoteTarget;
  onSearchReady?: (leafId: number, addon: SearchAddon) => void;
  onExit?: (leafId: number, code: number) => void;
  onCwd?: (leafId: number, cwd: string) => void;
};

export const TerminalPane = memo(
  forwardRef<TerminalPaneHandle, Props>(function TerminalPane(
    {
      leafId,
      visible,
      focused = true,
      initialCwd,
      blocks = false,
      remote,
      onSearchReady,
      onExit,
      onCwd,
    },
    ref,
  ) {
    const containerRef = useRef<HTMLDivElement>(null);
    const scrollRef = useRef<HTMLDivElement>(null);
    // Everything a finger can land on, the "has control" cover included: the
    // cover asks who types, and must not stop anyone reading.
    const surfaceRef = useRef<HTMLDivElement>(null);
    const noteRef = useRef<HTMLParagraphElement>(null);
    const downYRef = useRef<number | null>(null);
    const { resolvedMode, effectiveThemeId, customThemes } = useTheme();

    // A mirrored pane exists only on a phone; the phone's own terminals need
    // the same drag, and a desktop build keeps its wheel.
    const mirrored = remote !== undefined;
    const touch = !blocks && (mirrored || isPhoneBuild());
    // Every phone terminal is drawn in a view that slides when the keyboard
    // rises (DL-458): its own grid ran on under the keys with nothing to
    // scroll it.
    const slides = mirrored || touch;
    const [paneBack, setPaneBack] = useState(false);
    useMirrorFit(
      leafId,
      slides && visible,
      scrollRef,
      mirrored ? "mirror" : "own",
      surfaceRef,
      setPaneBack,
    );
    const history = useHistoryView(leafId, touch && visible, surfaceRef);
    const historyTop = mirrored && history.top;
    const [dragging, setDragging] = useState(false);
    // The rows under a cover are being read: it gives way to them. Read back
    // by either scroller: the pane over a grid taller than it, or the grid's
    // own history.
    const reading = touch && (dragging || history.back || paneBack);
    const [barHeight, setBarHeight] = useState(0);
    const coverTouch = useMemo<CoverTouch | null>(
      () => (touch ? { reading, onBar: setBarHeight } : null),
      [touch, reading],
    );
    // A cover's bar stands over the view's top rows. Anywhere else in the
    // history a reader scrolls them out from under it; at the oldest row there
    // is nothing further up, so the scroll holds the bar's height ahead of the
    // grid and those rows come down below it.
    const clearance = reading && history.oldest ? barHeight : 0;
    // Control gone to another device: the phone's keyboard goes down with it,
    // and only if it was up for this terminal.
    const letGo = () => {
      const typing = document.activeElement;
      if (typing instanceof HTMLElement && surfaceRef.current?.contains(typing))
        typing.blur();
    };

    // The note and the bar's room sit in the scroll above the grid, so taking
    // either away would lift every row by its height under the reader's
    // finger. Measured before the commit that removes it, and given back to
    // the scroll after.
    const aheadGone = useRef<{ top: number; height: number } | null>(null);
    const aheadWas = useRef({ note: false, clearance: 0 });
    let lost = 0;
    if (aheadWas.current.note && !historyTop) {
      lost += noteRef.current?.offsetHeight ?? 0;
    }
    lost += Math.max(0, aheadWas.current.clearance - clearance);
    if (lost > 0) {
      aheadGone.current = {
        top: scrollRef.current?.scrollTop ?? 0,
        height: lost,
      };
    }
    aheadWas.current = { note: historyTop, clearance };
    const clearanceNow = useRef(0);
    clearanceNow.current = clearance;
    // biome-ignore lint/correctness/useExhaustiveDependencies: historyTop and clearance are the commits that may take height away; the effect reads what was measured before them.
    useLayoutEffect(() => {
      const gone = aheadGone.current;
      aheadGone.current = null;
      const view = scrollRef.current;
      if (!gone || !view) return;
      view.scrollTop = Math.max(0, gone.top - gone.height);
    }, [historyTop, clearance]);
    useCoverClearsNote(historyTop, surfaceRef, scrollRef, noteRef);

    useEffect(() => {
      if (!touch || !visible) return;
      const el = surfaceRef.current;
      if (!el) return;
      const term = () => getLiveSlotForLeaf(leafId)?.term;
      return trackTouchScroll(el, {
        scroller: () => scrollRef.current,
        reach: () => {
          const grid = term();
          const view = scrollRef.current;
          if (!grid || !view) return Number.POSITIVE_INFINITY;
          // The grid's box is held while something covers the view, and can
          // reach past the grid's last row.
          const box = containerRef.current?.clientHeight ?? 0;
          return Math.max(
            0,
            Math.max(grid.rows * drawnRowHeight(grid), box) +
              (noteRef.current?.offsetHeight ?? 0) +
              clearanceNow.current -
              view.clientHeight,
          );
        },
        term,
        rowHeight: () => drawnRowHeight(term()),
        onDrag: setDragging,
        yields: (at) => selectionHandleNear(el, at.x, at.y),
      });
    }, [leafId, visible, touch]);

    useEffect(() => {
      const surface = surfaceRef.current;
      if (!surface || !visible) return;
      let pendingRows = 0;
      const wheel = (event: WheelEvent) => {
        if (!(event.target instanceof Element)) return;
        if (!event.target.closest('[data-testid="terminal-owner-blur"]'))
          return;
        const term = getLiveSlotForLeaf(leafId)?.term;
        if (!term) return;
        event.preventDefault();
        // Reading under a cover must never send mouse reports or arrow keys
        // to the program that the other device controls.
        if (term.buffer.active.type !== "normal") return;
        const rowHeight = drawnRowHeight(term);
        if (!(rowHeight > 0) || !Number.isFinite(rowHeight)) return;
        const rows =
          event.deltaMode === WheelEvent.DOM_DELTA_LINE
            ? event.deltaY
            : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
              ? event.deltaY * term.rows
              : event.deltaY / rowHeight;
        pendingRows += rows;
        const whole = Math.trunc(pendingRows);
        pendingRows -= whole;
        if (whole !== 0) term.scrollLines(whole);
      };
      surface.addEventListener("wheel", wheel, { passive: false });
      return () => surface.removeEventListener("wheel", wheel);
    }, [leafId, visible]);

    const session = useTerminalSession({
      leafId,
      container: containerRef,
      visible,
      focused,
      initialCwd,
      blocks,
      remote,
      onSearchReady: (a) => onSearchReady?.(leafId, a),
      onExit: (c) => onExit?.(leafId, c),
      onCwd: (c) => onCwd?.(leafId, c),
    });

    // Theme identity inputs deliberately invalidate this effect: applyTheme
    // reads their resulting CSS variables indirectly rather than as arguments.
    // biome-ignore lint/correctness/useExhaustiveDependencies: resolvedMode, effectiveThemeId, and customThemes are indirect CSS-variable invalidation signals.
    useEffect(() => {
      // Defer one frame so CSS-variable token resolution sees the new class.
      const id = requestAnimationFrame(() => session.applyTheme());
      return () => cancelAnimationFrame(id);
    }, [resolvedMode, effectiveThemeId, customThemes, session]);

    useImperativeHandle(
      ref,
      () => ({
        write: (data: string) => session.write(data),
        focus: () => session.focus(),
        getBuffer: (max?: number) => session.getBuffer(max),
        getSelection: () => session.getSelection(),
      }),
      [session],
    );

    const hideStyle = {
      visibility: visible ? ("visible" as const) : ("hidden" as const),
      pointerEvents: visible ? ("auto" as const) : ("none" as const),
    };

    const promptReady = session.blockMode === "prompt";
    const ended = useShellEnded(leafId);

    if (blocks) {
      return (
        <div className="flex h-full w-full flex-col" style={hideStyle}>
          <div className="relative min-h-0 flex-1">
            {/* biome-ignore lint/a11y/noStaticElementInteractions: terminal surface; pointer selects command blocks */}
            <div
              ref={containerRef}
              className="absolute inset-0 z-0"
              style={ended ? NO_SHELL_GRID : undefined}
              inert={ended}
              onMouseDown={(e) => {
                downYRef.current = e.clientY;
              }}
              onMouseUp={(e) => {
                const moved =
                  downYRef.current != null &&
                  Math.abs(e.clientY - downYRef.current) > 4;
                downYRef.current = null;
                if (!moved) session.selectBlockAt(e.clientY);
                if (session.blockMode === "prompt") focusLeafInput(leafId);
              }}
            />
            <UnlessEnded leafId={leafId}>
              <LeafOwnerCursor
                leafId={leafId}
                onTap={() => focusLeafInput(leafId)}
                inStrip={visible && focused}
                surface={containerRef}
              />
            </UnlessEnded>
            <ShellEnded leafId={leafId} />
            <BlockWatermark
              leafId={leafId}
              subscribe={session.subscribeBlocks}
            />
            <BlockOverlay
              subscribe={session.subscribeBlocks}
              getVisible={session.visibleBlocks}
              readOutput={(id) => session.readBlockId(id)?.output ?? null}
              searchBlock={session.searchBlock}
              revealMatch={session.revealMatch}
              clearSearch={session.clearSearch}
              promptReady={promptReady}
              onRunAgain={(cmd) => submitToLeaf(leafId, cmd)}
              onRestoreFocus={() => {
                if (session.blockMode === "prompt") focusLeafInput(leafId);
              }}
            />
          </div>
        </div>
      );
    }

    if (remote) {
      return (
        // The cursor is a sibling of the scroller, not a child: it marks the
        // whole view rather than scrolling away with the grid.
        <div
          ref={surfaceRef}
          className="relative h-full w-full"
          style={{ ...hideStyle, touchAction: "none" }}
        >
          <div
            ref={scrollRef}
            data-mirror-scroll
            data-phone-scroll
            className="h-full w-full overflow-auto"
            // The drag is handled here, not by the browser: at the pane's end
            // it goes on into the terminal's history, where a native scroll
            // would only rubber-band. The pinch sizes the font, never the page.
            style={{
              touchAction: "none",
              clipPath: `inset(var(${ROW_CUT_VAR}, 0px) 0 0 0)`,
            }}
          >
            {historyTop ? <HistoryTopNote ref={noteRef} /> : null}
            {clearance > 0 ? <BarClearance height={clearance} /> : null}
            <div
              ref={containerRef}
              className="w-full"
              style={{ height: HELD_GRID_HEIGHT }}
              inert={ended}
            />
          </div>
          {/* Who has control is said only of a live screen: one that is not
              the terminal as it is now has no control to take. */}
          <CoverOnTouch.Provider value={coverTouch}>
            <UnlessEnded leafId={leafId}>
              <MirrorLiveCover connection={remote.connection} leafId={leafId}>
                <TerminalOwnerCursor
                  pty={remote.sessionId}
                  onTap={() => session.focus()}
                  onLose={letGo}
                  inStrip={visible}
                />
              </MirrorLiveCover>
            </UnlessEnded>
          </CoverOnTouch.Provider>
          {/* The desktop keeps this tab with its shell ended (DL-661): the
              phone says what the desktop's tab says. */}
          <ShellEnded leafId={leafId} />
        </div>
      );
    }

    return (
      <div
        ref={surfaceRef}
        className="relative h-full w-full"
        style={touch ? { ...hideStyle, touchAction: "none" } : hideStyle}
      >
        {touch ? (
          // The grid's box keeps the height it has with nothing over it, so
          // the keyboard resizes no program; the view slides over the box.
          <div
            ref={scrollRef}
            data-phone-scroll
            className="h-full w-full overflow-auto"
            style={{
              touchAction: "none",
              clipPath: `inset(var(${ROW_CUT_VAR}, 0px) 0 0 0)`,
            }}
          >
            {clearance > 0 ? <BarClearance height={clearance} /> : null}
            <div
              ref={containerRef}
              className="w-full"
              style={{ height: HELD_GRID_HEIGHT }}
              inert={ended}
            />
          </div>
        ) : (
          // The phone has no right-click; its long-press selects as iOS does.
          <TerminalClipboardMenu leafId={leafId}>
            <div
              ref={containerRef}
              className="h-full w-full"
              style={ended ? NO_SHELL_GRID : undefined}
              // Under a cover the grid's own input is out of reach: the
              // terminal keeps Tab, so a keyboard would never leave it for
              // the cover's way on, and a screen reader would find an input
              // nobody sees.
              inert={ended}
            />
          </TerminalClipboardMenu>
        )}
        {isPhoneBuild() ? (
          <CoverOnTouch.Provider value={coverTouch}>
            <LinkLiveCover leafId={leafId}>
              <LeafOwnerCursor
                leafId={leafId}
                onTap={() => session.focus()}
                onLose={letGo}
                inStrip={visible && focused}
              />
            </LinkLiveCover>
          </CoverOnTouch.Provider>
        ) : (
          // Who has control is said only of a live shell: an ended tab has
          // none to take, and its cover says why.
          <UnlessEnded leafId={leafId}>
            <LeafOwnerCursor
              leafId={leafId}
              onTap={() => session.focus()}
              inStrip={visible && focused}
              surface={surfaceRef}
            />
          </UnlessEnded>
        )}
        <ShellEnded leafId={leafId} />
      </div>
    );
  }),
);
