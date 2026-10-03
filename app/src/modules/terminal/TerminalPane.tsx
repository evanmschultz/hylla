import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTheme } from "@/modules/theme";
import type { SearchAddon } from "@xterm/addon-search";
import {
  forwardRef,
  memo,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from "react";
import { BlockOverlay } from "./block/BlockOverlay";
import { BlockWatermark } from "./block/BlockWatermark";
import { drawnRowHeight, ROW_CUT_VAR, useMirrorFit } from "./lib/mirrorFit";
import type { RemoteTarget } from "./lib/remote-bridge";
import { getLiveSlotForLeaf } from "./lib/rendererPool";
import { trackTouchScroll } from "./lib/touchScroll";
import { useHistoryTop } from "./lib/useHistoryTop";
import {
  focusLeafInput,
  submitToLeaf,
  useTerminalSession,
} from "./lib/useTerminalSession";
import { LinkLiveCover, MirrorLiveCover } from "./MirrorNotLive";
import { LeafOwnerCursor, TerminalOwnerCursor } from "./TerminalOwnerCursor";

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

    useMirrorFit(
      leafId,
      remote !== undefined && visible,
      scrollRef,
      surfaceRef,
    );
    const historyTop = useHistoryTop(
      leafId,
      remote !== undefined && visible,
      surfaceRef,
    );

    // The note sits in the scroll above the grid, so taking it away would lift
    // every row by its height under the reader's finger. Measured before the
    // commit that removes it, and given back to the scroll after.
    const noteGone = useRef<{ top: number; height: number } | null>(null);
    const noteShownRef = useRef(false);
    if (noteShownRef.current && !historyTop && noteRef.current) {
      noteGone.current = {
        top: scrollRef.current?.scrollTop ?? 0,
        height: noteRef.current.offsetHeight,
      };
    }
    noteShownRef.current = historyTop;
    useLayoutEffect(() => {
      const gone = noteGone.current;
      noteGone.current = null;
      const view = scrollRef.current;
      if (historyTop || !gone || !view) return;
      view.scrollTop = Math.max(0, gone.top - gone.height);
    }, [historyTop]);

    // A mirrored pane exists only on a phone; the phone's own terminals need
    // the same drag, and a desktop build keeps its wheel.
    const mirrored = remote !== undefined;
    const touch = !blocks && (mirrored || isPhoneBuild());
    useEffect(() => {
      if (!touch || !visible) return;
      const el = surfaceRef.current;
      if (!el) return;
      const term = () => getLiveSlotForLeaf(leafId)?.term;
      return trackTouchScroll(el, {
        scroller: mirrored ? () => scrollRef.current : undefined,
        reach: () => {
          const grid = term();
          const view = scrollRef.current;
          if (!grid || !view) return Number.POSITIVE_INFINITY;
          return Math.max(
            0,
            grid.rows * drawnRowHeight(grid) +
              (noteRef.current?.offsetHeight ?? 0) -
              view.clientHeight,
          );
        },
        term,
        rowHeight: () => drawnRowHeight(term()),
      });
    }, [leafId, visible, touch, mirrored]);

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

    if (blocks) {
      return (
        <div className="flex h-full w-full flex-col" style={hideStyle}>
          <div className="relative min-h-0 flex-1">
            {/* biome-ignore lint/a11y/noStaticElementInteractions: terminal surface; pointer selects command blocks */}
            <div
              ref={containerRef}
              className="absolute inset-0 z-0"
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
            <LeafOwnerCursor
              leafId={leafId}
              onTap={() => focusLeafInput(leafId)}
              inStrip={visible && focused}
            />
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
            className="h-full w-full overflow-auto"
            // The drag is handled here, not by the browser: at the pane's end
            // it goes on into the terminal's history, where a native scroll
            // would only rubber-band. The pinch sizes the font, never the page.
            style={{
              touchAction: "none",
              clipPath: `inset(var(${ROW_CUT_VAR}, 0px) 0 0 0)`,
            }}
          >
            {/* Above the grid's first row, never over it: every row it would
                cover is one the reader came to the top to read. Outside the
                grid, so no program's redraw can write over it. */}
            {historyTop ? (
              <p
                ref={noteRef}
                role="status"
                data-testid="history-top-note"
                className="sticky left-0 border-b border-border/60 bg-background px-3 py-2 text-sm text-foreground"
              >
                Older output is on the computer.
                <br />
                This phone keeps only the newest part.
              </p>
            ) : null}
            <div ref={containerRef} className="h-full w-full" />
          </div>
          {/* Who has control is said only of a live screen: one that is not
              the terminal as it is now has no control to take. */}
          <MirrorLiveCover connection={remote.connection}>
            <TerminalOwnerCursor
              pty={remote.sessionId}
              onTap={() => session.focus()}
              inStrip={visible}
            />
          </MirrorLiveCover>
        </div>
      );
    }

    return (
      <div
        ref={surfaceRef}
        className="relative h-full w-full"
        style={touch ? { ...hideStyle, touchAction: "none" } : hideStyle}
      >
        <div
          ref={containerRef}
          className="h-full w-full"
          style={touch ? { touchAction: "none" } : undefined}
        />
        {isPhoneBuild() ? (
          <LinkLiveCover>
            <LeafOwnerCursor
              leafId={leafId}
              onTap={() => session.focus()}
              inStrip={visible && focused}
            />
          </LinkLiveCover>
        ) : (
          <LeafOwnerCursor
            leafId={leafId}
            onTap={() => session.focus()}
            inStrip={visible && focused}
          />
        )}
      </div>
    );
  }),
);
