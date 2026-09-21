import {
  type CellRatio,
  FIT_MIN_FONT,
  followsCursor,
  gridFontSize,
  gridPans,
  MAX_FONT,
  panScrollLeft,
  pinScrollTop,
  pinsToCursor,
} from "@/mobile/gridFit";
import { useTheme } from "@/modules/theme";
import type { SearchAddon } from "@xterm/addon-search";
import type { Terminal } from "@xterm/xterm";
import {
  forwardRef,
  memo,
  type RefObject,
  useEffect,
  useImperativeHandle,
  useRef,
} from "react";
import { BlockOverlay } from "./block/BlockOverlay";
import { BlockWatermark } from "./block/BlockWatermark";
import type { RemoteTarget } from "./lib/remote-bridge";
import { LeafOwnerCursor, TerminalOwnerCursor } from "./TerminalOwnerCursor";
import { getLiveSlotForLeaf } from "./lib/rendererPool";
import {
  focusLeafInput,
  submitToLeaf,
  useTerminalSession,
} from "./lib/useTerminalSession";

const PINCH_MIN = 0.25;
const PINCH_MAX = 4;

/**
 * Cell size per px of font, read from the renderer that measured this font.
 * Null until the renderer has measured, so no caller scales off a zero cell.
 */
function cellRatio(term: Terminal): CellRatio | null {
  const dims = (
    term as unknown as {
      _core?: {
        _renderService?: {
          dimensions?: { css?: { cell?: { width: number; height: number } } };
        };
      };
    }
  )._core?._renderService?.dimensions?.css?.cell;
  const font = term.options.fontSize;
  if (!dims || !font || dims.width <= 0 || dims.height <= 0) return null;
  return { advance: dims.width / font, line: dims.height / font };
}

function touchGap(touches: TouchList): number {
  const a = touches[0];
  const b = touches[1];
  if (!a || !b) return 0;
  return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
}

/**
 * Presentation for a grid the desktop owns: the font shrinks until the
 * desktop's columns fit, pans below a legible size, and the view is pinned to
 * the cursor row so a growing prompt stays on screen. The grid itself is never
 * touched: resizing it is what destroys the desktop's own repaints.
 */
function useMirrorFit(
  leafId: number,
  active: boolean,
  scrollRef: RefObject<HTMLDivElement | null>,
): void {
  const pinchRef = useRef(1);
  // The keyboard takes HEIGHT only, so the font is sized off the height the
  // view has with the keyboard shut; otherwise typing would reflow the text.
  const restHeightRef = useRef(0);

  useEffect(() => {
    if (!active) return;
    const view = scrollRef.current;
    if (!view) return;

    let frame = 0;
    let bound: Terminal | null = null;
    let subs: { dispose(): void }[] = [];
    let lastHeight = 0;
    let following = true;

    const apply = (): void => {
      frame = 0;
      const term = getLiveSlotForLeaf(leafId)?.term;
      if (!term) return;
      if (bound !== term) {
        for (const s of subs) s.dispose();
        bound = term;
        subs = [term.onCursorMove(schedule), term.onResize(schedule)];
      }
      const ratio = cellRatio(term);
      if (!ratio) return;

      const width = view.clientWidth;
      const height = view.clientHeight;
      if (height > 0 && document.documentElement.dataset.keyboard !== "open") {
        restHeightRef.current = height;
      }
      const base = gridFontSize(
        "read",
        { width, height: restHeightRef.current || height },
        term.cols,
        term.rows,
        ratio,
      );
      if (base === null) return;
      const scaled = base * pinchRef.current;
      const size =
        Math.round(Math.min(MAX_FONT, Math.max(FIT_MIN_FONT, scaled)) * 10) /
        10;
      if (term.options.fontSize !== size) term.options.fontSize = size;

      const rowHeight = ratio.line * size;
      const colWidth = ratio.advance * size;
      const top = pinScrollTop(
        term.buffer.active.cursorY,
        rowHeight,
        term.rows * rowHeight,
        height,
      );
      const resized = lastHeight !== height;
      lastHeight = height;
      if (pinsToCursor(resized, following, view.scrollTop, top, rowHeight)) {
        view.scrollTop = top;
      }
      following = followsCursor(view.scrollTop, top, rowHeight);
      if (gridPans(width, term.cols, ratio.advance, size)) {
        view.scrollLeft = panScrollLeft(
          term.buffer.active.cursorX,
          colWidth,
          term.cols * colWidth,
          width,
          view.scrollLeft,
        );
      }
    };

    const schedule = () => {
      if (frame === 0) frame = requestAnimationFrame(apply);
    };

    let gap = 0;
    let pinchStart = 1;
    const onTouchStart = (e: TouchEvent) => {
      if (e.touches.length !== 2) return;
      gap = touchGap(e.touches);
      pinchStart = pinchRef.current;
    };
    const onTouchMove = (e: TouchEvent) => {
      if (e.touches.length !== 2 || gap <= 0) return;
      e.preventDefault();
      const next = (pinchStart * touchGap(e.touches)) / gap;
      pinchRef.current = Math.min(PINCH_MAX, Math.max(PINCH_MIN, next));
      schedule();
    };
    const onTouchEnd = () => {
      gap = 0;
    };

    const observer = new ResizeObserver(schedule);
    observer.observe(view);
    view.addEventListener("touchstart", onTouchStart, { passive: true });
    view.addEventListener("touchmove", onTouchMove, { passive: false });
    view.addEventListener("touchend", onTouchEnd, { passive: true });
    view.addEventListener("touchcancel", onTouchEnd, { passive: true });
    apply();

    return () => {
      if (frame !== 0) cancelAnimationFrame(frame);
      for (const s of subs) s.dispose();
      observer.disconnect();
      view.removeEventListener("touchstart", onTouchStart);
      view.removeEventListener("touchmove", onTouchMove);
      view.removeEventListener("touchend", onTouchEnd);
      view.removeEventListener("touchcancel", onTouchEnd);
    };
  }, [leafId, active, scrollRef]);
}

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
    const downYRef = useRef<number | null>(null);
    const { resolvedMode, effectiveThemeId, customThemes } = useTheme();

    useMirrorFit(leafId, remote !== undefined && visible, scrollRef);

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
        <div
          className="zoom-exempt flex h-full w-full flex-col"
          style={hideStyle}
        >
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
              onTaken={() => focusLeafInput(leafId)}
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
        <div className="relative h-full w-full" style={hideStyle}>
          <div
            ref={scrollRef}
            data-mirror-scroll
            className="zoom-exempt h-full w-full overflow-auto"
            // pan-x pan-y leaves the browser its scrolling and keeps the pinch,
            // which sizes the font here rather than zooming the page.
            style={{ touchAction: "pan-x pan-y" }}
          >
            <div ref={containerRef} className="h-full w-full" />
          </div>
          <TerminalOwnerCursor
            pty={remote.sessionId}
            onTaken={() => session.focus()}
          />
        </div>
      );
    }

    return (
      <div className="relative h-full w-full" style={hideStyle}>
        <div ref={containerRef} className="zoom-exempt h-full w-full" />
        <LeafOwnerCursor leafId={leafId} onTaken={() => session.focus()} />
      </div>
    );
  }),
);
